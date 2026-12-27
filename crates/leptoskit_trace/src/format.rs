//! Trace data model: header, input tape, observations, and outcome.

use std::fmt;

use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;

use crate::Redaction;

/// The trace format version spoken by this crate.
pub const FORMAT_VERSION: u32 = 1;

/// Default maximum in-memory size of recorded tape and observation entries
/// before the trace is marked `truncated` (8 MiB).
pub const DEFAULT_MAX_TAPE_BYTES: usize = 8 * 1024 * 1024;

/// Computes a lowercase hex SHA-256 digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
	let digest = Sha256::digest(bytes);
	hex::encode(digest)
}

/// Incremental SHA-256 hasher producing lowercase hex digests.
#[derive(Clone, Default)]
pub struct DigestHasher(Sha256);

impl DigestHasher {
	/// Starts a new SHA-256 digest computation.
	#[must_use]
	pub fn new() -> Self {
		Self(Sha256::new())
	}

	/// Feeds additional bytes into the digest.
	pub fn update(&mut self, bytes: &[u8]) {
		self.0.update(bytes);
	}

	/// Finalizes the digest as a 64-character lowercase hex string.
	#[must_use]
	pub fn finish(self) -> String {
		hex::encode(self.0.finalize())
	}
}

/// A portable trace capturing one native Wasm guest session up to its outcome.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trace {
	/// Metadata identifying the guest, host ABI, and capture settings.
	pub header: Header,
	/// Chronological sequence of inputs that crossed the guest boundary.
	pub tape: Vec<TapeEntry>,
	/// Recorded outputs and side effects used to verify replay fidelity.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub observations: Vec<ObservationEntry>,
	/// How the recorded session ended.
	pub outcome: Outcome,
	/// True if the recorder exceeded its byte budget and dropped later entries.
	/// Truncated traces cannot be replayed exactly.
	#[serde(default)]
	pub truncated: bool,
}

/// Trace metadata recorded alongside the tape.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
	/// Format version ([`FORMAT_VERSION`]).
	pub format_version: u32,
	/// Application package or display name, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub app_name: Option<String>,
	/// Application version, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub app_version: Option<String>,
	/// Host platform identifier (for example `macos`, `ios`, `android`, `linux`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub platform: Option<String>,
	/// Version of leptoskit that produced the trace.
	pub leptoskit_version: String,
	/// SHA-256 hex digest of the guest Wasm module bytes.
	pub guest_sha256: String,
	/// Source control revision of the guest build, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source_revision: Option<String>,
	/// Native guest ABI version (`leptoskit_wasm::ABI_VERSION`).
	pub abi_version: u32,
	/// Wire feature bitmask offered to the guest via `leptoskit_wire_features`.
	pub wire_features: u64,
	/// Instruction fuel budget granted per guest entry point.
	pub fuel_budget: u64,
	/// Why this trace was captured.
	pub capture_reason: CaptureReason,
	/// Redaction policy applied at record time.
	#[serde(default)]
	pub redaction: Redaction,
}

/// Why a trace was captured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureReason {
	/// The guest trapped (including panics and host-trap violations).
	Trap,
	/// The guest exhausted its fuel budget.
	OutOfFuel,
	/// The guest exceeded linear memory, table, or render resource limits.
	ResourceLimit,
	/// The host process died before finalizing the trace.
	ProcessDied,
	/// An error boundary caught a failure.
	ErrorBoundary,
	/// Taken explicitly by a caller, developer, or test.
	#[default]
	OnDemand,
}

/// One sequence-numbered input on the tape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TapeEntry {
	/// Zero-based monotonic sequence number.
	pub seq: u64,
	/// Milliseconds elapsed since recording began.
	pub offset_ms: u64,
	/// The input delivered across the guest boundary.
	pub input: Input,
}

impl TapeEntry {
	/// Cheap in-memory byte estimate used to enforce the recorder's byte cap
	/// without serializing on the hot path.
	#[must_use]
	pub fn estimated_bytes(&self) -> usize {
		const BASE: usize = 48;
		BASE + self.input.payload_bytes()
	}
}

/// An input crossing the host-to-guest boundary.
///
/// Every export call into the guest and every host import that returns a value
/// or writes guest memory corresponds to a variant here.
///
/// The trace enums are adjacently tagged (`{"kind": …, "data": {…}}`) rather
/// than internally tagged. Serde buffers an internally tagged enum before
/// decoding it, and with `serde_json`'s `arbitrary_precision` feature, which any
/// app's dependency graph can turn on, buffered numbers no longer decode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Input {
	/// Wire feature bitmask offered via `leptoskit_wire_features`.
	WireFeatures {
		/// Offered feature bitmask.
		features: u64,
	},
	/// Initial `leptoskit_main` entry point.
	Start,
	/// Host viewport change (`WasmHost::set_viewport` / `leptoskit_viewport`).
	Viewport {
		/// Viewport width in layout units.
		width: f32,
		/// Viewport height in layout units.
		height: f32,
	},
	/// Host dark-mode appearance toggle (`WasmHost::set_dark_mode`).
	DarkMode {
		/// Whether dark mode is active.
		dark: bool,
	},
	/// The device's text size (`WasmHost::set_text_scale`).
	TextScale {
		/// How much larger than usual body text is.
		factor: f32,
	},
	/// Wall clock reading passed to `leptoskit_clock(unix_ms)`.
	Clock {
		/// Milliseconds since the Unix epoch.
		unix_ms: i64,
	},
	/// UI event dispatched via `leptoskit_event(wire_id, kind, ptr, len)`.
	Event {
		/// Target node wire id.
		wire_id: i64,
		/// Event kind ABI code.
		event_kind: i32,
		/// Optional payload bytes written via `leptoskit_alloc`.
		#[serde(
			default,
			skip_serializing_if = "Option::is_none",
			with = "base64_opt_bytes"
		)]
		payload: Option<Vec<u8>>,
	},
	/// Platform Back gesture/button (`WasmHost::system_back`).
	SystemBack,
	/// Plugin readiness wake (`WasmHost::wake_plugins`, also triggered by timers).
	WakePlugins,
	/// Hot reload or code push replacing the running guest (`WasmHost::replace_guest`).
	ReplaceGuest {
		/// SHA-256 hex digest of the replacement guest bytes.
		guest_sha256: String,
		/// Wire feature bitmask offered to the replacement guest.
		wire_features: u64,
	},
	/// Return value of `leptoskit_plugins_v1::version()`.
	PluginVersion {
		/// Bridge protocol version returned to the guest.
		version: i32,
	},
	/// Return value of `leptoskit_plugins_v1::resolve(ptr, len)`.
	PluginResolve {
		/// Plugin name passed by the guest.
		name: String,
		/// Host-assigned plugin id or negative encoded error.
		result: i64,
	},
	/// Return value of `leptoskit_plugins_v1::submit(plugin, method, ptr, len)`.
	PluginSubmit {
		/// Target plugin id.
		plugin: u32,
		/// Target method id.
		method: u32,
		/// Positive call id or negative encoded error.
		result: i64,
	},
	/// Return value of `leptoskit_plugins_v1::result_len(id)`.
	PluginResultLen {
		/// Call id queried by the guest.
		call_id: u64,
		/// Byte length, `-1` if pending, or negative encoded error.
		result: i64,
	},
	/// Return value and bytes written by `leptoskit_plugins_v1::take_result(id, ptr, capacity)`.
	PluginTakeResult {
		/// Call id consumed by the guest.
		call_id: u64,
		/// Byte length written, `-1` if pending, or negative encoded error.
		result: i64,
		/// Reply bytes copied into guest memory when `result > 0`.
		#[serde(default, skip_serializing_if = "Vec::is_empty", with = "base64_bytes")]
		bytes: Vec<u8>,
	},
	/// Return value of `leptoskit_plugins_v1::cancel(id)`.
	PluginCancel {
		/// Call id cancelled by the guest.
		call_id: u64,
		/// `0` on success or negative encoded error.
		result: i32,
	},
	/// Return value and 12-byte header written by `leptoskit_plugins_v1::event_info(ptr)`.
	PluginEventInfo {
		/// `1` if an event was present, `0` if empty.
		result: i32,
		/// The 12 little-endian header bytes `(plugin, kind, len)` when `result == 1`.
		#[serde(
			default,
			skip_serializing_if = "Option::is_none",
			with = "base64_opt_info"
		)]
		info: Option<[u8; 12]>,
	},
	/// Return value and bytes written by `leptoskit_plugins_v1::take_event(ptr, capacity)`.
	PluginTakeEvent {
		/// Byte length written, `-1` if empty, or negative encoded error.
		result: i64,
		/// Event payload bytes copied into guest memory when `result > 0`.
		#[serde(default, skip_serializing_if = "Vec::is_empty", with = "base64_bytes")]
		bytes: Vec<u8>,
	},
}

impl Input {
	/// Whether this input is driven from the host outer loop rather than pulled
	/// by a guest call or `refuel` during an active turn.
	#[must_use]
	pub const fn is_host_entry(&self) -> bool {
		matches!(
			self,
			Self::WireFeatures { .. }
				| Self::Start
				| Self::Viewport { .. }
				| Self::DarkMode { .. }
				| Self::TextScale { .. }
				| Self::Event { .. }
				| Self::SystemBack
				| Self::WakePlugins
				| Self::ReplaceGuest { .. }
		)
	}

	/// Stable human-readable tag name for divergence diagnostics.
	#[must_use]
	pub const fn kind_name(&self) -> &'static str {
		match self {
			Self::WireFeatures { .. } => "wire_features",
			Self::Start => "start",
			Self::Viewport { .. } => "viewport",
			Self::DarkMode { .. } => "dark_mode",
			Self::TextScale { .. } => "text_scale",
			Self::Clock { .. } => "clock",
			Self::Event { .. } => "event",
			Self::SystemBack => "system_back",
			Self::WakePlugins => "wake_plugins",
			Self::ReplaceGuest { .. } => "replace_guest",
			Self::PluginVersion { .. } => "plugin_version",
			Self::PluginResolve { .. } => "plugin_resolve",
			Self::PluginSubmit { .. } => "plugin_submit",
			Self::PluginResultLen { .. } => "plugin_result_len",
			Self::PluginTakeResult { .. } => "plugin_take_result",
			Self::PluginCancel { .. } => "plugin_cancel",
			Self::PluginEventInfo { .. } => "plugin_event_info",
			Self::PluginTakeEvent { .. } => "plugin_take_event",
		}
	}

	fn payload_bytes(&self) -> usize {
		match self {
			Self::Event { payload, .. } => payload.as_ref().map_or(0, Vec::len),
			Self::ReplaceGuest { guest_sha256, .. } => guest_sha256.len(),
			Self::PluginResolve { name, .. } => name.len(),
			Self::PluginTakeResult { bytes, .. } | Self::PluginTakeEvent { bytes, .. } => {
				bytes.len()
			}
			Self::PluginEventInfo { info, .. } => usize::from(info.is_some()) * 12,
			Self::WireFeatures { .. }
			| Self::Start
			| Self::Viewport { .. }
			| Self::DarkMode { .. }
			| Self::TextScale { .. }
			| Self::Clock { .. }
			| Self::SystemBack
			| Self::WakePlugins
			| Self::PluginVersion { .. }
			| Self::PluginSubmit { .. }
			| Self::PluginResultLen { .. }
			| Self::PluginCancel { .. } => 0,
		}
	}
}

/// One observation recorded alongside the tape to verify replay fidelity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservationEntry {
	/// Tape sequence number active when this observation occurred.
	pub step: u64,
	/// Milliseconds elapsed since recording began.
	pub offset_ms: u64,
	/// The observed event.
	pub observation: Observation,
}

impl ObservationEntry {
	/// Cheap in-memory byte estimate for enforcing the recorder cap.
	#[must_use]
	pub fn estimated_bytes(&self) -> usize {
		const BASE: usize = 48;

		BASE + match &self.observation {
			Observation::Commit { tree_sha256, .. } => tree_sha256.len(),
			Observation::PluginRequest {
				plugin_name,
				body_sha256,
				..
			} => body_sha256.len() + plugin_name.as_ref().map_or(0, String::len),
			Observation::Log {
				level,
				target,
				message,
			} => level.len() + target.len() + message.len(),
			Observation::Breadcrumb { text } => text.len(),
		}
	}
}

/// An observable output produced by the guest during execution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Observation {
	/// A render commit completed, with its commit counter and canonical tree digest.
	Commit {
		/// One-based commit counter.
		index: u32,
		/// SHA-256 hex digest of the committed wire tree.
		tree_sha256: String,
	},
	/// The guest submitted a plugin request.
	PluginRequest {
		/// Host-assigned plugin id.
		plugin: u32,
		/// Plugin method id.
		method: u32,
		/// Resolved plugin name, when known.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		plugin_name: Option<String>,
		/// SHA-256 hex digest of the request body bytes.
		body_sha256: String,
		/// Byte length of the request body.
		body_len: usize,
	},
	/// A host or guest log line captured during the session.
	Log {
		/// Log level name.
		level: String,
		/// Log target name.
		target: String,
		/// Log message text.
		message: String,
	},
	/// A reactive flight recorder breadcrumb.
	Breadcrumb {
		/// Formatted breadcrumb text.
		text: String,
	},
}

/// Panic message and optional source location read from a guest via
/// `leptoskit_panic_info` after a trap.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestPanic {
	/// Panic payload message.
	pub message: String,
	/// Source file, line, and column where the panic originated, when available.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub location: Option<PanicLocation>,
}

/// Source location of a guest panic.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanicLocation {
	/// Source file path.
	pub file: String,
	/// One-based line number.
	pub line: u32,
	/// One-based column number.
	pub column: u32,
}

impl fmt::Display for PanicLocation {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}:{}:{}", self.file, self.line, self.column)
	}
}

/// How the recorded session ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Outcome {
	/// The guest trapped (including Rust panics and host-trap violations).
	Trap {
		/// Tape step active when the trap occurred.
		step: u64,
		/// Engine or host trap message.
		message: String,
		/// Structured panic text read from `leptoskit_panic_info`, when exported.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		panic: Option<GuestPanic>,
	},
	/// The guest exhausted its fuel budget.
	OutOfFuel {
		/// Tape step active when fuel ran out.
		step: u64,
	},
	/// The guest exceeded linear memory, table, or render limits.
	ResourceLimit {
		/// Tape step active when the limit was hit.
		step: u64,
	},
	/// The host process terminated before finalizing the trace.
	ProcessDied,
	/// An error boundary caught a failure.
	ErrorBoundary {
		/// Tape step active when the boundary caught the error.
		step: u64,
		/// Error boundary message.
		message: String,
	},
	/// Trace taken on demand without a fatal failure.
	Captured {
		/// Optional caller-supplied note.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		note: Option<String>,
	},
}

mod base64_bytes {
	use base64::Engine as _;
	use base64::engine::general_purpose::STANDARD;
	use serde::Deserialize;
	use serde::Deserializer;
	use serde::Serializer;
	use serde::de;

	#[allow(
		clippy::ptr_arg,
		reason = "serde `with` passes `&Vec<u8>` directly from the field"
	)]
	pub fn serialize<S: Serializer>(bytes: &Vec<u8>, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.serialize_str(&STANDARD.encode(bytes))
	}

	pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
		let encoded = String::deserialize(deserializer)?;
		STANDARD.decode(encoded).map_err(de::Error::custom)
	}
}

mod base64_opt_bytes {
	use base64::Engine as _;
	use base64::engine::general_purpose::STANDARD;
	use serde::Deserialize;
	use serde::Deserializer;
	use serde::Serializer;
	use serde::de;

	#[allow(
		clippy::ref_option,
		reason = "serde `with` passes `&Option<T>` directly from the field"
	)]
	pub fn serialize<S: Serializer>(
		bytes: &Option<Vec<u8>>,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		match bytes {
			Some(bytes) => serializer.serialize_some(&STANDARD.encode(bytes)),
			None => serializer.serialize_none(),
		}
	}

	pub fn deserialize<'de, D: Deserializer<'de>>(
		deserializer: D,
	) -> Result<Option<Vec<u8>>, D::Error> {
		let encoded = Option::<String>::deserialize(deserializer)?;
		encoded
			.map(|text| STANDARD.decode(text).map_err(de::Error::custom))
			.transpose()
	}
}

mod base64_opt_info {
	use base64::Engine as _;
	use base64::engine::general_purpose::STANDARD;
	use serde::Deserialize;
	use serde::Deserializer;
	use serde::Serializer;
	use serde::de;

	#[allow(
		clippy::ref_option,
		reason = "serde `with` passes `&Option<T>` directly from the field"
	)]
	pub fn serialize<S: Serializer>(
		info: &Option<[u8; 12]>,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		match info {
			Some(bytes) => serializer.serialize_some(&STANDARD.encode(bytes)),
			None => serializer.serialize_none(),
		}
	}

	pub fn deserialize<'de, D: Deserializer<'de>>(
		deserializer: D,
	) -> Result<Option<[u8; 12]>, D::Error> {
		let encoded = Option::<String>::deserialize(deserializer)?;
		encoded
			.map(|text| {
				let decoded = STANDARD.decode(text).map_err(de::Error::custom)?;
				let array: [u8; 12] = decoded
					.try_into()
					.map_err(|_| de::Error::custom("plugin event info must be 12 bytes"))?;
				Ok(array)
			})
			.transpose()
	}
}
