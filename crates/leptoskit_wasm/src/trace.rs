//! Trace recording and replay session state inside [`HostState`].
//!
//! When recording and replay are both off (the default), [`HostState::trace`]
//! is `None` so every boundary check reduces to a single branch with zero
//! allocation.

use std::collections::HashMap;
use std::time::Instant;

use leptoskit_trace::CaptureReason;
use leptoskit_trace::DEFAULT_MAX_TAPE_BYTES;
use leptoskit_trace::DigestHasher;
use leptoskit_trace::FORMAT_VERSION;
use leptoskit_trace::GuestPanic;
use leptoskit_trace::Header;
use leptoskit_trace::Input;
use leptoskit_trace::Observation;
use leptoskit_trace::ObservationEntry;
use leptoskit_trace::Outcome;
use leptoskit_trace::PanicLocation;
use leptoskit_trace::Redaction;
use leptoskit_trace::TapeEntry;
use leptoskit_trace::Trace;
use leptoskit_trace::sha256_hex;

use crate::EventKind;
use crate::Fault;
use crate::HostState;
use crate::HostTrap;
use crate::host_trap;

/// Configuration for [`WasmHost::start_recording`](crate::WasmHost::start_recording).
#[derive(Clone, Debug)]
pub struct RecordOptions {
	/// SHA-256 hex digest of the loaded guest Wasm bytes.
	pub guest_sha256: String,
	/// Optional application name for the trace header.
	pub app_name: Option<String>,
	/// Optional application version for the trace header.
	pub app_version: Option<String>,
	/// Optional host platform identifier.
	pub platform: Option<String>,
	/// Optional source revision identifier.
	pub source_revision: Option<String>,
	/// Redaction policy applied at record time (defaults to [`Redaction::None`]).
	pub redaction: Redaction,
	/// Maximum approximate in-memory tape + observation bytes before the trace
	/// is marked `truncated` (defaults to [`DEFAULT_MAX_TAPE_BYTES`], 8 MiB).
	pub max_bytes: usize,
}

impl RecordOptions {
	/// Creates recording options by hashing the guest's Wasm bytes.
	#[must_use]
	pub fn for_guest(wasm: &[u8]) -> Self {
		Self::with_digest(sha256_hex(wasm))
	}

	/// Creates recording options from a precomputed guest SHA-256 hex digest.
	#[must_use]
	pub fn with_digest(guest_sha256: impl Into<String>) -> Self {
		Self {
			guest_sha256: guest_sha256.into(),
			app_name: None,
			app_version: None,
			platform: None,
			source_revision: None,
			redaction: Redaction::default(),
			max_bytes: DEFAULT_MAX_TAPE_BYTES,
		}
	}
}

/// Active trace session attached to [`HostState`].
#[derive(Debug)]
pub(crate) enum Session {
	Recording(Box<Recorder>),
	Replaying(Box<Replayer>),
}

/// In-memory trace recorder with a bounded byte budget.
#[derive(Debug)]
pub(crate) struct Recorder {
	header: Header,
	started_at: Instant,
	tape: Vec<TapeEntry>,
	observations: Vec<ObservationEntry>,
	bytes_used: usize,
	max_bytes: usize,
	truncated: bool,
	next_seq: u64,
	last_step: u64,
	outcome: Option<Outcome>,
	plugin_names: HashMap<u32, String>,
}

impl Recorder {
	pub(crate) fn new(
		options: RecordOptions,
		abi_version: u32,
		wire_features: u64,
		fuel_budget: u64,
	) -> Self {
		let header = Header {
			format_version: FORMAT_VERSION,
			app_name: options.app_name,
			app_version: options.app_version,
			platform: options.platform,
			leptoskit_version: env!("CARGO_PKG_VERSION").to_owned(),
			guest_sha256: options.guest_sha256,
			source_revision: options.source_revision,
			abi_version,
			wire_features,
			fuel_budget,
			capture_reason: CaptureReason::OnDemand,
			redaction: options.redaction,
		};

		let mut recorder = Self {
			header,
			started_at: Instant::now(),
			tape: Vec::new(),
			observations: Vec::new(),
			bytes_used: 0,
			max_bytes: options.max_bytes,
			truncated: false,
			next_seq: 0,
			last_step: 0,
			outcome: None,
			plugin_names: HashMap::new(),
		};

		recorder.record(Input::WireFeatures {
			features: wire_features,
		});
		recorder
	}

	fn offset_ms(&self) -> u64 {
		u64::try_from(self.started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
	}

	pub(crate) fn record(&mut self, input: Input) {
		if self.truncated {
			return;
		}

		let seq = self.next_seq;
		let entry = TapeEntry {
			seq,
			offset_ms: self.offset_ms(),
			input,
		};
		let cost = entry.estimated_bytes();

		if self.bytes_used.saturating_add(cost) > self.max_bytes {
			self.truncated = true;

			return;
		}

		self.bytes_used += cost;
		self.next_seq = seq + 1;
		self.last_step = seq;
		self.tape.push(entry);
	}

	pub(crate) fn observe(&mut self, observation: Observation) {
		if self.truncated {
			return;
		}

		let entry = ObservationEntry {
			step: self.last_step,
			offset_ms: self.offset_ms(),
			observation,
		};
		let cost = entry.estimated_bytes();

		if self.bytes_used.saturating_add(cost) > self.max_bytes {
			self.truncated = true;

			return;
		}

		self.bytes_used += cost;
		self.observations.push(entry);
	}

	pub(crate) fn remember_plugin_name(&mut self, id: u32, name: String) {
		self.plugin_names.insert(id, name);
	}

	pub(crate) fn plugin_name(&self, id: u32) -> Option<String> {
		self.plugin_names.get(&id).cloned()
	}

	pub(crate) fn redaction(&self) -> Redaction {
		self.header.redaction
	}

	pub(crate) fn last_step(&self) -> u64 {
		self.last_step
	}

	pub(crate) fn set_outcome(&mut self, outcome: Outcome, reason: CaptureReason) {
		if self.outcome.is_none() {
			self.header.capture_reason = reason;
			self.outcome = Some(outcome);
		}
	}

	pub(crate) fn finish(mut self, note: Option<String>) -> Trace {
		let outcome = self.outcome.take().unwrap_or(Outcome::Captured { note });
		Trace {
			header: self.header,
			tape: self.tape,
			observations: self.observations,
			outcome,
			truncated: self.truncated,
		}
	}
}

/// Captured divergence details when replay stops matching the recorded tape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Divergence {
	pub(crate) step: u64,
	pub(crate) expected: String,
	pub(crate) found: String,
}

/// Tape-fed replay state attached to [`HostState`] during headless replay.
#[derive(Debug)]
pub(crate) struct Replayer {
	tape: Vec<TapeEntry>,
	tape_cursor: usize,
	observations: Vec<ObservationEntry>,
	obs_cursor: usize,
	last_step: u64,
	divergence: Option<Divergence>,
}

impl Replayer {
	pub(crate) fn new(tape: Vec<TapeEntry>, observations: Vec<ObservationEntry>) -> Self {
		Self {
			tape,
			tape_cursor: 0,
			observations,
			obs_cursor: 0,
			last_step: 0,
			divergence: None,
		}
	}

	pub(crate) fn peek_next(&self) -> Option<&TapeEntry> {
		self.tape.get(self.tape_cursor)
	}

	pub(crate) fn pop_next(&mut self) -> Option<TapeEntry> {
		let entry = self.tape.get(self.tape_cursor)?.clone();
		self.tape_cursor += 1;
		self.last_step = entry.seq;
		Some(entry)
	}

	pub(crate) fn last_step(&self) -> u64 {
		self.last_step
	}

	pub(crate) fn take_divergence(&mut self) -> Option<Divergence> {
		self.divergence.take()
	}

	fn diverge(&mut self, step: u64, expected: String, found: String) -> HostTrap {
		let message = format!("replay diverged at step {step}: expected {expected}, found {found}");

		if self.divergence.is_none() {
			self.divergence = Some(Divergence {
				step,
				expected,
				found,
			});
		}

		host_trap(message)
	}

	fn next_import_entry(&mut self, found: &str) -> Result<TapeEntry, HostTrap> {
		let Some(entry) = self.tape.get(self.tape_cursor).cloned() else {
			return Err(self.diverge(self.last_step, "end of tape".to_owned(), found.to_owned()));
		};
		self.tape_cursor += 1;
		self.last_step = entry.seq;
		Ok(entry)
	}

	pub(crate) fn expect_clock(&mut self) -> Result<i64, HostTrap> {
		let entry = self.next_import_entry("clock")?;

		match entry.input {
			Input::Clock { unix_ms } => Ok(unix_ms),
			other => Err(self.diverge(entry.seq, other.kind_name().to_owned(), "clock".to_owned())),
		}
	}

	pub(crate) fn expect_plugin_version(&mut self) -> Result<i32, Fault> {
		let entry = self.next_import_entry("plugin_version")?;

		match entry.input {
			Input::PluginVersion { version } => Ok(version),
			other => Err(self
				.diverge(
					entry.seq,
					other.kind_name().to_owned(),
					"plugin_version".to_owned(),
				)
				.into()),
		}
	}

	pub(crate) fn expect_plugin_resolve(&mut self, name: &str) -> Result<i64, Fault> {
		let entry = self.next_import_entry(&format!("plugin_resolve({name})"))?;

		match entry.input {
			Input::PluginResolve {
				name: expected_name,
				result,
			} if expected_name == name => Ok(result),
			Input::PluginResolve {
				name: expected_name,
				..
			} => Err(self
				.diverge(
					entry.seq,
					format!("plugin_resolve({expected_name})"),
					format!("plugin_resolve({name})"),
				)
				.into()),
			other => Err(self
				.diverge(
					entry.seq,
					other.kind_name().to_owned(),
					format!("plugin_resolve({name})"),
				)
				.into()),
		}
	}

	pub(crate) fn expect_plugin_submit(&mut self, plugin: u32, method: u32) -> Result<i64, Fault> {
		let found = format!("plugin_submit(plugin={plugin}, method={method})");
		let entry = self.next_import_entry(&found)?;

		match entry.input {
			Input::PluginSubmit {
				plugin: exp_plugin,
				method: exp_method,
				result,
			} if exp_plugin == plugin && exp_method == method => Ok(result),
			Input::PluginSubmit {
				plugin: exp_plugin,
				method: exp_method,
				..
			} => Err(self
				.diverge(
					entry.seq,
					format!("plugin_submit(plugin={exp_plugin}, method={exp_method})"),
					found,
				)
				.into()),
			other => Err(self
				.diverge(entry.seq, other.kind_name().to_owned(), found)
				.into()),
		}
	}

	pub(crate) fn expect_plugin_result_len(&mut self, call_id: u64) -> Result<i64, Fault> {
		let found = format!("plugin_result_len(call_id={call_id})");
		let entry = self.next_import_entry(&found)?;

		match entry.input {
			Input::PluginResultLen {
				call_id: exp_id,
				result,
			} if exp_id == call_id => Ok(result),
			Input::PluginResultLen {
				call_id: exp_id, ..
			} => Err(self
				.diverge(
					entry.seq,
					format!("plugin_result_len(call_id={exp_id})"),
					found,
				)
				.into()),
			other => Err(self
				.diverge(entry.seq, other.kind_name().to_owned(), found)
				.into()),
		}
	}

	pub(crate) fn expect_plugin_take_result(
		&mut self,
		call_id: u64,
	) -> Result<(i64, Vec<u8>), Fault> {
		let found = format!("plugin_take_result(call_id={call_id})");
		let entry = self.next_import_entry(&found)?;

		match entry.input {
			Input::PluginTakeResult {
				call_id: exp_id,
				result,
				bytes,
			} if exp_id == call_id => Ok((result, bytes)),
			Input::PluginTakeResult {
				call_id: exp_id, ..
			} => Err(self
				.diverge(
					entry.seq,
					format!("plugin_take_result(call_id={exp_id})"),
					found,
				)
				.into()),
			other => Err(self
				.diverge(entry.seq, other.kind_name().to_owned(), found)
				.into()),
		}
	}

	pub(crate) fn expect_plugin_cancel(&mut self, call_id: u64) -> Result<i32, Fault> {
		let found = format!("plugin_cancel(call_id={call_id})");
		let entry = self.next_import_entry(&found)?;

		match entry.input {
			Input::PluginCancel {
				call_id: exp_id,
				result,
			} if exp_id == call_id => Ok(result),
			Input::PluginCancel {
				call_id: exp_id, ..
			} => Err(self
				.diverge(entry.seq, format!("plugin_cancel(call_id={exp_id})"), found)
				.into()),
			other => Err(self
				.diverge(entry.seq, other.kind_name().to_owned(), found)
				.into()),
		}
	}

	pub(crate) fn expect_plugin_event_info(&mut self) -> Result<(i32, Option<[u8; 12]>), Fault> {
		let entry = self.next_import_entry("plugin_event_info")?;

		match entry.input {
			Input::PluginEventInfo { result, info } => Ok((result, info)),
			other => Err(self
				.diverge(
					entry.seq,
					other.kind_name().to_owned(),
					"plugin_event_info".to_owned(),
				)
				.into()),
		}
	}

	pub(crate) fn expect_plugin_take_event(&mut self) -> Result<(i64, Vec<u8>), Fault> {
		let entry = self.next_import_entry("plugin_take_event")?;

		match entry.input {
			Input::PluginTakeEvent { result, bytes } => Ok((result, bytes)),
			other => Err(self
				.diverge(
					entry.seq,
					other.kind_name().to_owned(),
					"plugin_take_event".to_owned(),
				)
				.into()),
		}
	}

	fn skip_non_verifiable_observations(&mut self) {
		while let Some(entry) = self.observations.get(self.obs_cursor) {
			if matches!(
				entry.observation,
				Observation::Log { .. } | Observation::Breadcrumb { .. }
			) {
				self.obs_cursor += 1;
			} else {
				break;
			}
		}
	}

	pub(crate) fn next_verifiable_observation(&mut self) -> Option<&ObservationEntry> {
		self.skip_non_verifiable_observations();
		self.observations.get(self.obs_cursor)
	}

	pub(crate) fn verify_commit(&mut self, index: u32, tree_sha256: &str) -> Result<(), HostTrap> {
		self.skip_non_verifiable_observations();
		let Some(expected) = self.observations.get(self.obs_cursor).cloned() else {
			return Err(self.diverge(
				self.last_step,
				"no commit observation".to_owned(),
				format!("commit #{index} ({tree_sha256})"),
			));
		};

		match expected.observation {
			Observation::Commit {
				index: exp_index,
				tree_sha256: exp_digest,
			} if exp_index == index && exp_digest == tree_sha256 => {
				self.obs_cursor += 1;
				Ok(())
			}
			Observation::Commit {
				index: exp_index,
				tree_sha256: exp_digest,
			} => Err(self.diverge(
				self.last_step,
				format!("commit #{exp_index} ({exp_digest})"),
				format!("commit #{index} ({tree_sha256})"),
			)),
			other => Err(self.diverge(
				self.last_step,
				format!("observation {other:?}"),
				format!("commit #{index} ({tree_sha256})"),
			)),
		}
	}

	pub(crate) fn verify_plugin_request(
		&mut self,
		plugin: u32,
		method: u32,
		body_sha256: &str,
		body_len: usize,
	) -> Result<(), Fault> {
		self.skip_non_verifiable_observations();
		let Some(expected) = self.observations.get(self.obs_cursor).cloned() else {
			return Err(self
				.diverge(
					self.last_step,
					"no plugin request observation".to_owned(),
					format!(
						"plugin_request(plugin={plugin}, method={method}, len={body_len}, sha256={body_sha256})"
					),
				)
				.into());
		};

		match expected.observation {
			Observation::PluginRequest {
				plugin: exp_plugin,
				method: exp_method,
				body_sha256: exp_digest,
				body_len: exp_len,
				..
			} if exp_plugin == plugin
				&& exp_method == method
				&& exp_digest == body_sha256
				&& exp_len == body_len =>
			{
				self.obs_cursor += 1;
				Ok(())
			}
			Observation::PluginRequest {
				plugin: exp_plugin,
				method: exp_method,
				body_sha256: exp_digest,
				body_len: exp_len,
				..
			} => Err(self
				.diverge(
					self.last_step,
					format!(
						"plugin_request(plugin={exp_plugin}, method={exp_method}, len={exp_len}, sha256={exp_digest})"
					),
					format!(
						"plugin_request(plugin={plugin}, method={method}, len={body_len}, sha256={body_sha256})"
					),
				)
				.into()),
			other => Err(self
				.diverge(
					self.last_step,
					format!("observation {other:?}"),
					format!("plugin_request(plugin={plugin}, method={method})"),
				)
				.into()),
		}
	}

	/// Checks whether any recorded observation belonging to a step `<= upto_step`
	/// was skipped by the guest during that turn.
	pub(crate) fn check_missed_observations(&mut self, upto_step: u64) -> Option<Divergence> {
		self.skip_non_verifiable_observations();
		let entry = self.observations.get(self.obs_cursor)?;

		if entry.step <= upto_step {
			return Some(Divergence {
				step: entry.step,
				expected: format!("observation {:?}", entry.observation),
				found: "no matching observation before step ended".to_owned(),
			});
		}

		None
	}
}

/// Records or verifies a commit observation when a trace session is active.
///
/// Costs a single `Option::is_none` branch with no allocation when tracing is
/// inactive.
pub(crate) fn on_commit(state: &mut HostState, root: i64) -> Result<(), HostTrap> {
	if state.trace.is_none() {
		return Ok(());
	}

	let index = state.commits;
	let tree_sha256 = compute_tree_digest(state, root);

	match &mut state.trace {
		None => Ok(()),
		Some(Session::Recording(recorder)) => {
			recorder.observe(Observation::Commit { index, tree_sha256 });
			Ok(())
		}
		Some(Session::Replaying(replayer)) => replayer.verify_commit(index, &tree_sha256),
	}
}

/// Computes a deterministic SHA-256 hex digest of the wire tree rooted at `root`.
pub(crate) fn compute_tree_digest(state: &HostState, root: i64) -> String {
	let mut hasher = DigestHasher::new();
	let mut scratch = Vec::with_capacity(256);
	hash_subtree(state, root, &mut hasher, &mut scratch);
	hasher.finish()
}

fn hash_subtree(state: &HostState, id: i64, hasher: &mut DigestHasher, scratch: &mut Vec<u8>) {
	hasher.update(&id.to_le_bytes());

	let Some(node) = state.nodes.get(&id) else {
		hasher.update(&[0]);

		return;
	};

	hasher.update(&[1]);
	let kind_code = node
		.kind
		.and_then(leptoskit_native::wire::kind_code)
		.unwrap_or(-1);
	hasher.update(&kind_code.to_le_bytes());
	hash_str(hasher, &node.wire.class);
	hash_opt_str(hasher, node.wire.source.as_deref());
	hash_opt_str(hasher, node.wire.component.as_deref());

	scratch.clear();

	if serde_json::to_writer(&mut *scratch, &node.wire.props).is_ok() {
		hash_bytes(hasher, scratch);
	}

	scratch.clear();

	if serde_json::to_writer(&mut *scratch, &node.wire.style).is_ok() {
		hash_bytes(hasher, scratch);
	}

	hasher.update(&(node.children.len() as u64).to_le_bytes());

	for &child in &node.children {
		hash_subtree(state, child, hasher, scratch);
	}
}

fn hash_bytes(hasher: &mut DigestHasher, bytes: &[u8]) {
	hasher.update(&(bytes.len() as u64).to_le_bytes());
	hasher.update(bytes);
}

fn hash_str(hasher: &mut DigestHasher, text: &str) {
	hash_bytes(hasher, text.as_bytes());
}

fn hash_opt_str(hasher: &mut DigestHasher, text: Option<&str>) {
	match text {
		Some(value) => {
			hasher.update(&[1]);
			hash_str(hasher, value);
		}
		None => hasher.update(&[0]),
	}
}

/// Redacts a recorded event payload according to `redaction`.
pub(crate) fn prepare_event_payload(
	redaction: Redaction,
	kind: EventKind,
	payload: Option<&str>,
	secure: bool,
) -> Option<Vec<u8>> {
	let payload = payload?;

	if redaction == Redaction::Text
		&& matches!(kind, EventKind::Change | EventKind::Submit)
		&& let Ok(parsed) = serde_json::from_str::<crate::WireEvent>(payload)
	{
		let masked = leptoskit_trace::redact(&parsed.value, secure);

		return Some(crate::serialize_value(&masked).into_bytes());
	}

	// A key typed into a field is a letter of its text. The others, such as
	// Enter, and shortcuts say nothing about it.
	if redaction == Redaction::Text
		&& kind == EventKind::Key
		&& let Ok(mut press) = serde_json::from_str::<leptoskit_native::KeyPress>(payload)
		&& press.key.chars().count() == 1
		&& !press.ctrl
		&& !press.meta
	{
		press.key = leptoskit_trace::redact(&press.key, secure);

		return serde_json::to_vec(&press).ok();
	}

	Some(payload.as_bytes().to_vec())
}

/// Decodes bytes read from `leptoskit_panic_info` into a [`GuestPanic`].
pub(crate) fn decode_panic_info(bytes: &[u8]) -> Option<GuestPanic> {
	if bytes.is_empty() {
		return None;
	}

	#[derive(serde::Deserialize)]
	struct RawPanic {
		message: String,
		file: Option<String>,
		line: Option<u32>,
		column: Option<u32>,
	}

	if let Ok(raw) = serde_json::from_slice::<RawPanic>(bytes) {
		let location = match (raw.file, raw.line, raw.column) {
			(Some(file), Some(line), Some(column)) => Some(PanicLocation { file, line, column }),
			_ => None,
		};
		return Some(GuestPanic {
			message: raw.message,
			location,
		});
	}

	let text = std::str::from_utf8(bytes).ok()?.trim();

	if text.is_empty() {
		return None;
	}

	Some(GuestPanic {
		message: text.to_owned(),
		location: None,
	})
}
