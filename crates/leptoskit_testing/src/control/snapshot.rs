//! Compact screen snapshots with stable refs for acting on elements.
//!
//! Parses Android (`uiautomator dump` / `UiAutomator2`) and Apple (`XCUITest` /
//! Mac2) XML accessibility trees into an indented text summary where every
//! actionable node gets a short ref (`@e1`, `@e2`, …). The refs are saved
//! alongside the run's artifacts, so a later command can act on one without
//! holding a daemon open. A ref names an element rather than a place: acting
//! on it reads the screen again and finds that element where it is by then.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use serde::Deserialize;
use serde::Serialize;

use super::Error;
use super::Target;
use super::TargetKind;
use super::apple;
use super::inventory::THIS_COMPUTER;
use super::mac;
use super::remote::Remote;
use super::scroll::Direction;
use crate::native::Application;

/// Maximum raw accessibility XML size accepted for parsing (16 MiB).
///
/// Busy phone screens produce under 100 KiB of XML; 16 MiB leaves ample room
/// for very large trees (including 100,000-node stress tests) while clearly
/// rejecting abusive dumps.
pub const MAX_XML_BYTES: usize = 16 * 1024 * 1024;

/// Maximum XML element nesting depth walked below the root.
///
/// Real mobile and desktop trees are typically 10–25 levels deep; deeper
/// subtrees are skipped during the walk with a single `… deeper nodes omitted`
/// marker.
pub const MAX_WALK_DEPTH: usize = 64;

/// Maximum number of kept nodes printed in a single snapshot.
///
/// Busy phone screens contain roughly 50–200 kept nodes.
pub const MAX_PRINTED_NODES: usize = 500;

/// Maximum indentation depth rendered (each level is two spaces, so 32 spaces
/// at most).
pub const MAX_INDENT_DEPTH: usize = 16;

/// Maximum rendered snapshot body size in bytes (64 KiB).
///
/// Real screens render to 2–8 KiB; once this budget is reached, printing stops
/// and a trailing omission summary line is appended.
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// Maximum visible characters kept for a node's quoted label.
const MAX_LABEL_CHARS: usize = 120;

/// Maximum visible characters kept for a node's quoted value.
const MAX_VALUE_CHARS: usize = 120;

/// How much of what is written in an input is printed: whoever types there
/// looks at it to see what became of it.
const MAX_INPUT_CHARS: usize = 500;

/// Maximum characters kept for a sanitized role token (`[a-z0-9_]`).
const MAX_ROLE_CHARS: usize = 32;

/// Maximum characters kept for a sanitized unquoted element id.
const MAX_ID_CHARS: usize = 80;

/// Maximum characters in the human-readable filename prefix of a ref table.
const MAX_STORAGE_PREFIX_CHARS: usize = 40;

/// Maximum non-actionable descendants scanned when folding labels onto a
/// clickable container.
const MAX_FOLD_DESCENDANTS: usize = 64;

/// Bytes reserved at the end of [`MAX_OUTPUT_BYTES`] for the trailing omission
/// summary line.
const OMITTED_TRAILER_RESERVE: usize = 48;

/// Names listed for what lies on each side of the screen.
const MAX_OUTSIDE_LABELS: usize = 8;

/// Maximum visible characters kept for one of those names.
const MAX_OUTSIDE_LABEL_CHARS: usize = 40;

/// The most elements beside the screen that can be scrolled to by name.
const MAX_BESIDE: usize = 4000;

/// Options controlling how a snapshot is rendered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotOptions {
	/// Print only actionable nodes when true. The hash still changes when a text
	/// that isn't printed does.
	pub interactive: bool,
	/// Optional maximum kept tree depth (0 keeps only top-level kept nodes).
	pub depth: Option<u32>,
	/// Optional hash from a previous snapshot; when equal, return `unchanged`.
	pub unchanged_since: Option<String>,
}

/// How a snapshot was captured, which decides how ref actions execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotSource {
	/// Captured directly through `adb`.
	Adb,
	/// Captured via an Appium / W3C driver `source()` call.
	Driver,
}

/// Axis-aligned rectangle in the snapshot's coordinate space (device pixels for
/// Android, logical points for `XCUITest` / Mac2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bounds {
	/// Left edge.
	pub x1: i64,
	/// Top edge.
	pub y1: i64,
	/// Right edge.
	pub x2: i64,
	/// Bottom edge.
	pub y2: i64,
}

impl Bounds {
	/// Center point of the rectangle, computed with widened `i128` arithmetic
	/// so extreme `i64` endpoints cannot overflow.
	#[must_use]
	pub fn center(self) -> (i64, i64) {
		let x1 = i128::from(self.x1);
		let x2 = i128::from(self.x2);
		let y1 = i128::from(self.y1);
		let y2 = i128::from(self.y2);
		let cx = x1 + (x2 - x1) / 2;
		let cy = y1 + (y2 - y1) / 2;
		(
			i64::try_from(cx).unwrap_or(self.x1),
			i64::try_from(cy).unwrap_or(self.y1),
		)
	}
	/// Whether all of `inner` lies within these bounds.
	/// What encloses both.
	pub(super) fn around(self, other: Self) -> Self {
		Self {
			x1: self.x1.min(other.x1),
			y1: self.y1.min(other.y1),
			x2: self.x2.max(other.x2),
			y2: self.y2.max(other.y2),
		}
	}

	pub(super) fn contains(self, x: i64, y: i64) -> bool {
		(self.x1..self.x2).contains(&x) && (self.y1..self.y2).contains(&y)
	}

	pub(super) fn encloses(self, inner: Self) -> bool {
		self.x1 <= inner.x1 && self.y1 <= inner.y1 && self.x2 >= inner.x2 && self.y2 >= inner.y2
	}

	/// Clips this rectangle to `0..screen_w x 0..screen_h` when screen
	/// dimensions are positive, returning [`None`] if the resulting rectangle
	/// has zero or negative area.
	#[must_use]
	pub fn clip_to_screen(self, screen_w: i64, screen_h: i64) -> Option<Self> {
		if self.is_empty() {
			return None;
		}

		if screen_w > 0 && screen_h > 0 {
			let clipped = Self {
				x1: self.x1.max(0),
				y1: self.y1.max(0),
				x2: self.x2.min(screen_w),
				y2: self.y2.min(screen_h),
			};

			if clipped.is_empty() {
				None
			} else {
				Some(clipped)
			}
		} else {
			Some(self)
		}
	}

	/// The part that both rectangles have in common.
	pub(super) fn overlap(self, other: Self) -> Option<Self> {
		let common = Self {
			x1: self.x1.max(other.x1),
			y1: self.y1.max(other.y1),
			x2: self.x2.min(other.x2),
			y2: self.y2.min(other.y2),
		};
		(!common.is_empty()).then_some(common)
	}

	/// Whether the rectangle has zero or negative area.
	#[must_use]
	pub fn is_empty(self) -> bool {
		self.x2 <= self.x1 || self.y2 <= self.y1
	}

	/// Whether the rectangle lies completely outside `0..width x 0..height`.
	#[must_use]
	pub fn is_offscreen(self, width: i64, height: i64) -> bool {
		if width <= 0 || height <= 0 {
			return false;
		}

		self.x2 <= 0 || self.y2 <= 0 || self.x1 >= width || self.y1 >= height
	}
}

/// One actionable element recorded in a snapshot's ref table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefEntry {
	/// Element bounds in snapshot coordinates (already clipped to the screen).
	pub bounds: Bounds,
	/// Normalized element role at snapshot time (e.g. `"button"`, `"textfield"`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub role: Option<String>,
	/// Visible label at snapshot time, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub label: Option<String>,
	/// Accessibility identifier or resource id at snapshot time, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub id: Option<String>,
	/// What the element held at snapshot time, such as an input's text.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub value: Option<String>,
	/// Whether the element takes input, and so has a ref.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub actionable: bool,
	/// Whether the element was disabled.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub disabled: bool,
	/// Whether the on-screen keyboard was over it.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub covered: bool,
}

impl RefEntry {
	/// Whether both entries describe the same kind of element with the same
	/// name, wherever they are on the screen.
	fn is_like(&self, other: &Self) -> bool {
		self.role == other.role && self.label == other.label && self.id == other.id
	}
}

/// `button "Save"`, for messages.
pub(super) fn describe(entry: &RefEntry) -> String {
	let mut out = sanitize_role(entry.role.as_deref().unwrap_or("element"));

	if let Some(label) = entry.label.as_deref().and_then(clean_text) {
		let shown = escape_quoted(&truncate_chars(&label, MAX_LABEL_CHARS));
		let _ = write!(out, " \"{shown}\"");
	}

	out
}

/// Target identity persisted inside a ref table so mismatched targets fail
/// loudly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefTarget {
	/// Target kind.
	pub kind: TargetKind,
	/// Device UDID or adb serial. A computer has none, also when it was named
	/// as `host`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device: Option<String>,
	/// Configured remote name, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub remote: Option<String>,
	/// Resolved canonical URL of the remote at snapshot time, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub remote_url: Option<String>,
	/// Explicit W3C / Appium endpoint, if set on the target.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub endpoint: Option<String>,
}

impl RefTarget {
	/// Extracts the identifying fields from a control [`Target`] with no
	/// resolved remote URL.
	#[must_use]
	pub fn from_target(target: &Target) -> Self {
		Self::from_target_and_remote(target, None)
	}

	/// Extracts the full identifying fields from a control [`Target`] and its
	/// resolved [`Remote`] (if any): kind, device id, remote name and URL, and
	/// explicit endpoint.
	#[must_use]
	pub fn from_target_and_remote(target: &Target, remote: Option<&Remote>) -> Self {
		Self {
			kind: target.kind,
			device: target.device.clone().filter(|id| id != THIS_COMPUTER),
			remote: target.remote.clone(),
			remote_url: remote.map(Remote::url),
			endpoint: target.endpoint.clone(),
		}
	}

	/// Human-readable description for error messages.
	#[must_use]
	pub fn describe(&self) -> String {
		let mut out = self.kind.as_str().to_owned();

		if let Some(remote) = &self.remote {
			let _ = write!(out, " remote={remote}");
		}

		if let Some(remote_url) = &self.remote_url {
			let _ = write!(out, " remote_url={remote_url}");
		}

		if let Some(device) = &self.device {
			let _ = write!(out, " device={device}");
		}

		if let Some(endpoint) = &self.endpoint {
			let _ = write!(out, " endpoint={endpoint}");
		}

		out
	}
}

impl SnapshotResult {
	/// Whether an iPhone is still opening an app: it shows the app's card, and
	/// nothing of the app itself.
	pub(super) fn is_opening_app(&self) -> bool {
		self.shown.iter().any(|entry| {
			entry
				.id
				.as_deref()
				.is_some_and(|id| id.starts_with("card:"))
		})
	}
}

/// Parsed snapshot ref, with an optional snapshot hash pin (`e3@<hash>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedRef<'a> {
	/// Normalized ref id, e.g. `"e3"`.
	pub id: &'a str,
	/// Optional snapshot hash pin, e.g. `"7c3a91e04b12"`.
	pub hash: Option<&'a str>,
}

/// Persisted mapping from snapshot refs (`e1`, `e2`, …) to element bounds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefTable {
	/// Target this snapshot came from.
	pub target: RefTarget,
	/// Mechanism that captured the snapshot.
	pub source: SnapshotSource,
	/// Stable 12-hex-char hash of the rendered snapshot body, screen size, and
	/// ref bounds.
	pub hash: String,
	/// Screen width in snapshot units.
	pub width: i64,
	/// Screen height in snapshot units.
	pub height: i64,
	/// Actionable elements keyed by normalized ref (`"e1"`, `"e2"`, …).
	pub refs: BTreeMap<String, RefEntry>,
	/// The app the snapshot was taken of, for later commands that name none.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub application: Option<Application>,
	/// Whether the snapshot listed only actionable elements.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub interactive: bool,
	/// The depth the snapshot was limited to, if it was.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub depth: Option<u32>,
}

/// Entries like `entry`, in the order they were printed.
fn alike<'a>(refs: &'a BTreeMap<String, RefEntry>, entry: &RefEntry) -> Vec<(usize, &'a RefEntry)> {
	let mut found: Vec<_> = refs
		.iter()
		.filter(|(_, other)| other.is_like(entry))
		.filter_map(|(id, other)| Some((id.strip_prefix('e')?.parse().ok()?, other)))
		.collect();
	found.sort_by_key(|(number, _)| *number);
	found
}

impl RefTable {
	/// The options that print the same screen the same way again.
	#[must_use]
	pub fn options(&self) -> SnapshotOptions {
		SnapshotOptions {
			interactive: self.interactive,
			depth: self.depth,
			unchanged_since: None,
		}
	}

	/// Finds the element that `ref_id` names on the screen as it is now, since
	/// it may have moved: a keyboard opened, or a row was added above it.
	///
	/// An element is the same one if its role, label, and id are. Where several
	/// share those, there must be as many as before, and its place among them
	/// decides; otherwise only one that has not moved will do.
	pub fn relocate(&self, ref_id: &str, now: &SnapshotResult) -> Result<RefEntry, Error> {
		let before = self
			.refs
			.get(ref_id)
			.ok_or_else(|| Error::Configuration(format!("unknown ref {ref_id:?}")))?;

		if now.hash == self.hash
			&& let Some(same) = now.refs.get(ref_id)
		{
			return Ok(same.clone());
		}

		let then = alike(&self.refs, before);
		let found = alike(&now.refs, before);
		let place = then
			.iter()
			.position(|(number, _)| ref_id.strip_prefix('e') == Some(number.to_string().as_str()));

		if then.len() == found.len()
			&& let Some((_, entry)) = place.and_then(|place| found.get(place))
		{
			return Ok((*entry).clone());
		}

		if let Some((_, entry)) = found
			.iter()
			.find(|(_, entry)| entry.bounds == before.bounds)
		{
			return Ok((*entry).clone());
		}

		let what = describe(before);
		Err(Error::Configuration(if found.is_empty() {
			format!(
				"the screen changed since the snapshot: @{ref_id} {what} is no longer on it; take \
				 a new snapshot"
			)
		} else {
			format!(
				"the screen changed since the snapshot: {} elements are now like @{ref_id} {what}; \
				 take a new snapshot to pick one",
				found.len()
			)
		}))
	}

	/// Looks up a ref (accepting `"e3"`, `"@e3"`, `"e3@<hash>"`, or
	/// `"@e3@<hash>"`), validating that the table belongs to `expected_target`
	/// and that any hash pin matches this snapshot.
	pub fn resolve(&self, expected_target: &RefTarget, raw_ref: &str) -> Result<&RefEntry, Error> {
		let (_, entry) = self.resolve_with_id(expected_target, raw_ref)?;
		Ok(entry)
	}

	/// Like [`Self::resolve`], also returning the normalized ref id (`"e3"`).
	pub fn resolve_with_id<'a>(
		&self,
		expected_target: &RefTarget,
		raw_ref: &'a str,
	) -> Result<(&'a str, &RefEntry), Error> {
		if &self.target != expected_target {
			return Err(Error::Configuration(format!(
				"snapshot ref table belongs to a different target (expected {}, found {}); take a \
				 `snapshot` first",
				expected_target.describe(),
				self.target.describe()
			)));
		}

		let parsed = parse_ref(raw_ref)?;

		if let Some(expected_hash) = parsed.hash
			&& expected_hash != self.hash
		{
			return Err(Error::Configuration(format!(
				"snapshot ref {raw_ref:?} does not match the current snapshot ({}): the screen \
				 was snapshotted again since; take a new snapshot",
				self.hash
			)));
		}

		if let Some(entry) = self.refs.get(parsed.id) {
			return Ok((parsed.id, entry));
		}

		match self.highest_ref() {
			Some(highest) => Err(Error::Configuration(format!(
				"unknown ref {raw_ref:?}; highest ref in the last snapshot is {highest}"
			))),
			None => Err(Error::Configuration(format!(
				"unknown ref {raw_ref:?}; the last snapshot had no actionable elements"
			))),
		}
	}

	/// Highest numbered ref (`eN`) in this table, if any.
	#[must_use]
	pub fn highest_ref(&self) -> Option<String> {
		self.refs
			.keys()
			.filter_map(|key| key.strip_prefix('e')?.parse::<usize>().ok())
			.max()
			.map(|n| format!("e{n}"))
	}
}

/// Formats the human-readable step `value` reported when a ref is tapped or
/// typed into (e.g. `tapped e3 button "Save" at 600,1210`).
#[must_use]
pub fn format_ref_action(verb: &str, ref_id: &str, entry: &RefEntry, x: i64, y: i64) -> String {
	let mut out = verb.to_owned();

	if !ref_id.is_empty() {
		let _ = write!(out, " {ref_id}");
	}

	if entry.role.is_some() || entry.label.is_some() {
		let _ = write!(out, " {}", describe(entry));
	}

	let _ = write!(out, " at {x},{y}");

	if entry.disabled {
		out.push_str(", which is disabled");
	}

	out
}

/// Parsed and formatted snapshot result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotResult {
	/// Full output text: either `screen WxH hash=<hex>\n<body>` or
	/// `unchanged hash=<hex>`.
	pub output: String,
	/// Stable 12-hex-char hash of the rendered body, screen size, and ref
	/// bounds.
	pub hash: String,
	/// Screen width in snapshot units.
	pub width: i64,
	/// Screen height in snapshot units.
	pub height: i64,
	/// Actionable refs extracted in document order.
	pub refs: BTreeMap<String, RefEntry>,
	/// Whether `unchanged_since` matched `hash`.
	pub unchanged: bool,
	/// Every printed element in document order, with or without a ref.
	pub shown: Vec<RefEntry>,
	/// Elements of the page that are not on the screen, with the way to them:
	/// further down, or on another page of the home screen.
	pub beside: Vec<(Direction, RefEntry)>,
	/// The part of the screen under the on-screen keyboard, if one is open.
	pub keyboard: Option<Bounds>,
	/// The parts of an Apple screen that show a web page.
	pub pages: Vec<Bounds>,
	/// Whether elements lie over each other and the tree doesn't say which of
	/// them can be seen.
	pub overlapping: bool,
}

/// Parses a ref string (`"e3"`, `"@e3"`, `"e3@<hash>"`, or `"@e3@<hash>"`).
pub fn parse_ref(raw: &str) -> Result<ParsedRef<'_>, Error> {
	super::remote::validate_no_nul(raw, "snapshot ref")?;
	let trimmed = raw.trim();
	let stripped = trimmed.strip_prefix('@').unwrap_or(trimmed);

	if stripped.is_empty() {
		return Err(Error::Configuration(
			"snapshot ref must not be empty (expected e.g. `e1`, `@e1`, or `e1@<hash>`)".to_owned(),
		));
	}

	if let Some((id, pin)) = stripped.split_once('@') {
		if id.is_empty() {
			return Err(Error::Configuration(
				"snapshot ref id before `@` must not be empty (expected e.g. `e1@<hash>`)"
					.to_owned(),
			));
		}

		if pin.is_empty() || pin.contains('@') || pin.chars().any(char::is_whitespace) {
			return Err(Error::Configuration(format!(
				"invalid snapshot hash pin in {raw:?} (expected e.g. `e1@<hash>`)"
			)));
		}
		return Ok(ParsedRef {
			id,
			hash: Some(pin),
		});
	}

	Ok(ParsedRef {
		id: stripped,
		hash: None,
	})
}

/// Normalizes a ref string (`"@e3"`, `"e3"`, or `"@e3@<hash>"` -> `"e3"`).
pub fn normalize_ref(raw: &str) -> Result<&str, Error> {
	Ok(parse_ref(raw)?.id)
}

/// Computes the stable on-disk path for a target's ref table:
/// `<target.artifacts>/refs/<key>.json`.
#[must_use]
pub fn ref_table_path(target: &Target) -> PathBuf {
	let key = target_storage_key(&RefTarget::from_target(target));
	target.artifacts.join("refs").join(format!("{key}.json"))
}

/// Where the app is kept that the last command on a computer used, beside the
/// refs of its last snapshot.
fn application_path(target: &Target) -> PathBuf {
	ref_table_path(target).with_extension("app.json")
}

pub(super) fn save_application(target: &Target, application: &Application) -> Result<(), Error> {
	write_atomic(&application_path(target), &serde_json::to_vec(application)?)
}

pub(super) fn last_application(target: &Target) -> Option<Application> {
	let kept = std::fs::read(application_path(target)).ok()?;
	serde_json::from_slice(&kept).ok()
}

/// Filename-safe, length-bounded, case-sensitive encoding of `(kind, remote,
/// device)`: a sanitized prefix of at most 40 characters plus a 16-hex-digit
/// hash of the full, case-sensitive identity.
#[must_use]
pub fn target_storage_key(target: &RefTarget) -> String {
	let mut canonical = String::new();
	canonical.push_str(target.kind.as_str());
	canonical.push('\0');

	match target.remote.as_deref() {
		Some(name) => {
			canonical.push_str("R:");
			canonical.push_str(name);
		}
		None => canonical.push('L'),
	}

	canonical.push('\0');

	match target.device.as_deref() {
		Some(id) => {
			canonical.push_str("D:");
			canonical.push_str(id);
		}
		None => canonical.push('N'),
	}

	let hash16 = stable_hash_hex64(&canonical);

	let mut raw_prefix = target.kind.as_str().to_owned();

	if let Some(remote) = target.remote.as_deref() {
		raw_prefix.push('-');
		raw_prefix.push_str(remote);
	}

	if let Some(device) = target.device.as_deref() {
		raw_prefix.push('-');
		raw_prefix.push_str(device);
	}

	let mut prefix = String::with_capacity(MAX_STORAGE_PREFIX_CHARS);
	let mut prev_dash = true;

	for ch in raw_prefix.chars() {
		let lower = ch.to_ascii_lowercase();

		if lower.is_ascii_lowercase() || lower.is_ascii_digit() || lower == '_' {
			prefix.push(lower);
			prev_dash = false;
		} else if !prev_dash {
			prefix.push('-');
			prev_dash = true;
		}

		if prefix.len() >= MAX_STORAGE_PREFIX_CHARS {
			break;
		}
	}

	while prefix.ends_with(['-', '_']) {
		prefix.pop();
	}

	if prefix.is_empty() {
		prefix.push_str("target");
	}

	format!("{prefix}-{hash16}")
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Error> {
	static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

	if let Some(parent) = path.parent() {
		std::fs::create_dir_all(parent)?;
	}

	let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
	let stem = path
		.file_name()
		.and_then(|name| name.to_str())
		.unwrap_or("refs");
	let tmp_name = format!(".{stem}.{}.{seq}.tmp", std::process::id());
	let tmp_path = path.with_file_name(tmp_name);

	if let Err(error) = std::fs::write(&tmp_path, bytes) {
		let _ = std::fs::remove_file(&tmp_path);

		return Err(Error::Io(error));
	}

	if let Err(error) = std::fs::rename(&tmp_path, path) {
		let _ = std::fs::remove_file(&tmp_path);

		return Err(Error::Io(error));
	}

	Ok(())
}

/// Saves a [`RefTable`] atomically to `path`, creating parent
/// directories as needed.
pub fn save_ref_table(path: &Path, table: &RefTable) -> Result<(), Error> {
	let json = serde_json::to_vec_pretty(table)?;
	write_atomic(path, &json)
}

/// Loads the [`RefTable`] of the last snapshot from `path`.
pub fn load_ref_table(path: &Path) -> Result<RefTable, Error> {
	match std::fs::read(path) {
		// A table this version can't read is as good as none.
		Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| no_snapshot_error()),

		Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(no_snapshot_error()),
		Err(error) => Err(Error::Io(error)),
	}
}

fn no_snapshot_error() -> Error {
	Error::Configuration(
		"refs come from a snapshot, and there is none of this target yet; take a `snapshot` first, \
		 from the same directory"
			.to_owned(),
	)
}

/// Strips the trailing `UI hierchary dumped to: /dev/tty` line (sic) that
/// Android's `uiautomator dump` appends after `</hierarchy>`.
#[must_use]
pub fn clean_xml(raw: &str) -> &str {
	let trimmed = raw.trim_start_matches('\u{feff}').trim();

	if let Some(close) = trimmed.rfind('>') {
		let tail = trimmed[close + 1..].trim();

		if tail.is_empty()
			|| tail.starts_with("UI hierchary dumped to:")
			|| tail.starts_with("UI hierarchy dumped to:")
		{
			return &trimmed[..=close];
		}
	}

	trimmed
}

/// Extra per-snapshot hints kept internal to device control.
#[derive(Debug, Default)]
pub(super) struct ScreenHints {
	/// Bounds of `textfield` elements whose raw text attribute was empty.
	pub(super) empty_inputs: Vec<Bounds>,
}

/// Parses an Android or Apple accessibility XML dump and renders the compact
/// snapshot text, hash, screen size, and ref map.
///
/// Enforces [`MAX_XML_BYTES`], [`MAX_WALK_DEPTH`], [`MAX_PRINTED_NODES`],
/// [`MAX_INDENT_DEPTH`], and [`MAX_OUTPUT_BYTES`] iteratively during the walk.
pub fn render_snapshot(raw_xml: &str, options: &SnapshotOptions) -> Result<SnapshotResult, Error> {
	render_snapshot_with_hints(raw_xml, options).map(|(result, _)| result)
}

pub(super) fn render_snapshot_with_hints(
	raw_xml: &str,
	options: &SnapshotOptions,
) -> Result<(SnapshotResult, ScreenHints), Error> {
	let cleaned = clean_xml(raw_xml);

	if cleaned.is_empty() {
		return Err(Error::Response(
			"accessibility tree XML was empty".to_owned(),
		));
	}

	if cleaned.len() > MAX_XML_BYTES {
		return Err(Error::Response(format!(
			"accessibility tree XML exceeds maximum size of {MAX_XML_BYTES} bytes (got {} bytes)",
			cleaned.len()
		)));
	}

	let doc = parse_tree(cleaned)?;
	// A Mac's tree is in other words than an iPhone's.
	let tidied = mac::tidy(doc.root_element());
	let doc = match &tidied {
		Some(tidied) => parse_tree(tidied)?,
		None => doc,
	};
	let root = doc.root_element();
	let flavor = detect_flavor(root);
	let screen = detect_screen(root, flavor);
	let (width, height) = (screen.x2, screen.y2);

	let layout = match flavor {
		XmlFlavor::Apple => apple::Layout::read(root),
		XmlFlavor::Android => apple::Layout::with_keyboard(
			root.attribute("keyboard")
				.and_then(parse_android_bounds)
				.filter(|bounds| !bounds.is_empty()),
		),
	};

	let mut lines = Vec::new();
	let mut refs = BTreeMap::new();
	let ctx = WalkContext {
		flavor,
		screen,
		layout,
	};
	let mut shown = Vec::new();
	let mut beside = Vec::new();
	let mut empty_inputs = Vec::new();
	let left_out = walk_and_format(
		root,
		&ctx,
		options,
		&mut refs,
		&mut shown,
		&mut beside,
		&mut empty_inputs,
		&mut lines,
	);

	let body = lines.join("\n");
	let hash = snapshot_hash(&format!("{body}{left_out}"), width, height, &refs);
	let unchanged = options.unchanged_since.as_deref().is_some_and(|since| {
		let candidate = since.trim();
		let candidate = candidate.strip_prefix("hash=").unwrap_or(candidate);
		candidate == hash
	});

	let output = if unchanged {
		format!("unchanged hash={hash}")
	} else if body.is_empty() {
		format!("screen {width}x{height} hash={hash}")
	} else {
		format!("screen {width}x{height} hash={hash}\n{body}")
	};

	Ok((
		SnapshotResult {
			output,
			hash,
			width,
			height,
			refs,
			unchanged,
			shown,
			beside,
			keyboard: ctx.layout.keyboard(),
			pages: ctx.layout.pages().to_vec(),
			overlapping: ctx.layout.is_overlapping(),
		},
		ScreenHints { empty_inputs },
	))
}

pub(super) fn parse_tree(xml: &str) -> Result<roxmltree::Document<'_>, Error> {
	roxmltree::Document::parse(xml.trim_start_matches('\u{feff}').trim())
		.map_err(|error| Error::Response(format!("parsing accessibility tree XML: {error}")))
}

fn snapshot_hash(body: &str, width: i64, height: i64, refs: &BTreeMap<String, RefEntry>) -> String {
	let mut input = String::with_capacity(body.len() + 64 + refs.len() * 32);
	input.push_str(body);
	let _ = write!(input, "\0screen={width}x{height}");

	for (ref_id, entry) in refs {
		let b = entry.bounds;
		let _ = write!(input, "\0{ref_id}={},{},{},{}", b.x1, b.y1, b.x2, b.y2);
	}

	stable_hash_hex(&input)
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
	const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
	const PRIME: u64 = 0x0000_0100_0000_01b3;

	let mut hash = OFFSET_BASIS;

	for byte in bytes {
		hash ^= u64::from(*byte);
		hash = hash.wrapping_mul(PRIME);
	}

	hash
}

fn stable_hash_hex64(text: &str) -> String {
	let mut hash = fnv1a_64(text.as_bytes());
	// Murmur3 64-bit finalizer for full avalanche across all 64 bits.
	hash ^= hash >> 33;
	hash = hash.wrapping_mul(0xff51_afd7_ed55_8ccd);
	hash ^= hash >> 33;
	hash = hash.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
	hash ^= hash >> 33;
	format!("{hash:016x}")
}

/// Stable 48-bit FNV-1a hash formatted as 12 lowercase hex characters.
#[must_use]
pub fn stable_hash_hex(text: &str) -> String {
	let hash = fnv1a_64(text.as_bytes());
	// Fold the upper 16 bits into the lower 48 so every byte contributes.
	let folded = (hash ^ (hash >> 48)) & 0x0000_ffff_ffff_ffff;
	format!("{folded:012x}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum XmlFlavor {
	Android,
	Apple,
}

fn detect_flavor(root: roxmltree::Node<'_, '_>) -> XmlFlavor {
	let tag = root.tag_name().name();

	if tag == "hierarchy" {
		return XmlFlavor::Android;
	}

	if tag == "AppiumAUT" || tag.starts_with("XCUIElementType") {
		return XmlFlavor::Apple;
	}

	if root.attribute("bounds").is_some() || root.attribute("class").is_some() {
		return XmlFlavor::Android;
	}

	if root.attribute("width").is_some() && root.attribute("height").is_some() {
		return XmlFlavor::Apple;
	}

	XmlFlavor::Android
}

/// The part of the coordinates that is on a screen. It starts at zero, except
/// on a Mac with another screen to the left of the one with the menu bar.
fn detect_screen(root: roxmltree::Node<'_, '_>, flavor: XmlFlavor) -> Bounds {
	let (x2, y2) = detect_screen_size(root, flavor);
	let start = parse_node_bounds(root, flavor).unwrap_or_default();

	Bounds {
		x1: start.x1.min(0),
		y1: start.y1.min(0),
		x2,
		y2,
	}
}

fn detect_screen_size(root: roxmltree::Node<'_, '_>, flavor: XmlFlavor) -> (i64, i64) {
	match flavor {
		XmlFlavor::Android => {
			let told = |name: &str| root.attribute(name)?.parse::<i64>().ok();
			if let (Some(width), Some(height)) = (told("width"), told("height")) {
				return (width.max(0), height.max(0));
			}

			let mut max_x = 0i64;
			let mut max_y = 0i64;
			if let Some(bounds) = parse_node_bounds(root, flavor) {
				max_x = max_x.max(bounds.x2);
				max_y = max_y.max(bounds.y2);
			}
			for child in root.children().filter(roxmltree::Node::is_element) {
				if let Some(bounds) = parse_node_bounds(child, flavor) {
					max_x = max_x.max(bounds.x2);
					max_y = max_y.max(bounds.y2);
				}
			}

			(max_x.max(0), max_y.max(0))
		}
		XmlFlavor::Apple => {
			if let Some(bounds) = parse_node_bounds(root, flavor)
				&& !bounds.is_empty()
			{
				return (bounds.x2.max(0), bounds.y2.max(0));
			}
			let mut max_x = 0i64;
			let mut max_y = 0i64;
			for child in root.children().filter(roxmltree::Node::is_element) {
				if let Some(bounds) = parse_node_bounds(child, flavor)
					&& !bounds.is_empty()
				{
					max_x = max_x.max(bounds.x2);
					max_y = max_y.max(bounds.y2);
				}
			}

			(max_x.max(0), max_y.max(0))
		}
	}
}

#[derive(Debug, Clone, Copy, Default)]
struct NodeFlags(u8);

impl NodeFlags {
	const CHECKED: u8 = 1 << 0;
	const SELECTED: u8 = 1 << 1;
	const FOCUSED: u8 = 1 << 2;
	const DISABLED: u8 = 1 << 3;
	const SCROLLABLE: u8 = 1 << 4;
	const ACTIONABLE: u8 = 1 << 5;
	const COVERED: u8 = 1 << 6;
	const EMPTY_INPUT: u8 = 1 << 7;

	fn has(self, mask: u8) -> bool {
		(self.0 & mask) != 0
	}

	fn set(&mut self, mask: u8, value: bool) {
		if value {
			self.0 |= mask;
		}
	}
}

#[derive(Debug, Clone)]
struct ElementFields {
	role: String,
	label: Option<String>,
	id: Option<String>,
	value: Option<String>,
	flags: NodeFlags,
	bounds: Option<Bounds>,
}

impl ElementFields {
	fn entry(&self, bounds: Bounds) -> RefEntry {
		RefEntry {
			bounds,
			role: Some(self.role.clone()),
			label: self.label.clone(),
			id: self.id.clone(),
			value: self.value.clone(),
			actionable: self.flags.has(NodeFlags::ACTIONABLE),
			disabled: self.flags.has(NodeFlags::DISABLED),
			covered: self.flags.has(NodeFlags::COVERED),
		}
	}
}

fn is_structural_root(tag: &str) -> bool {
	matches!(
		tag,
		"hierarchy" | "AppiumAUT" | "XCUIElementTypeApplication" | "XCUIElementTypeWindow"
	)
}

fn first_element_child<'a, 'input>(
	node: roxmltree::Node<'a, 'input>,
) -> Option<roxmltree::Node<'a, 'input>> {
	let mut cursor = node.first_child();

	while let Some(child) = cursor {
		if child.is_element() {
			return Some(child);
		}

		cursor = child.next_sibling();
	}

	None
}

fn next_element_sibling<'a, 'input>(
	node: roxmltree::Node<'a, 'input>,
) -> Option<roxmltree::Node<'a, 'input>> {
	let mut cursor = node.next_sibling();

	while let Some(sibling) = cursor {
		if sibling.is_element() {
			return Some(sibling);
		}

		cursor = sibling.next_sibling();
	}

	None
}

struct WalkFrame<'a, 'input> {
	next: Option<roxmltree::Node<'a, 'input>>,
	walk_depth: usize,
	kept_depth: usize,
	actionable_only: bool,
	suppress_duplicate_label: Option<String>,
	parent_center: Option<(i64, i64)>,
}

struct FormatBudget<'a> {
	options: &'a SnapshotOptions,
	/// What lies above, below, left, and right of the screen.
	outside: [Outside; 4],
	next_ref: usize,
	printed_nodes: usize,
	output_bytes: usize,
	omitted_nodes: usize,
	budget_exhausted: bool,
	/// The texts that `interactive` leaves out.
	left_out: String,
	refs: &'a mut BTreeMap<String, RefEntry>,
	shown: &'a mut Vec<RefEntry>,
	beside: &'a mut Vec<(Direction, RefEntry)>,
	empty_inputs: &'a mut Vec<Bounds>,
	lines: &'a mut Vec<String>,
}

/// Names of elements that are part of the page but not on the screen.
#[derive(Default)]
struct Outside {
	labels: Vec<String>,
	more: usize,
}

impl Outside {
	fn push(&mut self, label: &str) {
		let shown = escape_quoted(&truncate_chars(label, MAX_OUTSIDE_LABEL_CHARS));

		if self.labels.contains(&shown) {
			return;
		}

		if self.labels.len() < MAX_OUTSIDE_LABELS {
			self.labels.push(shown);
		} else {
			self.more += 1;
		}
	}

	fn line(&self, place: &str, direction: &str) -> Option<String> {
		if self.labels.is_empty() {
			return None;
		}
		let more = if self.more > 0 {
			format!(" and {} more", self.more)
		} else {
			String::new()
		};

		Some(format!(
			"… {place} the screen, scroll {direction} to reach: \"{}\"{more}",
			self.labels.join("\", \"")
		))
	}
}

impl FormatBudget<'_> {
	fn push_deeper_omitted(&mut self, kept_depth: usize) {
		if self.budget_exhausted {
			return;
		}

		if self
			.options
			.depth
			.is_some_and(|max| kept_depth > max as usize)
		{
			return;
		}
		let indent = kept_depth.min(MAX_INDENT_DEPTH);
		let mut line = String::with_capacity(indent * 2 + 24);

		for _ in 0..indent {
			line.push_str("  ");
		}

		line.push_str("… deeper nodes omitted");
		let added = line.len() + usize::from(!self.lines.is_empty());

		if self.output_bytes + added + OMITTED_TRAILER_RESERVE <= MAX_OUTPUT_BYTES {
			self.lines.push(line);
			self.output_bytes += added;
		}
	}

	/// Whether the element was printed already: some controls are in the tree
	/// twice, in one place.
	fn has_shown(&self, fields: &ElementFields) -> bool {
		fields.label.is_some()
			&& self.shown.iter().any(|entry| {
				Some(entry.bounds) == fields.bounds
					&& entry.actionable
					&& entry.label == fields.label
					&& entry.role.as_ref() == Some(&fields.role)
			})
	}

	fn try_print_node(&mut self, fields: &ElementFields, kept_depth: usize) -> bool {
		if self.printed_nodes >= MAX_PRINTED_NODES {
			self.budget_exhausted = true;
			self.omitted_nodes += 1;

			return false;
		}

		let actionable = fields.flags.has(NodeFlags::ACTIONABLE);
		let ref_id = actionable.then(|| format!("e{}", self.next_ref));
		let line = format_element_line(fields, kept_depth.min(MAX_INDENT_DEPTH), ref_id.as_deref());
		let added = line.len() + usize::from(!self.lines.is_empty());

		if self.output_bytes + added + OMITTED_TRAILER_RESERVE > MAX_OUTPUT_BYTES {
			self.budget_exhausted = true;
			self.omitted_nodes += 1;

			return false;
		}

		if ref_id.is_some() {
			self.next_ref += 1;
		}

		if let Some(bounds) = fields.bounds {
			if fields.flags.has(NodeFlags::EMPTY_INPUT) {
				self.empty_inputs.push(bounds);
			}

			let entry = fields.entry(bounds);

			if let Some(id) = ref_id {
				self.refs.insert(id, entry.clone());
			}

			self.shown.push(entry);
		}

		self.lines.push(line);
		self.output_bytes += added;
		self.printed_nodes += 1;
		true
	}
}

struct WalkContext {
	flavor: XmlFlavor,
	screen: Bounds,
	layout: apple::Layout,
}

/// The part of `bounds` on the screen, or all of it when the screen's size
/// isn't known.
fn clip(bounds: Bounds, screen: Bounds) -> Option<Bounds> {
	if bounds.is_empty() || screen.is_empty() {
		return (!bounds.is_empty()).then_some(bounds);
	}

	bounds.overlap(screen)
}

impl WalkContext {
	/// The part of the screen an element can show in.
	fn window(&self, xml: roxmltree::Node<'_, '_>) -> Bounds {
		self.layout.window(xml).unwrap_or(self.screen)
	}

	/// The part of an element's `bounds` that shows.
	fn shown_part(&self, xml: roxmltree::Node<'_, '_>, bounds: Bounds) -> Option<Bounds> {
		let on_screen = clip(bounds, self.screen)?;

		match self.layout.window(xml) {
			Some(window) => on_screen.overlap(window),
			None => Some(on_screen),
		}
	}
}

struct NodeState {
	walk_depth: usize,
	kept_depth: usize,
	actionable_only: bool,
	suppress_duplicate_label: Option<String>,
	/// The middle of the actionable element whose label is suppressed below
	/// it, where a touch on it lands.
	parent_center: Option<(i64, i64)>,
}

fn push_children_frame<'a, 'input>(
	stack: &mut Vec<WalkFrame<'a, 'input>>,
	budget: &mut FormatBudget<'_>,
	xml: roxmltree::Node<'a, 'input>,
	state: NodeState,
) {
	let Some(first_child) = first_element_child(xml) else {
		return;
	};

	if budget
		.options
		.depth
		.is_some_and(|max| state.kept_depth > max as usize)
	{
		return;
	}

	if state.walk_depth + 1 >= MAX_WALK_DEPTH {
		budget.push_deeper_omitted(state.kept_depth);

		return;
	}

	stack.push(WalkFrame {
		next: Some(first_child),
		walk_depth: state.walk_depth + 1,
		kept_depth: state.kept_depth,
		actionable_only: state.actionable_only,
		suppress_duplicate_label: state.suppress_duplicate_label,
		parent_center: state.parent_center,
	});
}

/// Whether an element is the same control as the one around it: a button that
/// fills a cell and repeats its name.
fn repeats_parent(fields: &ElementFields, state: &NodeState) -> bool {
	matches!(
		fields.role.as_str(),
		"button" | "cell" | "link" | "image" | "icon" | "text" | "view"
	) && fields.value.is_none()
		&& fields.label.is_some()
		&& fields.label == state.suppress_duplicate_label
		&& state
			.parent_center
			.zip(fields.bounds)
			.is_some_and(|((x, y), bounds)| {
				(bounds.x1..bounds.x2).contains(&x) && (bounds.y1..bounds.y2).contains(&y)
			})
}

/// Notes the name of an element beside the screen: further down the page, or on
/// the next page of a pager.
fn note_outside(
	xml: roxmltree::Node<'_, '_>,
	ctx: &WalkContext,
	bounds: Bounds,
	budget: &mut FormatBudget<'_>,
) {
	let window = ctx.window(xml);
	let across = bounds.x2 > window.x1 && bounds.x1 < window.x2;
	let along = bounds.y2 > window.y1 && bounds.y1 < window.y2;

	let side = match (across, along) {
		(true, false) => usize::from(bounds.y1 > window.y1),
		(false, true) => 2 + usize::from(bounds.x1 > window.x1),
		_ => return,
	};

	// A keyboard that slides in or out is no part of the page.
	let is_page = |node: &roxmltree::Node<'_, '_>| {
		node.is_element() && !ctx.layout.is_hidden(*node) && !apple::has_trait(*node, "KeyboardKey")
	};

	if bounds.is_empty() || !is_page(&xml) {
		return;
	}

	let fields = parse_element_fields(xml, ctx.flavor, Some(bounds));
	let label = fields.label.or_else(|| {
		xml.descendants()
			.skip(1)
			.take(MAX_FOLD_DESCENDANTS)
			.filter(is_page)
			.find_map(|inner| parse_element_fields(inner, ctx.flavor, None).label)
	});

	if let Some(label) = label {
		budget.outside[side].push(&label);
	}

	let way = [
		Direction::Up,
		Direction::Down,
		Direction::Left,
		Direction::Right,
	][side];
	let room = MAX_BESIDE.saturating_sub(budget.beside.len());
	budget.beside.extend(
		xml.descendants()
			.filter(is_page)
			.filter_map(|inner| {
				let bounds = parse_node_bounds(inner, ctx.flavor)?;
				let fields = parse_element_fields(inner, ctx.flavor, Some(bounds));
				(fields.label.is_some() || fields.id.is_some()).then(|| (way, fields.entry(bounds)))
			})
			.take(room),
	);
}

/// Whether something in `xml` is on the screen, when `xml` itself is not.
fn reaches_screen(xml: roxmltree::Node<'_, '_>, ctx: &WalkContext) -> bool {
	xml.descendants()
		.skip(1)
		.filter(roxmltree::Node::is_element)
		.filter_map(|inner| Some((inner, parse_node_bounds(inner, ctx.flavor)?)))
		.any(|(inner, bounds)| ctx.shown_part(inner, bounds).is_some())
}

fn is_suppressed_duplicate_label(
	xml: roxmltree::Node<'_, '_>,
	ctx: &WalkContext,
	fields: &ElementFields,
	suppress_duplicate_label: Option<&str>,
	remaining_depth: usize,
) -> bool {
	!fields.flags.has(NodeFlags::ACTIONABLE)
		&& fields.label.is_some()
		&& fields.label.as_deref() == suppress_duplicate_label
		&& fields.value.is_none()
		&& !fields.flags.has(NodeFlags::CHECKED)
		&& !fields.flags.has(NodeFlags::SELECTED)
		&& !fields.flags.has(NodeFlags::FOCUSED)
		&& !has_actionable_descendant_iter(xml, ctx.flavor, ctx.screen, remaining_depth)
}

fn visit_walk_node<'a, 'input>(
	xml: roxmltree::Node<'a, 'input>,
	ctx: &WalkContext,
	state: NodeState,
	stack: &mut Vec<WalkFrame<'a, 'input>>,
	budget: &mut FormatBudget<'_>,
) {
	if is_structural_root(xml.tag_name().name()) {
		push_children_frame(
			stack,
			budget,
			xml,
			NodeState {
				suppress_duplicate_label: None,
				parent_center: None,
				..state
			},
		);

		return;
	}

	let bounds = match parse_node_bounds(xml, ctx.flavor) {
		// The pages of the home screen have no size of their own, and neither
		// do some containers in apps; what is in them does.
		Some(rect) if rect.is_empty() && ctx.flavor == XmlFlavor::Apple => {
			push_children_frame(stack, budget, xml, state);
			return;
		}

		Some(rect) => {
			let clipped = ctx.shown_part(xml, rect);
			// A page in Safari scrolls away with the box it began in, while its
			// content is longer than that and still here.
			if clipped.is_none() && ctx.flavor == XmlFlavor::Apple && reaches_screen(xml, ctx) {
				push_children_frame(stack, budget, xml, state);
				return;
			}
			if clipped.is_none() {
				if !ctx.layout.is_skipped(xml) {
					note_outside(xml, ctx, rect, budget);
				}
				return;
			}

			clipped
		}
		None => None,
	};

	if ctx.layout.is_skipped(xml) {
		push_children_frame(stack, budget, xml, state);

		return;
	}

	let mut fields = parse_element_fields(xml, ctx.flavor, bounds);

	if let Some(touch) = ctx
		.layout
		.touch(xml)
		.and_then(|touch| ctx.shown_part(xml, touch))
	{
		fields.bounds = Some(touch);
	}

	if fields
		.bounds
		.is_some_and(|bounds| ctx.layout.under_keyboard(xml, bounds))
	{
		fields.flags.set(NodeFlags::COVERED, true);
	}
	let actionable = fields.flags.has(NodeFlags::ACTIONABLE);

	if actionable && (repeats_parent(&fields, &state) || budget.has_shown(&fields)) {
		push_children_frame(stack, budget, xml, state);

		return;
	}

	if state.actionable_only && !actionable {
		push_children_frame(
			stack,
			budget,
			xml,
			NodeState {
				actionable_only: true,
				suppress_duplicate_label: None,
				..state
			},
		);

		return;
	}

	let remaining_depth = MAX_WALK_DEPTH.saturating_sub(state.walk_depth + 1);
	if is_suppressed_duplicate_label(
		xml,
		ctx,
		&fields,
		state.suppress_duplicate_label.as_deref(),
		remaining_depth,
	) {
		return;
	}

	let mut child_actionable_only = false;

	if actionable && !fields.flags.has(NodeFlags::SCROLLABLE) && fields.label.is_none() {
		let collected =
			collect_non_actionable_labels_iter(xml, ctx.flavor, ctx.screen, remaining_depth);

		if !collected.is_empty() {
			fields.label = Some(collected.join(", "));
			child_actionable_only = true;
		}
	}

	// `toolbar "Toolbar"` says nothing.
	let named = fields
		.label
		.as_deref()
		.is_some_and(|label| !label.eq_ignore_ascii_case(&fields.role));
	let kept = actionable || (named && !budget.options.interactive);

	if !kept {
		if named {
			budget
				.left_out
				.extend(fields.label.iter().flat_map(|label| ["\0", label]));
		}

		push_children_frame(stack, budget, xml, state);

		return;
	}

	if budget
		.options
		.depth
		.is_some_and(|max| state.kept_depth > max as usize)
	{
		return;
	}

	if !budget.try_print_node(&fields, state.kept_depth) {
		return;
	}

	let parent_center = fields.bounds.map(Bounds::center);
	let one_thing = actionable && !fields.flags.has(NodeFlags::SCROLLABLE);
	let child_suppress = if one_thing || fields.role == "heading" {
		fields.label
	} else {
		None
	};

	push_children_frame(
		stack,
		budget,
		xml,
		NodeState {
			walk_depth: state.walk_depth,
			kept_depth: state.kept_depth + 1,
			actionable_only: child_actionable_only,
			suppress_duplicate_label: child_suppress,
			parent_center,
		},
	);
}

#[expect(
	clippy::too_many_arguments,
	reason = "internal snapshot walk accumulators"
)]
fn walk_and_format(
	root: roxmltree::Node<'_, '_>,
	ctx: &WalkContext,
	options: &SnapshotOptions,
	refs: &mut BTreeMap<String, RefEntry>,
	shown: &mut Vec<RefEntry>,
	beside: &mut Vec<(Direction, RefEntry)>,
	empty_inputs: &mut Vec<Bounds>,
	lines: &mut Vec<String>,
) -> String {
	let mut budget = FormatBudget {
		options,
		outside: Default::default(),
		next_ref: 1,
		printed_nodes: 0,
		output_bytes: 0,
		omitted_nodes: 0,
		budget_exhausted: false,
		left_out: String::new(),
		refs,
		shown,
		beside,
		empty_inputs,
		lines,
	};

	let mut stack = vec![WalkFrame {
		next: Some(root),
		walk_depth: 0,
		kept_depth: 0,
		actionable_only: false,
		suppress_duplicate_label: None,
		parent_center: None,
	}];

	while let Some(frame) = stack.last_mut() {
		let Some(xml) = frame.next else {
			stack.pop();
			continue;
		};
		frame.next = next_element_sibling(xml);

		if !xml.is_element() || ctx.layout.is_hidden(xml) {
			continue;
		}

		if budget.budget_exhausted {
			budget.omitted_nodes += 1;
			continue;
		}

		let state = NodeState {
			walk_depth: frame.walk_depth,
			kept_depth: frame.kept_depth,
			actionable_only: frame.actionable_only,
			suppress_duplicate_label: frame.suppress_duplicate_label.clone(),
			parent_center: frame.parent_center,
		};
		visit_walk_node(xml, ctx, state, &mut stack, &mut budget);
	}

	// With a hardware keyboard, the one on the screen waits below it.
	let on_screen = |keyboard: &Bounds| keyboard.y1 < ctx.screen.y2;
	let covers = budget
		.shown
		.iter()
		.any(|entry| entry.actionable && entry.covered);
	let keyboard = ctx.layout.keyboard().filter(on_screen).map(|keyboard| {
		format!(
			"… the keyboard is open and covers the screen from y={}{}",
			keyboard.y1,
			if covers {
				"; just act on what is under it, which uncovers it first"
			} else {
				""
			}
		)
	});

	let sides = [
		("above", "up"),
		("below", "down"),
		("left of", "left"),
		("right of", "right"),
	];
	let outside: Vec<String> = std::mem::take(&mut budget.outside)
		.iter()
		.zip(sides)
		.filter_map(|(names, (place, direction))| names.line(place, direction))
		.collect();

	let note = root.attribute("note").map(|note| format!("… {note}"));

	// Without this, a page that answers a tap with a text looks as if nothing
	// happened, and an agent taps again.
	let left_out = (!budget.left_out.is_empty())
		.then(|| "… there are texts too; `interactive` leaves them out".to_owned());

	for line in note
		.into_iter()
		.chain(keyboard)
		.chain(outside)
		.chain(left_out)
	{
		if budget.output_bytes + line.len() + OMITTED_TRAILER_RESERVE < MAX_OUTPUT_BYTES {
			budget.output_bytes += line.len() + 1;
			budget.lines.push(line);
		}
	}

	if budget.omitted_nodes > 0 {
		let noun = if budget.omitted_nodes == 1 {
			"node"
		} else {
			"nodes"
		};

		budget
			.lines
			.push(format!("… {} {noun} omitted", budget.omitted_nodes));
	}

	budget.left_out
}

fn collect_non_actionable_labels_iter(
	parent: roxmltree::Node<'_, '_>,
	flavor: XmlFlavor,
	screen: Bounds,
	max_rel_depth: usize,
) -> Vec<String> {
	let mut out = Vec::new();

	if max_rel_depth == 0 {
		return out;
	}

	let mut stack = Vec::new();

	if let Some(first) = first_element_child(parent) {
		stack.push((Some(first), 1usize));
	}

	let mut visited = 0usize;

	while let Some((cursor, depth_ref)) = stack.last_mut() {
		let Some(xml) = *cursor else {
			stack.pop();
			continue;
		};
		*cursor = next_element_sibling(xml);
		let depth = *depth_ref;

		if visited >= MAX_FOLD_DESCENDANTS {
			break;
		}

		visited += 1;

		if !xml.is_element() || xml.attribute("visible") == Some("false") {
			continue;
		}

		let bounds = match parse_node_bounds(xml, flavor) {
			Some(rect) => match clip(rect, screen) {
				Some(clipped) => Some(clipped),
				None => continue,
			},

			None => None,
		};

		let fields = parse_element_fields(xml, flavor, bounds);

		if fields.flags.has(NodeFlags::ACTIONABLE) {
			continue;
		}

		if let Some(label) = fields.label
			&& out.last() != Some(&label)
		{
			out.push(label);
		}

		if depth < max_rel_depth
			&& let Some(first_child) = first_element_child(xml)
		{
			stack.push((Some(first_child), depth + 1));
		}
	}

	out
}

fn has_actionable_descendant_iter(
	parent: roxmltree::Node<'_, '_>,
	flavor: XmlFlavor,
	screen: Bounds,
	max_rel_depth: usize,
) -> bool {
	if max_rel_depth == 0 {
		return false;
	}

	let mut stack = Vec::new();

	if let Some(first) = first_element_child(parent) {
		stack.push((Some(first), 1usize));
	}

	let mut visited = 0usize;

	while let Some((cursor, depth_ref)) = stack.last_mut() {
		let Some(xml) = *cursor else {
			stack.pop();
			continue;
		};
		*cursor = next_element_sibling(xml);
		let depth = *depth_ref;

		if visited >= MAX_FOLD_DESCENDANTS {
			return true;
		}

		visited += 1;

		if !xml.is_element() || xml.attribute("visible") == Some("false") {
			continue;
		}

		let bounds = match parse_node_bounds(xml, flavor) {
			Some(rect) => match clip(rect, screen) {
				Some(clipped) => Some(clipped),
				None => continue,
			},

			None => None,
		};

		let fields = parse_element_fields(xml, flavor, bounds);

		if fields.flags.has(NodeFlags::ACTIONABLE) {
			return true;
		}

		if depth < max_rel_depth
			&& let Some(first_child) = first_element_child(xml)
		{
			stack.push((Some(first_child), depth + 1));
		}
	}

	false
}

fn format_element_line(
	fields: &ElementFields,
	indent_level: usize,
	ref_id: Option<&str>,
) -> String {
	let mut line = String::new();

	for _ in 0..indent_level {
		line.push_str("  ");
	}

	if let Some(id) = ref_id {
		let _ = write!(line, "@{id} ");
	}

	line.push_str(&fields.role);

	if let Some(label) = &fields.label {
		let shown = escape_quoted(&truncate_chars(label, MAX_LABEL_CHARS));
		let _ = write!(line, " \"{shown}\"");
	}

	if let Some(id) = &fields.id {
		let _ = write!(line, " id={id}");
	}

	if let Some(value) = &fields.value {
		let limit = if fields.role == "textfield" {
			MAX_INPUT_CHARS
		} else {
			MAX_VALUE_CHARS
		};
		let shown = escape_quoted(&truncate_chars(value, limit));
		let _ = write!(line, " value=\"{shown}\"");
	}

	if fields.flags.has(NodeFlags::CHECKED) {
		line.push_str(" checked");
	}

	if fields.flags.has(NodeFlags::SELECTED) {
		line.push_str(" selected");
	}

	if fields.flags.has(NodeFlags::FOCUSED) {
		line.push_str(" focused");
	}

	if fields.flags.has(NodeFlags::DISABLED) {
		line.push_str(" disabled");
	}

	if fields.flags.has(NodeFlags::SCROLLABLE) {
		line.push_str(" scrollable");
	}

	if ref_id.is_some() && fields.flags.has(NodeFlags::COVERED) {
		line.push_str(" under-keyboard");
	}

	line
}

fn parse_element_fields(
	xml: roxmltree::Node<'_, '_>,
	flavor: XmlFlavor,
	bounds: Option<Bounds>,
) -> ElementFields {
	match flavor {
		XmlFlavor::Android => parse_android_element(xml, bounds),
		XmlFlavor::Apple => parse_apple_element(xml, bounds),
	}
}

fn parse_android_element(xml: roxmltree::Node<'_, '_>, bounds: Option<Bounds>) -> ElementFields {
	let raw_class = xml
		.attribute("class")
		.filter(|value| !value.is_empty())
		.unwrap_or_else(|| xml.tag_name().name());

	// The page of a browser that keeps to itself what is on it.
	let hidden = xml.attribute("hidden-page") == Some("true");

	let role = match normalize_android_role(raw_class) {
		_ if hidden => "webview".to_owned(),

		role if matches!(role.as_str(), "text" | "view") && xml.attribute("heading").is_some() => {
			"heading".to_owned()
		}

		role => role,
	};

	let empty_input = role == "textfield" && xml.attribute("text").unwrap_or_default().is_empty();
	let text = xml.attribute("text").and_then(if role == "textfield" {
		clean_lines
	} else {
		clean_text
	});

	let desc = xml.attribute("content-desc").and_then(clean_text);
	let hint = xml.attribute("hint").and_then(clean_text);

	let (label, value) = if role == "textfield" {
		if desc.is_some() && text.is_some() && desc != text {
			(desc, text)
		} else if hint.is_some() && text.is_some() && hint != text {
			(hint, text)
		} else {
			(text.or(desc).or(hint), None)
		}
	} else {
		let state = android_state(xml, &role);
		let unknown = hidden.then(|| "contents unknown".to_owned());
		(text.or(desc), unknown.or(state))
	};

	let id = xml
		.attribute("resource-id")
		.and_then(strip_android_resource_prefix);

	let mut flags = NodeFlags::default();
	flags.set(NodeFlags::EMPTY_INPUT, empty_input);
	flags.set(NodeFlags::CHECKED, xml.attribute("checked") == Some("true"));
	flags.set(
		NodeFlags::SELECTED,
		xml.attribute("selected") == Some("true"),
	);
	flags.set(NodeFlags::FOCUSED, xml.attribute("focused") == Some("true"));
	flags.set(
		NodeFlags::DISABLED,
		xml.attribute("enabled") == Some("false"),
	);
	let scrollable = xml.attribute("scrollable") == Some("true");
	flags.set(NodeFlags::SCROLLABLE, scrollable);

	let clickable = xml.attribute("clickable") == Some("true");
	let long_clickable = xml.attribute("long-clickable") == Some("true");
	let checkable = xml.attribute("checkable") == Some("true");
	let focusable = xml.attribute("focusable") == Some("true");
	flags.set(
		NodeFlags::ACTIONABLE,
		bounds.is_some()
			&& (clickable
				|| long_clickable
				|| checkable || scrollable
				// Android calls neither clickable when only their app does more
				// with a tap than the control itself.
				|| (matches!(role.as_str(), "textfield" | "slider") && focusable)),
	);

	ElementFields {
		role,
		label,
		id,
		value,
		flags,
		bounds,
	}
}

/// What a control says about itself besides its name: "Expanded", or where a
/// slider is. That a switch is on shows without it.
fn android_state(xml: roxmltree::Node<'_, '_>, role: &str) -> Option<String> {
	if xml.attribute("checkable") == Some("true") {
		return match xml.attribute("checked") {
			Some("mixed") => Some("partly checked".to_owned()),
			Some("unknown") => Some("state unknown".to_owned()),
			_ => None,
		};
	}

	// Chromium tells it only to a screen reader. Our helper asks the page and
	// Appium's driver doesn't.
	if matches!(role, "checkbox" | "radio" | "switch")
		&& xml
			.ancestors()
			.any(|outer| outer.attribute("class") == Some("android.webkit.WebView"))
	{
		return Some("state unknown".to_owned());
	}

	xml.attribute("state").and_then(clean_text).or_else(|| {
		let mut numbers = xml
			.attribute("range")?
			.split(',')
			.map(str::parse::<f32>)
			.map(Result::ok);
		let (from, to, at) = (numbers.next()??, numbers.next()??, numbers.next()??);
		let share = (at - from) / (to - from) * 100.0;
		share.is_finite().then(|| format!("{share:.0}%"))
	})
}

fn parse_apple_element(xml: roxmltree::Node<'_, '_>, bounds: Option<Bounds>) -> ElementFields {
	let raw_type = xml
		.attribute("type")
		.filter(|value| !value.is_empty())
		.unwrap_or_else(|| xml.tag_name().name());
	let role = if let Some(role) = xml.attribute("role") {
		role.to_owned()
	} else if apple::is_web_select(xml) {
		"select".to_owned()
	} else {
		let role = normalize_apple_role(raw_type);

		if matches!(role.as_str(), "view" | "text") && apple::has_trait(xml, "Header") {
			"heading".to_owned()
		} else {
			role
		}
	};

	let raw_label = xml
		.attribute("label")
		.and_then(clean_text)
		.or_else(|| xml.attribute("title").and_then(clean_text));
	let raw_name = xml.attribute("name").and_then(clean_text);
	let raw_identifier = xml.attribute("identifier").and_then(clean_id);
	let placeholder = xml.attribute("placeholderValue").and_then(clean_text);

	// Without a label, `name` is an identifier the app's code gave a view. Only
	// a bar's or an alert's is its title.
	let titled = matches!(role.as_str(), "navbar" | "alert" | "tabbar");
	let internal = raw_label.is_none() && xml.attribute("label").is_none() && !titled;
	let label = raw_label
		.clone()
		.or_else(|| placeholder.clone())
		.or_else(|| raw_name.clone().filter(|_| !internal));
	let id = raw_identifier
		.or_else(|| {
			raw_name
				.filter(|_| raw_label.is_some() || internal)
				.and_then(|name| clean_id(&name))
		})
		.filter(|id| Some(id) != label.as_ref());

	// A heading's is its level.
	let raw_value = xml
		.attribute("value")
		.and_then(if role == "textfield" {
			clean_lines
		} else {
			clean_text
		})
		.filter(|_| role != "heading");
	let is_toggle = matches!(role.as_str(), "switch" | "checkbox" | "radio");
	let checked = xml.attribute("checked") == Some("true")
		|| (is_toggle && matches!(raw_value.as_deref(), Some("1" | "true")));
	let value = if is_toggle && matches!(raw_value.as_deref(), Some("0" | "1" | "true" | "false")) {
		None
	} else if raw_value.is_some() && raw_value != label && raw_value != placeholder {
		raw_value
	} else {
		None
	};

	let mut flags = NodeFlags::default();
	flags.set(NodeFlags::CHECKED, checked);
	flags.set(
		NodeFlags::SELECTED,
		xml.attribute("selected") == Some("true") || apple::has_trait(xml, "Selected"),
	);
	flags.set(
		NodeFlags::FOCUSED,
		xml.attribute("focused") == Some("true")
			|| xml.attribute("hasKeyboardFocus") == Some("true"),
	);
	flags.set(
		NodeFlags::DISABLED,
		xml.attribute("enabled") == Some("false"),
	);
	flags.set(
		NodeFlags::SCROLLABLE,
		xml.attribute("scrollable") == Some("true") || matches!(role.as_str(), "scroll" | "list"),
	);
	flags.set(
		NodeFlags::ACTIONABLE,
		bounds.is_some()
			&& (xml.attribute("clickable") == Some("true")
				|| ["Button", "Link", "Adjustable", "ToggleButton"]
					.into_iter()
					.any(|name| apple::has_trait(xml, name))
				|| matches!(
					role.as_str(),
					"button"
						| "textfield" | "switch"
						| "checkbox" | "radio"
						| "slider" | "link"
						| "tab" | "menuitem"
						| "picker" | "stepper"
						| "segmented" | "scroll"
						| "list" | "cell" | "icon"
						| "select"
				)),
	);

	ElementFields {
		role,
		label,
		id,
		value,
		flags,
		bounds,
	}
}

fn parse_node_bounds(xml: roxmltree::Node<'_, '_>, flavor: XmlFlavor) -> Option<Bounds> {
	match flavor {
		XmlFlavor::Android => xml.attribute("bounds").and_then(parse_android_bounds),
		XmlFlavor::Apple => apple_bounds(xml),
	}
}

/// An Apple element's frame, in points.
pub(super) fn apple_bounds(xml: roxmltree::Node<'_, '_>) -> Option<Bounds> {
	let x = xml.attribute("x")?.trim().parse::<f64>().ok()?;
	let y = xml.attribute("y")?.trim().parse::<f64>().ok()?;
	let width = xml.attribute("width")?.trim().parse::<f64>().ok()?;
	let height = xml.attribute("height")?.trim().parse::<f64>().ok()?;

	if ![x, y, width, height].into_iter().all(f64::is_finite) {
		return None;
	}

	Some(Bounds {
		x1: x.round() as i64,
		y1: y.round() as i64,
		x2: (x + width).round() as i64,
		y2: (y + height).round() as i64,
	})
}

/// Parses an Android `bounds="[x1,y1][x2,y2]"` string.
pub(crate) fn parse_android_bounds(raw: &str) -> Option<Bounds> {
	let inner = raw.trim().strip_prefix('[')?.strip_suffix(']')?;
	let (first, second) = inner.split_once("][")?;
	let (x1, y1) = first.split_once(',')?;
	let (x2, y2) = second.split_once(',')?;
	Some(Bounds {
		x1: x1.trim().parse().ok()?,
		y1: y1.trim().parse().ok()?,
		x2: x2.trim().parse().ok()?,
		y2: y2.trim().parse().ok()?,
	})
}

fn strip_android_resource_prefix(raw: &str) -> Option<String> {
	let trimmed = raw.trim();

	if trimmed.is_empty() {
		return None;
	}

	let short = trimmed
		.split_once(":id/")
		.map(|(_, rest)| rest)
		.or_else(|| trimmed.rsplit_once('/').map(|(_, rest)| rest))
		.unwrap_or(trimmed);
	clean_id(short)
}

fn clean_id(raw: &str) -> Option<String> {
	let cleaned = clean_text(raw)?;
	// One with a query is made up anew each time, as Safari's tabs are.
	if cleaned.chars().any(char::is_whitespace) || (cleaned.contains('?') && cleaned.contains('='))
	{
		return None;
	}
	Some(truncate_chars(&cleaned, MAX_ID_CHARS))
}

fn sanitize_role(raw: &str) -> String {
	let mut out = String::new();

	for ch in raw.chars() {
		let lower = ch.to_ascii_lowercase();

		if lower.is_ascii_lowercase() || lower.is_ascii_digit() || lower == '_' {
			out.push(lower);

			if out.len() >= MAX_ROLE_CHARS {
				break;
			}
		}
	}

	if out.is_empty() {
		"node".to_owned()
	} else {
		out
	}
}

fn normalize_android_role(class_name: &str) -> String {
	let segment = class_name.rsplit('.').next().unwrap_or(class_name);
	let segment = segment.rsplit('$').next().unwrap_or(segment);

	match segment {
		"Button"
		| "ImageButton"
		| "AppCompatButton"
		| "MaterialButton"
		| "FloatingActionButton"
		| "ExtendedFloatingActionButton"
		| "PressButton"
		| "PressFrame"
		| "NativeColorButton" => "button".to_owned(),
		"TextView" | "AppCompatTextView" | "MaterialTextView" | "NativeLabel" => "text".to_owned(),
		"EditText"
		| "AppCompatEditText"
		| "TextInputEditText"
		| "AutoCompleteTextView"
		| "MultiAutoCompleteTextView"
		| "NativeTextArea"
		| "NativeNumberField" => "textfield".to_owned(),
		"Switch" | "SwitchCompat" | "SwitchMaterial" | "ToggleButton" => "switch".to_owned(),
		"CheckBox" | "AppCompatCheckBox" | "MaterialCheckBox" | "CheckedTextView"
		| "NativeCheckBox" => "checkbox".to_owned(),
		"RadioButton" | "AppCompatRadioButton" | "MaterialRadioButton" => "radio".to_owned(),
		"ImageView" | "AppCompatImageView" => "image".to_owned(),
		"SeekBar" | "AppCompatSeekBar" | "Slider" | "NativeSlider" => "slider".to_owned(),
		"ScrollView" | "HorizontalScrollView" | "NestedScrollView" | "NativeScrollView" => {
			"scroll".to_owned()
		}
		"RecyclerView" | "ListView" | "DropDownListView" | "GridView" => "list".to_owned(),
		"WebView" => "webview".to_owned(),
		"Spinner" | "NumberPicker" | "NativeSelectSpinner" => "picker".to_owned(),
		"ProgressBar" => "progress".to_owned(),
		"View" | "ViewGroup" | "FrameLayout" | "LinearLayout" | "RelativeLayout"
		| "ConstraintLayout" | "CoordinatorLayout" | "CardView" | "MaterialCardView" => "view".to_owned(),
		other => sanitize_role(other),
	}
}

fn normalize_apple_role(element_type: &str) -> String {
	let stripped = element_type
		.strip_prefix("XCUIElementType")
		.unwrap_or(element_type);

	match stripped {
		"Button" => "button".to_owned(),
		"StaticText" => "text".to_owned(),
		"TextField" | "SecureTextField" | "SearchField" | "TextView" => "textfield".to_owned(),
		"Switch" => "switch".to_owned(),
		"CheckBox" => "checkbox".to_owned(),
		"RadioButton" => "radio".to_owned(),
		"Image" => "image".to_owned(),
		"Icon" => "icon".to_owned(),
		"Slider" => "slider".to_owned(),
		"ScrollView" => "scroll".to_owned(),
		"Table" | "CollectionView" => "list".to_owned(),
		"WebView" => "webview".to_owned(),
		"Tab" => "tab".to_owned(),
		"Link" => "link".to_owned(),
		"Cell" => "cell".to_owned(),
		"MenuItem" => "menuitem".to_owned(),
		"PickerWheel" => "picker".to_owned(),
		"ProgressIndicator" | "ActivityIndicator" => "progress".to_owned(),
		"Alert" | "Sheet" => "alert".to_owned(),
		"NavigationBar" => "navbar".to_owned(),
		"TabBar" => "tabbar".to_owned(),
		"Toolbar" => "toolbar".to_owned(),
		"SegmentedControl" => "segmented".to_owned(),
		"Stepper" => "stepper".to_owned(),
		"Other" | "Group" | "Window" | "Application" => "view".to_owned(),
		other => sanitize_role(other),
	}
}

/// Replaces every Unicode control character (`Cc`, including `\n`, `\r`, `\t`,
/// U+0085), Unicode line/paragraph separator (`Zl` U+2028, `Zp` U+2029), and
/// whitespace with a single ASCII space, collapsing runs and trimming edges.
fn clean_text(raw: &str) -> Option<String> {
	let mut out = String::new();
	let mut prev_space = true;

	for ch in raw.chars() {
		if ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}') || ch.is_whitespace() {
			if !prev_space {
				out.push(' ');
				prev_space = true;
			}
		} else {
			out.push(ch);
			prev_space = false;
		}
	}

	if out.ends_with(' ') {
		out.pop();
	}

	if out.is_empty() { None } else { Some(out) }
}

/// Like [`clean_text`], and keeps the line breaks: in what someone typed they
/// tell whether Enter made a new line.
fn clean_lines(raw: &str) -> Option<String> {
	let lines: Vec<String> = raw
		.trim()
		.lines()
		.map(|line| clean_text(line).unwrap_or_default())
		.collect();
	let text = lines.join("\n");
	(!text.is_empty()).then_some(text)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
	if text.chars().count() <= max_chars {
		return text.to_owned();
	}

	let mut cut: String = text.chars().take(max_chars).collect();
	cut.push('…');
	cut
}

fn escape_quoted(text: &str) -> String {
	let mut out = String::with_capacity(text.len());

	for ch in text.chars() {
		match ch {
			'\\' => out.push_str("\\\\"),
			'"' => out.push_str("\\\""),
			'\n' => out.push_str("\\n"),
			other => out.push(other),
		}
	}

	out
}

#[cfg(test)]
mod tests {
	use super::*;

	const ANDROID_FIXTURE: &str = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="dev.example.app" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" selected="false" bounds="[0,0][1080,2400]">
    <node index="0" text="" resource-id="" class="android.widget.LinearLayout" package="dev.example.app" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" selected="false" bounds="[0,0][1080,2400]">
      <node index="0" text="Sign in" resource-id="dev.example.app:id/login_button" class="android.widget.Button" package="dev.example.app" content-desc="" checkable="false" checked="false" clickable="true" enabled="true" focusable="true" focused="false" scrollable="false" long-clickable="false" selected="false" bounds="[60,200][1020,340]" />
      <node index="1" text="a@example.com" resource-id="dev.example.app:id/email_input" class="android.widget.EditText" package="dev.example.app" content-desc="Email" checkable="false" checked="false" clickable="true" enabled="true" focusable="true" focused="true" scrollable="false" long-clickable="false" selected="false" bounds="[60,380][1020,500]" />
      <node index="2" text="Forgot your password?" resource-id="" class="android.widget.TextView" package="dev.example.app" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" selected="false" bounds="[60,520][600,580]" />
      <node index="3" text="Remember me" resource-id="" class="android.widget.Switch" package="dev.example.app" content-desc="" checkable="true" checked="true" clickable="true" enabled="true" focusable="true" focused="false" scrollable="false" long-clickable="false" selected="false" bounds="[60,620][1020,720]" />
      <node index="4" text="" resource-id="dev.example.app:id/continue_card" class="android.widget.LinearLayout" package="dev.example.app" content-desc="" checkable="false" checked="false" clickable="true" enabled="true" focusable="true" focused="false" scrollable="false" long-clickable="false" selected="false" bounds="[60,760][1020,880]">
        <node index="0" text="Continue with passkey" resource-id="" class="android.widget.TextView" package="dev.example.app" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" selected="false" bounds="[100,790][700,850]" />
      </node>
      <node index="5" text="Offscreen button" resource-id="" class="android.widget.Button" package="dev.example.app" content-desc="" checkable="false" checked="false" clickable="true" enabled="true" focusable="true" focused="false" scrollable="false" long-clickable="false" selected="false" bounds="[1200,200][1500,300]" />
      <node index="6" text="Zero size" resource-id="" class="android.widget.Button" package="dev.example.app" content-desc="" checkable="false" checked="false" clickable="true" enabled="true" focusable="true" focused="false" scrollable="false" long-clickable="false" selected="false" bounds="[100,900][100,900]" />
      <node index="7" text="" resource-id="dev.example.app:id/feed" class="androidx.recyclerview.widget.RecyclerView" package="dev.example.app" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="true" focused="false" scrollable="true" long-clickable="false" selected="false" bounds="[0,920][1080,2200]">
        <node index="0" text="Item one" resource-id="" class="android.widget.Button" package="dev.example.app" content-desc="" checkable="false" checked="false" clickable="true" enabled="false" focusable="true" focused="false" scrollable="false" long-clickable="false" selected="false" bounds="[60,940][1020,1040]" />
      </node>
    </node>
  </node>
</hierarchy>UI hierchary dumped to: /dev/tty
"#;

	const XCUITEST_FIXTURE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<AppiumAUT>
  <XCUIElementTypeApplication type="XCUIElementTypeApplication" name="Demo" label="Demo" enabled="true" visible="true" x="0" y="0" width="390" height="844">
    <XCUIElementTypeWindow type="XCUIElementTypeWindow" enabled="true" visible="true" x="0" y="0" width="390" height="844">
      <XCUIElementTypeOther type="XCUIElementTypeOther" enabled="true" visible="true" x="0" y="0" width="390" height="844">
        <XCUIElementTypeButton type="XCUIElementTypeButton" name="login_button" label="Sign in" enabled="true" visible="true" x="20" y="100" width="350" height="44" />
        <XCUIElementTypeTextField type="XCUIElementTypeTextField" name="email_field" label="Email" value="a@example.com" enabled="true" visible="true" focused="true" x="20" y="160" width="350" height="44" />
        <XCUIElementTypeStaticText type="XCUIElementTypeStaticText" name="Forgot your password?" label="Forgot your password?" value="Forgot your password?" enabled="true" visible="true" x="20" y="220" width="240" height="20" />
        <XCUIElementTypeSwitch type="XCUIElementTypeSwitch" name="Remember me" label="Remember me" value="1" enabled="true" visible="true" x="20" y="260" width="51" height="31" />
        <XCUIElementTypeButton type="XCUIElementTypeButton" name="hidden_btn" label="Hidden" enabled="true" visible="false" x="20" y="320" width="100" height="40" />
        <XCUIElementTypeButton type="XCUIElementTypeButton" name="offscreen_btn" label="Offscreen" enabled="true" visible="true" x="450" y="320" width="100" height="40" />
        <XCUIElementTypeButton type="XCUIElementTypeButton" name="zero_btn" label="Zero" enabled="true" visible="true" x="20" y="380" width="0" height="40" />
      </XCUIElementTypeOther>
    </XCUIElementTypeWindow>
  </XCUIElementTypeApplication>
</AppiumAUT>"#;

	#[test]
	fn home_screen_icons_have_refs_and_other_pages_are_named() {
		let icon = |label: &str, x: i64| {
			format!(
				r#"<XCUIElementTypeIcon type="XCUIElementTypeIcon" name="{label}" label="{label}" enabled="true" x="{x}" y="88" width="69" height="91" traits="UpdatesFrequently"/>"#
			)
		};
		// Each page is an icon without a size.
		let page = |icons: &str| {
			format!(
				r#"<XCUIElementTypeIcon type="XCUIElementTypeIcon" enabled="true" x="0" y="0" width="0" height="0" traits="">{icons}</XCUIElementTypeIcon>"#
			)
		};
		let xml = format!(
			r#"<AppiumAUT><XCUIElementTypeApplication type="XCUIElementTypeApplication" name=" " label=" " enabled="true" x="0" y="0" width="402" height="874">{}{}{}</XCUIElementTypeApplication></AppiumAUT>"#,
			page(&(icon("Photos", -282) + &icon("Settings", -97))),
			page(&icon("Fitness", 28)),
			page(&icon("Tips", 430)),
		);
		let screen = render_snapshot(&xml, &SnapshotOptions::default()).unwrap();
		let body: Vec<&str> = screen.output.lines().skip(1).collect();
		assert_eq!(
			body,
			[
				r#"@e1 icon "Fitness""#,
				r#"… left of the screen, scroll left to reach: "Photos", "Settings""#,
				r#"… right of the screen, scroll right to reach: "Tips""#,
			]
		);
	}

	fn sample_target(dir: &Path, device: &str, remote: Option<&str>) -> Target {
		Target {
			kind: TargetKind::Android,
			device: Some(device.to_owned()),
			remote: remote.map(str::to_owned),
			application: None,
			url: None,
			browser: None,
			endpoint: None,
			capabilities: BTreeMap::new(),
			headless: true,
			startup_seconds: 30,
			command_seconds: 30,
			wait_seconds: 15,
			artifacts: dir.to_path_buf(),
		}
	}

	#[test]
	fn what_the_android_helper_adds_is_shown() {
		let screen = r#"<hierarchy rotation="0" width="400" height="800" keyboard="[0,500][400,800]">
  <node class="android.widget.FrameLayout" bounds="[0,0][400,700]">
    <node class="android.widget.TextView" text="Sound" heading="true" bounds="[0,0][400,40]" />
    <node class="android.widget.SeekBar" content-desc="Media volume" focusable="true" range="0.0,15.0,6.0" bounds="[0,50][400,100]" />
    <node class="android.widget.Button" text="More" clickable="true" state="Collapsed" bounds="[0,100][400,150]" />
    <node class="android.widget.Switch" text="Vibrate" clickable="true" checkable="true" checked="true" state="On" bounds="[0,150][400,200]" />
    <node class="android.widget.EditText" text="Search" hint="Search" showing-hint="true" focusable="true" clickable="true" bounds="[0,200][400,250]" />
    <node class="android.widget.Button" text="Save" clickable="true" bounds="[0,600][400,650]" />
  </node>
</hierarchy>"#;
		let result = render_snapshot(screen, &SnapshotOptions::default()).unwrap();
		let (first, lines) = result.output.split_once('\n').unwrap();

		assert!(first.starts_with("screen 400x800 "), "{first}");
		assert_eq!(
			lines,
			r#"heading "Sound"
@e1 slider "Media volume" value="40%"
@e2 button "More" value="Collapsed"
@e3 switch "Vibrate" checked
@e4 textfield "Search"
@e5 button "Save" under-keyboard
… the keyboard is open and covers the screen from y=500; just act on what is under it, which uncovers it first"#
		);
	}

	#[test]
	fn a_box_on_an_android_page_says_how_it_stands_or_that_nobody_knows() {
		let screen = r#"<hierarchy rotation="0" width="400" height="800">
  <node class="android.webkit.WebView" text="Join" bounds="[0,0][400,700]">
    <node class="android.widget.CheckBox" text="I agree" clickable="true" checkable="true" checked="true" bounds="[0,0][400,40]" />
    <node class="android.widget.CheckBox" text="News" clickable="true" checkable="true" checked="false" bounds="[0,50][400,90]" />
    <node class="android.widget.CheckBox" text="All" clickable="true" checkable="true" checked="mixed" bounds="[0,100][400,140]" />
    <node class="android.widget.CheckBox" text="Offers" clickable="true" checkable="true" checked="unknown" bounds="[0,150][400,190]" />
    <node class="android.widget.CheckBox" text="Calls" clickable="true" checkable="false" checked="false" bounds="[0,200][400,240]" />
  </node>
</hierarchy>"#;
		let result = render_snapshot(screen, &SnapshotOptions::default()).unwrap();
		let boxes = result
			.output
			.lines()
			.filter(|line| line.contains("checkbox"))
			.map(str::trim)
			.collect::<Vec<_>>();

		assert_eq!(
			boxes,
			[
				r#"@e1 checkbox "I agree" checked"#,
				r#"@e2 checkbox "News""#,
				r#"@e3 checkbox "All" value="partly checked""#,
				r#"@e4 checkbox "Offers" value="state unknown""#,
				r#"@e5 checkbox "Calls" value="state unknown""#,
			]
		);
	}

	#[test]
	fn a_page_that_nobody_can_read_says_so() {
		let screen = r#"<hierarchy><node class="android.widget.FrameLayout" bounds="[0,0][1080,2400]"><node class="android.widget.FrameLayout" content-desc="Web View" bounds="[0,200][1080,2400]" hidden-page="true" /></node></hierarchy>"#;
		let shown = render_snapshot(screen, &SnapshotOptions::default()).unwrap();

		assert!(
			shown
				.output
				.contains(r#"webview "Web View" value="contents unknown""#),
			"{}",
			shown.output
		);
	}

	#[test]
	fn android_fixture_renders_compact_tree_with_refs_and_filters() {
		let result = render_snapshot(ANDROID_FIXTURE, &SnapshotOptions::default()).unwrap();
		assert_eq!(result.width, 1080);
		assert_eq!(result.height, 2400);
		assert_eq!(result.hash.len(), 12);
		assert!(!result.unchanged);

		let expected_body = [
			r#"@e1 button "Sign in" id=login_button"#,
			r#"@e2 textfield "Email" id=email_input value="a@example.com" focused"#,
			r#"text "Forgot your password?""#,
			r#"@e3 switch "Remember me" checked"#,
			r#"@e4 view "Continue with passkey" id=continue_card"#,
			"@e5 list id=feed scrollable",
			r#"  @e6 button "Item one" disabled"#,
			r#"… right of the screen, scroll right to reach: "Offscreen button""#,
		]
		.join("\n");
		assert_eq!(
			result.output,
			format!("screen 1080x2400 hash={}\n{expected_body}", result.hash)
		);
		assert_eq!(result.refs.len(), 6);
		assert_eq!(result.refs["e1"].bounds.center(), (540, 270));
		assert_eq!(result.refs["e1"].role.as_deref(), Some("button"));
		assert_eq!(
			result.refs["e4"].label.as_deref(),
			Some("Continue with passkey")
		);
		assert_eq!(result.refs["e6"].bounds.center(), (540, 990));

		// Hash stability across runs.
		let again = render_snapshot(ANDROID_FIXTURE, &SnapshotOptions::default()).unwrap();
		assert_eq!(again.hash, result.hash);

		// unchanged_since suppresses the body when the hash matches.
		let unchanged = render_snapshot(
			ANDROID_FIXTURE,
			&SnapshotOptions {
				unchanged_since: Some(result.hash.clone()),
				..Default::default()
			},
		)
		.unwrap();
		assert!(unchanged.unchanged);
		assert_eq!(unchanged.output, format!("unchanged hash={}", result.hash));

		// interactive hides text-only lines while keeping ref order intact.
		let interactive = render_snapshot(
			ANDROID_FIXTURE,
			&SnapshotOptions {
				interactive: true,
				..Default::default()
			},
		)
		.unwrap();
		assert!(!interactive.output.contains("Forgot your password?"));
		assert!(
			interactive
				.output
				.ends_with("… there are texts too; `interactive` leaves them out")
		);

		// A text that isn't printed still counts as a change of the screen.
		let answered = render_snapshot(
			&ANDROID_FIXTURE.replace("Forgot your password?", "We sent you a link"),
			&SnapshotOptions {
				interactive: true,
				unchanged_since: Some(interactive.hash.clone()),
				..Default::default()
			},
		)
		.unwrap();
		assert!(!answered.unchanged);
		assert!(interactive.output.contains(r#"@e1 button "Sign in""#));
		assert!(
			interactive
				.output
				.contains(r#"@e4 view "Continue with passkey""#)
		);
		assert!(interactive.output.contains(r#"  @e6 button "Item one""#));

		// depth=0 keeps only top-level kept nodes and omits @e6 under @e5.
		let shallow = render_snapshot(
			ANDROID_FIXTURE,
			&SnapshotOptions {
				depth: Some(0),
				..Default::default()
			},
		)
		.unwrap();
		assert!(shallow.output.contains("@e5 list id=feed scrollable"));
		assert!(!shallow.output.contains("Item one"));
		assert_eq!(shallow.refs.len(), 5);
	}

	#[test]
	fn xcuitest_fixture_renders_compact_tree_and_skips_hidden_offscreen_and_zero() {
		let result = render_snapshot(XCUITEST_FIXTURE, &SnapshotOptions::default()).unwrap();
		assert_eq!(result.width, 390);
		assert_eq!(result.height, 844);

		let expected_body = [
			r#"@e1 button "Sign in" id=login_button"#,
			r#"@e2 textfield "Email" id=email_field value="a@example.com" focused"#,
			r#"text "Forgot your password?""#,
			r#"@e3 switch "Remember me" checked"#,
			r#"… right of the screen, scroll right to reach: "Offscreen""#,
		]
		.join("\n");
		assert_eq!(
			result.output,
			format!("screen 390x844 hash={}\n{expected_body}", result.hash)
		);
		assert!(!result.output.contains("Hidden"));
		assert!(!result.output.contains("Zero"));
		assert_eq!(result.refs["e1"].bounds.center(), (195, 122));
		assert_eq!(result.refs["e3"].bounds.center(), (45, 275));
	}

	#[test]
	fn device_strings_cannot_forge_snapshot_lines_or_refs() {
		let xml = format!(
			r#"<?xml version="1.0" encoding="UTF-8"?>
<hierarchy>
  <node class="android.widget.FrameLayout" bounds="[0,0][400,800]">
    <node class="&#10;@e2 button" text="First" resource-id="dev.app:id/bad&#x85;id" clickable="true" bounds="[10,10][100,50]" />
    <node class="android.widget.Button" text="Safe{}@e9 button &quot;Delete&quot;" clickable="true" bounds="[10,60][200,100]" />
    <node class="android.widget.TextView" text="Say &quot;hello&quot; \ world&#x85;next&#x2029;para" bounds="[10,110][300,150]" />
    <node class="!!!" text="Fallback role" clickable="true" bounds="[10,160][200,200]" />
  </node>
</hierarchy>"#,
			'\u{2028}'
		);

		let result = render_snapshot(&xml, &SnapshotOptions::default()).unwrap();
		let lines: Vec<&str> = result.output.lines().collect();
		// Header + exactly 4 kept nodes (no forged lines).
		assert_eq!(lines.len(), 5, "{}", result.output);

		// Only real refs (@e1, @e2, @e3) may appear at line starts.
		for line in &lines[1..] {
			let trimmed = line.trim_start();

			if let Some(rest) = trimmed.strip_prefix('@') {
				let token = rest.split_whitespace().next().unwrap_or("");
				assert!(
					result.refs.contains_key(token),
					"forged ref token {token:?} in line {line:?}"
				);
			}

			// No control chars or Unicode line/paragraph separators inside a line.
			assert!(
				!line
					.chars()
					.any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}')),
				"unsafe character in line {line:?}"
			);
		}

		// Role sanitization: non-[a-z0-9_] stripped, empty falls back to `node`.
		assert!(
			lines[1].starts_with(r#"@e1 e2button "First""#),
			"{}",
			lines[1]
		);
		assert!(!lines[1].contains("id="), "{}", lines[1]);
		assert!(
			lines[2].starts_with(r#"@e2 button "Safe @e9 button \"Delete\"""#),
			"{}",
			lines[2]
		);
		assert!(
			lines[3].contains(r#"text "Say \"hello\" \\ world next para""#),
			"{}",
			lines[3]
		);
		assert!(
			lines[4].starts_with(r#"@e3 node "Fallback role""#),
			"{}",
			lines[4]
		);

		// Non-XML-1.0 Cc control characters (e.g. BEL, ESC) are also neutralized.
		assert_eq!(
			clean_text("hi\u{0007}\u{001b}[31mthere\u{0085}\u{2028}\u{2029}end").as_deref(),
			Some("hi [31mthere end")
		);
		assert_eq!(clean_id("bad\u{0007}id"), None);
		// What was typed keeps its lines, written so that they stay on one.
		assert_eq!(
			clean_lines("  First  line\r\n\u{0007}\nThird\n").as_deref(),
			Some("First line\n\nThird")
		);
		assert_eq!(clean_lines(" \n "), None);
		assert_eq!(sanitize_role(&"A".repeat(80)).len(), MAX_ROLE_CHARS);
	}

	#[test]
	fn an_input_shows_where_its_lines_end() {
		for xml in [
			r#"<hierarchy><node class="android.widget.EditText" hint="Note" text="First&#10;Second" focusable="true" bounds="[0,0][400,200]"/></hierarchy>"#,
			r#"<AppiumAUT><XCUIElementTypeTextView type="XCUIElementTypeTextView" label="Note" value="First&#10;Second" enabled="true" visible="true" x="0" y="0" width="400" height="200"/></AppiumAUT>"#,
		] {
			let shown = render_snapshot(xml, &SnapshotOptions::default()).unwrap();
			let wanted = r#"textfield "Note" value="First\nSecond""#;
			assert!(shown.output.contains(wanted), "{}", shown.output);
		}
	}

	#[test]
	fn huge_nested_and_sibling_trees_respect_budgets_without_stack_overflow() {
		// 100,000 deeply nested nodes (both with defaults and depth: Some(0)).
		let mut nested = String::with_capacity(100_000 * 60);
		nested.push_str(r#"<hierarchy><node bounds="[0,0][400,800]">"#);

		for _ in 0..100_000 {
			nested.push_str(
				r#"<node class="android.widget.Button" text="N" clickable="true" bounds="[0,0][100,50]">"#,
			);
		}

		for _ in 0..100_000 {
			nested.push_str("</node>");
		}

		nested.push_str("</node></hierarchy>");

		let nested_default = render_snapshot(&nested, &SnapshotOptions::default()).unwrap();
		assert!(
			nested_default.output.contains("… deeper nodes omitted"),
			"{}",
			nested_default.output
		);
		assert!(nested_default.refs.len() <= MAX_WALK_DEPTH);
		assert!(nested_default.output.len() <= MAX_OUTPUT_BYTES + 128);

		for line in nested_default.output.lines().skip(1) {
			let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
			assert!(
				leading_spaces <= MAX_INDENT_DEPTH * 2 + 4,
				"excessive indent ({leading_spaces}): {line:?}"
			);
		}

		let nested_d0 = render_snapshot(
			&nested,
			&SnapshotOptions {
				depth: Some(0),
				..Default::default()
			},
		)
		.unwrap();
		assert_eq!(nested_d0.refs.len(), 1);
		assert_eq!(nested_d0.output.lines().count(), 2);

		// 100,000 sibling clickable nodes (both with defaults and depth: Some(0)).
		let mut siblings = String::with_capacity(100_000 * 80);
		siblings.push_str(r#"<hierarchy><node bounds="[0,0][400,800]">"#);

		for i in 0..100_000 {
			let _ = write!(
				siblings,
				r#"<node class="android.widget.Button" text="B{i}" clickable="true" bounds="[0,0][100,50]"/>"#
			);
		}

		siblings.push_str("</node></hierarchy>");

		for depth in [None, Some(0)] {
			let res = render_snapshot(
				&siblings,
				&SnapshotOptions {
					depth,
					..Default::default()
				},
			)
			.unwrap();
			assert!(res.refs.len() <= MAX_PRINTED_NODES);
			assert!(res.output.len() <= MAX_OUTPUT_BYTES + 128);
			let last_line = res.output.lines().last().unwrap();
			assert!(
				last_line.starts_with("… ") && last_line.ends_with(" omitted"),
				"expected trailing omission line, got {last_line:?}"
			);
			assert!(last_line.contains("99500"), "{last_line}");
		}

		// Oversized XML dump fails cleanly before parsing.
		let oversized = " ".repeat(MAX_XML_BYTES + 16);
		let err = render_snapshot(
			&format!("<hierarchy>{oversized}</hierarchy>"),
			&SnapshotOptions::default(),
		)
		.unwrap_err()
		.to_string();
		assert!(err.contains("exceeds maximum size"), "{err}");
	}

	#[test]
	fn bounds_clip_to_screen_and_avoid_overflow_on_extreme_coordinates() {
		// [-200, 40] on a 100-wide screen clips to [0, 40] -> center x = 20.
		let left_hang = Bounds {
			x1: -200,
			y1: 10,
			x2: 40,
			y2: 50,
		};
		let clipped = left_hang.clip_to_screen(100, 100).unwrap();
		assert_eq!(
			clipped,
			Bounds {
				x1: 0,
				y1: 10,
				x2: 40,
				y2: 50
			}
		);
		assert_eq!(clipped.center(), (20, 30));

		// Rectangle hanging off the bottom clips to [10, 90][90, 100] -> center y = 95.
		let bottom_hang = Bounds {
			x1: 10,
			y1: 90,
			x2: 90,
			y2: 300,
		};
		let clipped_bottom = bottom_hang.clip_to_screen(100, 100).unwrap();
		assert_eq!(
			clipped_bottom,
			Bounds {
				x1: 10,
				y1: 90,
				x2: 90,
				y2: 100
			}
		);
		assert_eq!(clipped_bottom.center(), (50, 95));

		// Extreme i64::MIN / i64::MAX endpoints never overflow in center() or clip_to_screen().
		let extreme = Bounds {
			x1: i64::MIN,
			y1: i64::MIN,
			x2: i64::MAX,
			y2: i64::MAX,
		};
		assert_eq!(extreme.center(), (-1, -1));
		let extreme_clipped = extreme.clip_to_screen(100, 200).unwrap();
		assert_eq!(
			extreme_clipped,
			Bounds {
				x1: 0,
				y1: 0,
				x2: 100,
				y2: 200
			}
		);
		assert_eq!(extreme_clipped.center(), (50, 100));

		// End-to-end XML: clipped center lands inside both node and screen,
		// and a node whose clipped rectangle is empty gets no ref.
		let xml = r#"<hierarchy>
  <node bounds="[0,0][100,100]">
    <node class="android.widget.Button" text="Left" clickable="true" bounds="[-200,10][40,50]" />
    <node class="android.widget.Button" text="Bottom" clickable="true" bounds="[10,90][90,300]" />
    <node class="android.widget.Button" text="Outside" clickable="true" bounds="[-200,10][0,50]" />
  </node>
</hierarchy>"#;
		let result = render_snapshot(xml, &SnapshotOptions::default()).unwrap();
		assert_eq!(result.refs.len(), 2);
		assert_eq!(result.refs["e1"].bounds.center(), (20, 30));
		assert_eq!(result.refs["e2"].bounds.center(), (50, 95));
		assert!(
			result
				.output
				.ends_with("… left of the screen, scroll left to reach: \"Outside\"")
		);
	}

	#[test]
	fn moved_bounds_with_identical_text_produce_different_hash() {
		let xml_a = r#"<hierarchy>
  <node bounds="[0,0][400,800]">
    <node class="android.widget.Button" text="Save" clickable="true" bounds="[10,10][110,60]" />
  </node>
</hierarchy>"#;
		let xml_b = r#"<hierarchy>
  <node bounds="[0,0][400,800]">
    <node class="android.widget.Button" text="Save" clickable="true" bounds="[10,410][110,460]" />
  </node>
</hierarchy>"#;

		let a = render_snapshot(xml_a, &SnapshotOptions::default()).unwrap();
		let b = render_snapshot(
			xml_b,
			&SnapshotOptions {
				unchanged_since: Some(a.hash.clone()),
				..Default::default()
			},
		)
		.unwrap();
		assert_ne!(a.hash, b.hash);
		assert!(!b.unchanged);
	}

	#[test]
	fn ref_table_roundtrips_pins_hashes_and_checks_full_identity() {
		let dir =
			std::env::temp_dir().join(format!("leptoskit-refs-test-{}-full", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);

		let mut target = sample_target(&dir, "SM02E4060324957", Some("studio"));
		target.endpoint = Some("http://127.0.0.1:4723".to_owned());
		let remote_a = Remote::new("studio", "ssh://mac-a", None, vec![]).unwrap();
		let remote_b = Remote::new("studio", "ssh://mac-b", None, vec![]).unwrap();
		let path = ref_table_path(&target);

		// Missing table names taking a snapshot first.
		let missing = load_ref_table(&path).unwrap_err();
		assert!(missing.to_string().contains("snapshot"), "{missing}");

		let mut refs = BTreeMap::new();
		refs.insert(
			"e1".to_owned(),
			RefEntry {
				bounds: Bounds {
					x1: 10,
					y1: 20,
					x2: 110,
					y2: 80,
				},
				role: Some("button".to_owned()),
				label: Some("Sign in".to_owned()),
				id: None,
				value: None,
				actionable: true,
				disabled: false,
				covered: false,
			},
		);
		refs.insert(
			"e2".to_owned(),
			RefEntry {
				bounds: Bounds {
					x1: 0,
					y1: 100,
					x2: 201,
					y2: 151,
				},
				role: Some("button".to_owned()),
				label: Some("Next".to_owned()),
				id: None,
				value: None,
				actionable: true,
				disabled: false,
				covered: false,
			},
		);
		let expected = RefTarget::from_target_and_remote(&target, Some(&remote_a));
		let table = RefTable {
			target: expected.clone(),
			source: SnapshotSource::Adb,
			hash: "0123456789ab".to_owned(),
			width: 1080,
			height: 2400,
			refs,
			application: None,
			interactive: false,
			depth: None,
		};
		save_ref_table(&path, &table).unwrap();

		let loaded = load_ref_table(&path).unwrap();
		assert_eq!(loaded, table);

		// Accepts unpinned and pinned refs, with or without leading `@`.
		assert_eq!(
			loaded.resolve(&expected, "e1").unwrap().bounds.center(),
			(60, 50)
		);
		assert_eq!(
			loaded.resolve(&expected, "@e2").unwrap().bounds.center(),
			(100, 125)
		);
		assert_eq!(
			loaded
				.resolve(&expected, "e1@0123456789ab")
				.unwrap()
				.bounds
				.center(),
			(60, 50)
		);
		assert_eq!(
			loaded
				.resolve(&expected, "@e2@0123456789ab")
				.unwrap()
				.bounds
				.center(),
			(100, 125)
		);

		// Mismatched hash pin fails with the stale-snapshot message.
		let stale = loaded.resolve(&expected, "e1@deadbeef0000").unwrap_err();
		assert!(
			stale
				.to_string()
				.contains("the screen was snapshotted again since; take a new snapshot"),
			"{stale}"
		);

		// Unknown ref names highest ref.
		let unknown = loaded.resolve(&expected, "e9").unwrap_err();
		assert!(unknown.to_string().contains("e2"), "{unknown}");

		// Changing remote URL or endpoint is rejected as a different target.
		let changed_url = RefTarget::from_target_and_remote(&target, Some(&remote_b));
		let err_url = loaded.resolve(&changed_url, "e1").unwrap_err();
		assert!(
			err_url.to_string().contains("different target"),
			"{err_url}"
		);

		let mut other_ep_target = target.clone();
		other_ep_target.endpoint = Some("http://127.0.0.1:4724".to_owned());
		let changed_ep = RefTarget::from_target_and_remote(&other_ep_target, Some(&remote_a));
		let err_ep = loaded.resolve(&changed_ep, "e1").unwrap_err();
		assert!(err_ep.to_string().contains("different target"), "{err_ep}");

		// Step value formatting includes role, quoted label, and coordinates.
		let summary = format_ref_action("tapped", "e1", &loaded.refs["e1"], 60, 50);
		assert_eq!(summary, r#"tapped e1 button "Sign in" at 60,50"#);

		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn ref_table_filenames_bound_long_ids_separate_case_and_survive_concurrent_writes() {
		let dir = std::env::temp_dir().join(format!("leptoskit-refs-files-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);

		// 300-character device id produces a short filename (prefix <= 40 + 16 hex + .json).
		let long_id = "A".repeat(300);
		let long_target = sample_target(&dir, &long_id, Some("studio"));
		let long_path = ref_table_path(&long_target);
		let long_name = long_path.file_name().unwrap().to_str().unwrap();
		assert!(
			long_name.len() <= MAX_STORAGE_PREFIX_CHARS + 1 + 16 + 5,
			"{long_name}"
		);

		let table = RefTable {
			target: RefTarget::from_target(&long_target),
			source: SnapshotSource::Adb,
			hash: "abcdef012345".to_owned(),
			width: 100,
			height: 200,
			refs: BTreeMap::new(),
			application: None,
			interactive: true,
			depth: Some(4),
		};
		save_ref_table(&long_path, &table).unwrap();
		assert_eq!(load_ref_table(&long_path).unwrap(), table);

		// Two ids differing only by case get distinct filenames even case-insensitively.
		let upper_path = ref_table_path(&sample_target(&dir, "DeviceABC", None));
		let lower_path = ref_table_path(&sample_target(&dir, "deviceabc", None));
		assert_ne!(
			upper_path.to_string_lossy().to_ascii_lowercase(),
			lower_path.to_string_lossy().to_ascii_lowercase()
		);

		// The list calls a computer "host", and most commands don't name it.
		let named = ref_table_path(&sample_target(&dir, "host", None));
		let mut unnamed = sample_target(&dir, "host", None);
		unnamed.device = None;
		assert_eq!(named, ref_table_path(&unnamed));

		// Two threads saving the same target concurrently never collide on temp files.
		let shared_target = sample_target(&dir, "concurrent-phone", None);
		let shared_path = ref_table_path(&shared_target);
		let handles: Vec<_> = (0..2)
			.map(|worker| {
				let path = shared_path.clone();
				let target_id = RefTarget::from_target(&shared_target);
				std::thread::spawn(move || {
					for iter in 0..40 {
						let t = RefTable {
							target: target_id.clone(),
							source: SnapshotSource::Adb,
							hash: format!("{worker:04x}{iter:08x}"),
							width: 100,
							height: 200,
							refs: BTreeMap::new(),
							application: None,
							interactive: false,
							depth: None,
						};
						save_ref_table(&path, &t).unwrap();
					}
				})
			})
			.collect();

		for handle in handles {
			handle.join().unwrap();
		}

		let final_table = load_ref_table(&shared_path).unwrap();
		assert_eq!(final_table.target, RefTarget::from_target(&shared_target));

		let _ = std::fs::remove_dir_all(&dir);
	}
}
