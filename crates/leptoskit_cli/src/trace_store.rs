//! Local storage for recorded `.lktrace` files and content-addressed guest
//! Wasm binaries under `.leptoskit/traces/`.
//!
//! Layout:
//! - `.leptoskit/traces/<id>.lktrace` (`<unix_ms>-<app>-<platform>` when saved
//!   by the store)
//! - `.leptoskit/traces/guests/<sha256>.wasm`

use std::path::Path;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use leptoskit_trace::Header;
use leptoskit_trace::Outcome;
use leptoskit_trace::Trace;
use leptoskit_trace::decode;
use leptoskit_trace::encode;
use leptoskit_trace::sha256_hex;
use serde::Serialize;

/// Relative path from the project root to the trace directory.
pub const TRACES_DIR: &str = ".leptoskit/traces";

/// Relative path from the project root to the content-addressed guest cache.
pub const GUESTS_DIR: &str = ".leptoskit/traces/guests";

/// Summary of one trace stored in `.leptoskit/traces/`, returned by [`TraceStore::list`].
#[derive(Clone, Debug, Serialize)]
pub struct TraceSummary {
	/// File stem identifying the trace (`<unix_ms>-<app>-<platform>` when named by the store).
	pub id: String,
	/// Path to the `.lktrace` file on disk.
	pub path: PathBuf,
	/// Trace header metadata.
	pub header: Header,
	/// Recorded session outcome.
	pub outcome: Outcome,
	/// Total number of recorded tape entries.
	pub tape_len: usize,
	/// Total number of recorded observations.
	pub observations_len: usize,
	/// Whether the recorder hit its byte cap and dropped trailing entries.
	pub truncated: bool,
	/// Whether the matching guest Wasm module is cached in `.leptoskit/traces/guests/`.
	pub has_guest: bool,
	/// File modification time in Unix milliseconds, when available.
	pub modified_ms: u64,
	#[serde(skip)]
	modified_ns: u128,
}

/// A decoded trace loaded from disk alongside its resolved id and path.
#[derive(Clone, Debug)]
pub struct LoadedTrace {
	/// File stem identifying the trace.
	pub id: String,
	/// Path to the `.lktrace` file that was read.
	pub path: PathBuf,
	/// Decoded trace payload.
	pub trace: Trace,
}

/// Handle to `.leptoskit/traces/` rooted at a leptoskit project directory.
#[derive(Clone, Debug)]
pub struct TraceStore {
	root: PathBuf,
}

impl TraceStore {
	/// Opens the trace store for the project containing `start`, walking up
	/// ancestors the same way other CLI commands locate the project root.
	#[must_use]
	pub fn open(start: &Path) -> Self {
		Self {
			root: find_project_root(start),
		}
	}

	/// Opens a trace store rooted directly at `root`.
	#[must_use]
	pub fn at_root(root: impl Into<PathBuf>) -> Self {
		Self { root: root.into() }
	}

	/// Project root directory owning `.leptoskit/traces/`.
	#[must_use]
	pub fn root(&self) -> &Path {
		&self.root
	}

	/// Directory containing `.lktrace` files (`.leptoskit/traces`).
	#[must_use]
	pub fn traces_dir(&self) -> PathBuf {
		self.root.join(TRACES_DIR)
	}

	/// Directory containing content-addressed guest binaries
	/// (`.leptoskit/traces/guests`).
	#[must_use]
	pub fn guests_dir(&self) -> PathBuf {
		self.root.join(GUESTS_DIR)
	}

	/// Path for a trace with the given `id`.
	#[must_use]
	pub fn trace_path(&self, id: &str) -> PathBuf {
		self.traces_dir().join(format!("{id}.lktrace"))
	}

	/// Path for a guest Wasm module with SHA-256 hex digest `sha256`.
	#[must_use]
	pub fn guest_path(&self, sha256: &str) -> PathBuf {
		self.guests_dir().join(format!("{sha256}.wasm"))
	}

	/// Lists all traces in `.leptoskit/traces/`, newest first.
	pub fn list(&self) -> Result<Vec<TraceSummary>> {
		let dir = self.traces_dir();

		if !dir.is_dir() {
			return Ok(Vec::new());
		}

		let mut summaries = Vec::new();

		for entry in std::fs::read_dir(&dir)
			.with_context(|| format!("reading trace directory {}", dir.display()))?
		{
			let entry = entry?;
			let path = entry.path();

			if !path.is_file()
				|| path
					.extension()
					.and_then(|ext| ext.to_str())
					.is_none_or(|ext| ext != "lktrace")
			{
				continue;
			}

			let Some(id) = path
				.file_stem()
				.and_then(|stem| stem.to_str())
				.map(str::to_owned)
			else {
				continue;
			};

			let bytes = std::fs::read(&path)
				.with_context(|| format!("reading trace file {}", path.display()))?;
			let trace = decode(&bytes)
				.with_context(|| format!("decoding trace file {}", path.display()))?;
			let (modified_ms, modified_nanos) = file_modified_times(&path);
			let has_guest = is_valid_sha256_hex(&trace.header.guest_sha256)
				&& self.guest_path(&trace.header.guest_sha256).is_file();

			summaries.push(TraceSummary {
				id,
				path,
				tape_len: trace.tape.len(),
				observations_len: trace.observations.len(),
				truncated: trace.truncated,
				header: trace.header,
				outcome: trace.outcome,
				has_guest,
				modified_ms,
				modified_ns: modified_nanos,
			});
		}

		summaries.sort_by(|a, b| sort_key(b).cmp(&sort_key(a)));
		Ok(summaries)
	}

	/// Loads a trace by its id in `.leptoskit/traces/` or by explicit file path.
	pub fn load(&self, trace_ref: &str) -> Result<LoadedTrace> {
		let path = self.resolve_trace_path(trace_ref)?;
		let bytes = std::fs::read(&path)
			.with_context(|| format!("reading trace file {}", path.display()))?;
		let trace =
			decode(&bytes).with_context(|| format!("decoding trace file {}", path.display()))?;
		let id = path
			.file_stem()
			.and_then(|stem| stem.to_str())
			.unwrap_or(trace_ref)
			.to_owned();
		Ok(LoadedTrace { id, path, trace })
	}

	/// Saves encoded `.lktrace` bytes and optional guest Wasm bytes, returning
	/// the assigned `<unix_ms>-<app>-<platform>` id.
	pub fn save(&self, trace_bytes: &[u8], guest_wasm: Option<&[u8]>) -> Result<String> {
		let trace = decode(trace_bytes).context("decoding trace bytes before saving")?;

		if let Some(wasm) = guest_wasm {
			let found = sha256_hex(wasm);

			if found != trace.header.guest_sha256 {
				bail!(
					"guest digest mismatch while saving trace: trace expects {}, but guest has \
					 {found}",
					trace.header.guest_sha256
				);
			}

			let guests_dir = self.guests_dir();
			std::fs::create_dir_all(&guests_dir)
				.with_context(|| format!("creating guest cache {}", guests_dir.display()))?;
			let guest_path = self.guest_path(&found);

			if !guest_path.is_file() {
				std::fs::write(&guest_path, wasm)
					.with_context(|| format!("writing guest module {}", guest_path.display()))?;
			}
		}

		let traces_dir = self.traces_dir();
		std::fs::create_dir_all(&traces_dir)
			.with_context(|| format!("creating trace directory {}", traces_dir.display()))?;

		let app = sanitize_segment(trace.header.app_name.as_deref().unwrap_or("app"), "app");
		let platform = sanitize_segment(
			trace.header.platform.as_deref().unwrap_or("unknown"),
			"unknown",
		);

		// Ids start with a millisecond timestamp, and `list` orders by it. Two
		// saves in the same millisecond, common where the clock is coarse,
		// would tie and fall back to the names, so a new id always starts
		// after the newest one already saved.
		let mut timestamp = now_ms().max(self.newest_id_ms().saturating_add(1));

		let id = loop {
			let candidate = format!("{timestamp}-{app}-{platform}");

			if !self.trace_path(&candidate).exists() {
				break candidate;
			}

			timestamp = timestamp.saturating_add(1);
		};

		let trace_path = self.trace_path(&id);
		std::fs::write(&trace_path, trace_bytes)
			.with_context(|| format!("writing trace file {}", trace_path.display()))?;

		Ok(id)
	}

	/// The timestamp of the newest saved trace's id, or 0 when there is none.
	fn newest_id_ms(&self) -> u64 {
		let Ok(entries) = std::fs::read_dir(self.traces_dir()) else {
			return 0;
		};
		entries
			.filter_map(|entry| {
				let name = entry.ok()?.file_name();
				id_timestamp_ms(name.to_str()?.strip_suffix(".lktrace")?)
			})
			.max()
			.unwrap_or(0)
	}

	/// Encodes `trace` and saves it alongside optional `guest_wasm` bytes.
	pub fn save_trace(&self, trace: &Trace, guest_wasm: Option<&[u8]>) -> Result<String> {
		let bytes = encode(trace).context("encoding trace")?;
		self.save(&bytes, guest_wasm)
	}

	/// Finds the guest Wasm bytes matching `expected_sha256`, checking the
	/// content-addressed store first and then an explicit `--guest` path.
	pub fn find_guest(
		&self,
		expected_sha256: &str,
		explicit_guest: Option<&Path>,
	) -> Result<Vec<u8>> {
		if !is_valid_sha256_hex(expected_sha256) {
			bail!("invalid guest SHA-256 digest in trace header: {expected_sha256:?}");
		}

		let cached = self.guest_path(expected_sha256);

		if cached.is_file() {
			let bytes = std::fs::read(&cached)
				.with_context(|| format!("reading cached guest {}", cached.display()))?;
			let found = sha256_hex(&bytes);

			if found != expected_sha256 {
				bail!(
					"guest digest mismatch for {}: trace expects {expected_sha256}, but cached \
					 guest has {found}",
					cached.display()
				);
			}

			return Ok(bytes);
		}

		if let Some(path) = explicit_guest {
			let bytes = std::fs::read(path)
				.with_context(|| format!("reading guest module {}", path.display()))?;
			let found = sha256_hex(&bytes);

			if found != expected_sha256 {
				bail!(
					"guest digest mismatch for {}: trace expects {expected_sha256}, but guest has \
					 {found}",
					path.display()
				);
			}

			return Ok(bytes);
		}

		bail!(
			"guest module not found for digest {expected_sha256} (checked {}; pass --guest \
			 <path>)",
			cached.display()
		);
	}

	fn resolve_trace_path(&self, trace_ref: &str) -> Result<PathBuf> {
		let trimmed = trace_ref.trim();

		if trimmed.is_empty() {
			bail!("trace id or path cannot be empty");
		}

		let as_path = Path::new(trimmed);
		let has_separator = trimmed.contains('/') || trimmed.contains('\\');

		if has_separator || trimmed.starts_with('.') {
			if !as_path.is_file() {
				bail!("trace file not found: {}", as_path.display());
			}

			return Ok(as_path.to_path_buf());
		}

		if trimmed.ends_with(".lktrace") {
			if as_path.is_file() {
				return Ok(as_path.to_path_buf());
			}

			let in_store = self.traces_dir().join(trimmed);

			if in_store.is_file() {
				return Ok(in_store);
			}

			bail!(
				"trace file not found: {trimmed} (also checked {})",
				in_store.display()
			);
		}

		if as_path.is_file() {
			return Ok(as_path.to_path_buf());
		}

		let by_id = self.trace_path(trimmed);

		if by_id.is_file() {
			return Ok(by_id);
		}

		bail!(
			"trace {trimmed:?} not found in {}",
			self.traces_dir().display()
		);
	}
}

/// Finds the nearest project root at or above `start`.
///
/// Matches how the CLI and devtools discover `.leptoskit/` and `leptoskit.toml`.
#[must_use]
pub fn find_project_root(start: &Path) -> PathBuf {
	let base = if start.is_file() {
		start.parent().unwrap_or(start)
	} else {
		start
	};

	for dir in base.ancestors() {
		if dir.join(TRACES_DIR).is_dir()
			|| dir.join(leptoskit_config::CONFIG_FILE).is_file()
			|| dir.join(".leptoskit/devtools.json").is_file()
		{
			return dir.to_path_buf();
		}
	}

	base.to_path_buf()
}

fn is_valid_sha256_hex(digest: &str) -> bool {
	digest.len() == 64
		&& digest
			.bytes()
			.all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn sanitize_segment(raw: &str, fallback: &str) -> String {
	let mut out = String::with_capacity(raw.len());
	let mut last_dash = false;

	for ch in raw.chars() {
		if ch.is_ascii_alphanumeric() || ch == '_' {
			out.push(ch.to_ascii_lowercase());
			last_dash = false;
		} else if !last_dash && !out.is_empty() {
			out.push('-');

			last_dash = true;
		}
	}

	while out.ends_with('-') {
		out.pop();
	}

	if out.is_empty() {
		fallback.to_owned()
	} else {
		out
	}
}

fn id_timestamp_ms(id: &str) -> Option<u64> {
	let prefix = id.split('-').next()?;

	if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}

	prefix.parse::<u64>().ok()
}

fn sort_key(summary: &TraceSummary) -> (u64, u128, &str) {
	let ts = id_timestamp_ms(&summary.id).unwrap_or(summary.modified_ms);
	(ts, summary.modified_ns, summary.id.as_str())
}

fn file_modified_times(path: &Path) -> (u64, u128) {
	let Ok(meta) = std::fs::metadata(path) else {
		return (0, 0);
	};
	let Ok(modified) = meta.modified() else {
		return (0, 0);
	};
	let Ok(duration) = modified.duration_since(UNIX_EPOCH) else {
		return (0, 0);
	};
	let ms = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
	(ms, duration.as_nanos())
}

fn now_ms() -> u64 {
	std::time::SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |elapsed| {
			u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
		})
}

#[cfg(test)]
mod tests {
	use leptoskit_trace::CaptureReason;
	use leptoskit_trace::FORMAT_VERSION;
	use leptoskit_trace::GuestPanic;
	use leptoskit_trace::Input;
	use leptoskit_trace::PanicLocation;
	use leptoskit_trace::Redaction;
	use leptoskit_trace::TapeEntry;

	use super::*;

	fn sample_trace(app: &str, platform: &str, guest: &[u8]) -> Trace {
		Trace {
			header: Header {
				format_version: FORMAT_VERSION,
				app_name: Some(app.to_owned()),
				app_version: Some("1.0.0".to_owned()),
				platform: Some(platform.to_owned()),
				leptoskit_version: "0.4.0".to_owned(),
				guest_sha256: sha256_hex(guest),
				source_revision: Some("deadbeef".to_owned()),
				abi_version: 1,
				wire_features: 0,
				fuel_budget: 2_000_000_000,
				capture_reason: CaptureReason::Trap,
				redaction: Redaction::None,
			},
			tape: vec![TapeEntry {
				seq: 0,
				offset_ms: 0,
				input: Input::Start,
			}],
			observations: Vec::new(),
			outcome: Outcome::Trap {
				step: 0,
				message: "unreachable".to_owned(),
				panic: Some(GuestPanic {
					message: "boom".to_owned(),
					location: Some(PanicLocation {
						file: "src/app.rs".to_owned(),
						line: 12,
						column: 5,
					}),
				}),
			},
			truncated: false,
		}
	}

	#[test]
	fn save_list_newest_first_and_load_by_id_or_path() {
		let dir = tempfile::tempdir().unwrap();
		let store = TraceStore::at_root(dir.path());
		let guest_a = b"guest-a";
		let guest_b = b"guest-b";

		let trace_a = sample_trace("My App", "iOS", guest_a);
		let trace_b = sample_trace("My App", "Android", guest_b);
		let bytes_a = encode(&trace_a).unwrap();
		let bytes_b = encode(&trace_b).unwrap();

		let id_a = store.save(&bytes_a, Some(guest_a)).unwrap();
		let id_b = store.save(&bytes_b, None).unwrap();

		assert!(id_a.ends_with("-my-app-ios"), "unexpected id {id_a}");
		assert!(id_b.ends_with("-my-app-android"), "unexpected id {id_b}");
		assert!(store.trace_path(&id_a).is_file());
		assert!(store.guest_path(&sha256_hex(guest_a)).is_file());
		assert!(!store.guest_path(&sha256_hex(guest_b)).is_file());

		let listed = store.list().unwrap();
		assert_eq!(listed.len(), 2);
		assert_eq!(listed[0].id, id_b);
		assert_eq!(listed[1].id, id_a);
		assert!(!listed[0].has_guest);
		assert!(listed[1].has_guest);
		assert_eq!(listed[1].header.app_name.as_deref(), Some("My App"));
		assert!(matches!(listed[1].outcome, Outcome::Trap { step: 0, .. }));

		// Load by id.
		let by_id = store.load(&id_a).unwrap();
		assert_eq!(by_id.id, id_a);
		assert_eq!(by_id.trace, trace_a);

		// Load by explicit path (outside .leptoskit/traces too).
		let external = dir.path().join("custom.lktrace");
		std::fs::write(&external, &bytes_b).unwrap();
		let by_path = store.load(external.to_str().unwrap()).unwrap();
		assert_eq!(by_path.id, "custom");
		assert_eq!(by_path.trace, trace_b);
	}

	#[test]
	fn find_guest_prefers_store_then_explicit_path_and_rejects_digest_mismatch() {
		let dir = tempfile::tempdir().unwrap();
		let store = TraceStore::at_root(dir.path());
		let cached_guest = b"cached-guest-wasm";
		let cached_sha = sha256_hex(cached_guest);
		let other_guest = b"explicit-guest-wasm";
		let other_sha = sha256_hex(other_guest);

		let trace = sample_trace("demo", "macos", cached_guest);
		let _ = store.save_trace(&trace, Some(cached_guest)).unwrap();

		// Store hit even when explicit points somewhere else.
		let wrong_path = dir.path().join("wrong.wasm");
		std::fs::write(&wrong_path, b"not-used").unwrap();
		assert_eq!(
			store.find_guest(&cached_sha, Some(&wrong_path)).unwrap(),
			cached_guest
		);

		// Explicit path when not cached in store.
		let explicit_path = dir.path().join("explicit.wasm");
		std::fs::write(&explicit_path, other_guest).unwrap();
		assert_eq!(
			store.find_guest(&other_sha, Some(&explicit_path)).unwrap(),
			other_guest
		);

		// Missing guest error.
		let missing_err = store.find_guest(&other_sha, None).unwrap_err().to_string();
		assert!(missing_err.contains(&other_sha), "{missing_err}");

		// Digest mismatch names both expected and found digests.
		let mismatch_err = store
			.find_guest(&other_sha, Some(&wrong_path))
			.unwrap_err()
			.to_string();
		assert!(mismatch_err.contains(&other_sha), "{mismatch_err}");
		assert!(
			mismatch_err.contains(&sha256_hex(b"not-used")),
			"{mismatch_err}"
		);
	}

	#[test]
	fn open_resolves_project_root_from_nested_directory() {
		let dir = tempfile::tempdir().unwrap();
		std::fs::write(
			dir.path().join("leptoskit.toml"),
			"[app]\nname = \"demo\"\n",
		)
		.unwrap();
		let nested = dir.path().join("src/screens");
		std::fs::create_dir_all(&nested).unwrap();

		let store = TraceStore::open(&nested);
		assert_eq!(store.root(), dir.path());
	}

	#[test]
	fn rejects_path_traversal_guest_sha256() {
		let dir = tempfile::tempdir().unwrap();
		let store = TraceStore::at_root(dir.path());
		std::fs::write(dir.path().join("outside.wasm"), b"secret-wasm").unwrap();

		let mut trace = sample_trace("demo", "ios", b"ignored");
		trace.header.guest_sha256 = "../../../outside".to_owned();
		let _ = store.save_trace(&trace, None).unwrap();

		let listed = store.list().unwrap();
		assert_eq!(listed.len(), 1);
		assert!(!listed[0].has_guest);

		let err = store
			.find_guest(&trace.header.guest_sha256, None)
			.unwrap_err()
			.to_string();
		assert!(err.contains("invalid guest SHA-256"), "{err}");
	}
}
