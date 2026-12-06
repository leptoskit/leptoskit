//! Compact screen snapshots with stable refs for acting on elements.
//!
//! Parses Android (`uiautomator dump` / `UiAutomator2`) and Apple (`XCUITest` /
//! Mac2) XML accessibility trees into an indented text summary where every
//! actionable node gets a short ref (`@e1`, `@e2`, …). A ref table is saved
//! alongside the run's artifacts so a later command can `tap` or `enter_text`
//! by ref without holding a daemon open.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;

use super::Error;
use super::Target;
use super::TargetKind;

/// Maximum visible characters kept for a node's quoted label.
const MAX_LABEL_CHARS: usize = 120;

/// Maximum visible characters kept for a node's quoted value.
const MAX_VALUE_CHARS: usize = 120;

/// Options controlling how a snapshot is rendered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotOptions {
	/// Print only actionable nodes when true.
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
	/// Captured directly via `adb exec-out uiautomator dump /dev/tty`.
	Adb,
	/// Captured via an Appium / W3C driver `source()` call.
	Driver,
}

/// Axis-aligned rectangle in the snapshot's coordinate space (device pixels for
/// Android, logical points for `XCUITest` / Mac2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
	/// Center point of the rectangle.
	#[must_use]
	pub fn center(self) -> (i64, i64) {
		(
			self.x1 + (self.x2 - self.x1) / 2,
			self.y1 + (self.y2 - self.y1) / 2,
		)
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
	/// Element bounds in snapshot coordinates.
	pub bounds: Bounds,
	/// Visible label at snapshot time, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub label: Option<String>,
}

/// Target identity persisted inside a ref table so mismatched targets fail
/// loudly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefTarget {
	/// Target kind.
	pub kind: TargetKind,
	/// Device UDID or adb serial.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device: Option<String>,
	/// Configured remote name, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub remote: Option<String>,
}

impl RefTarget {
	/// Extracts the identifying fields from a control [`Target`].
	#[must_use]
	pub fn from_target(target: &Target) -> Self {
		Self {
			kind: target.kind,
			device: target.device.clone(),
			remote: target.remote.clone(),
		}
	}

	/// Human-readable description for error messages.
	#[must_use]
	pub fn describe(&self) -> String {
		let mut out = self.kind.as_str().to_owned();
		if let Some(remote) = &self.remote {
			let _ = write!(out, " remote={remote}");
		}
		if let Some(device) = &self.device {
			let _ = write!(out, " device={device}");
		}
		out
	}
}

/// Persisted mapping from snapshot refs (`e1`, `e2`, …) to element bounds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefTable {
	/// Target this snapshot came from.
	pub target: RefTarget,
	/// Mechanism that captured the snapshot.
	pub source: SnapshotSource,
	/// Stable 12-hex-char hash of the rendered snapshot body.
	pub hash: String,
	/// Screen width in snapshot units.
	pub width: i64,
	/// Screen height in snapshot units.
	pub height: i64,
	/// Actionable elements keyed by normalized ref (`"e1"`, `"e2"`, …).
	pub refs: BTreeMap<String, RefEntry>,
}

impl RefTable {
	/// Looks up a ref (accepting `"e3"` or `"@e3"`), validating that the table
	/// belongs to `expected_target`.
	pub fn resolve(&self, expected_target: &RefTarget, raw_ref: &str) -> Result<&RefEntry, Error> {
		if &self.target != expected_target {
			return Err(Error::Configuration(format!(
				"snapshot ref table belongs to a different target (expected {}, found {}); take a \
				 `snapshot` first",
				expected_target.describe(),
				self.target.describe()
			)));
		}

		let normalized = normalize_ref(raw_ref)?;
		if let Some(entry) = self.refs.get(normalized) {
			return Ok(entry);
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

/// Parsed and formatted snapshot result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotResult {
	/// Full output text: either `screen WxH hash=<hex>\n<body>` or
	/// `unchanged hash=<hex>`.
	pub output: String,
	/// Stable 12-hex-char hash of the rendered body.
	pub hash: String,
	/// Screen width in snapshot units.
	pub width: i64,
	/// Screen height in snapshot units.
	pub height: i64,
	/// Actionable refs extracted in document order.
	pub refs: BTreeMap<String, RefEntry>,
	/// Whether `unchanged_since` matched `hash`.
	pub unchanged: bool,
}

/// Normalizes a ref string (`"@e3"` or `"e3"` -> `"e3"`).
pub fn normalize_ref(raw: &str) -> Result<&str, Error> {
	super::remote::validate_no_nul(raw, "snapshot ref")?;
	let trimmed = raw.trim();
	let stripped = trimmed.strip_prefix('@').unwrap_or(trimmed);
	if stripped.is_empty() {
		return Err(Error::Configuration(
			"snapshot ref must not be empty (expected e.g. `e1` or `@e1`)".to_owned(),
		));
	}
	Ok(stripped)
}

/// Computes the stable on-disk path for a target's ref table:
/// `<target.artifacts>/refs/<key>.json`.
#[must_use]
pub fn ref_table_path(target: &Target) -> PathBuf {
	let key = target_storage_key(&RefTarget::from_target(target));
	target.artifacts.join("refs").join(format!("{key}.json"))
}

/// Filename-safe, collision-free encoding of `(kind, remote, device)`.
#[must_use]
pub fn target_storage_key(target: &RefTarget) -> String {
	let kind = target.kind.as_str();
	let remote = match target.remote.as_deref() {
		Some(name) => format!("remote-{}", encode_segment(name)),
		None => "local".to_owned(),
	};
	let device = match target.device.as_deref() {
		Some(id) => format!("dev-{}", encode_segment(id)),
		None => "none".to_owned(),
	};
	format!("{kind}__{remote}__{device}")
}

fn encode_segment(value: &str) -> String {
	let mut out = String::with_capacity(value.len());
	for byte in value.bytes() {
		if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.') {
			out.push(byte as char);
		} else {
			let _ = write!(out, "~{byte:02x}");
		}
	}
	out
}

/// Saves `table` atomically to `path`, creating parent directories as needed.
pub fn save_ref_table(path: &Path, table: &RefTable) -> Result<(), Error> {
	if let Some(parent) = path.parent() {
		std::fs::create_dir_all(parent)?;
	}
	let json = serde_json::to_vec_pretty(table)?;
	let tmp_name = format!(
		".{}.{}.tmp",
		path.file_name()
			.and_then(|name| name.to_str())
			.unwrap_or("refs"),
		std::process::id()
	);
	let tmp_path = path.with_file_name(tmp_name);
	std::fs::write(&tmp_path, json)?;
	std::fs::rename(&tmp_path, path)?;
	Ok(())
}

/// Loads a [`RefTable`] from `path`, returning a clear error when missing.
pub fn load_ref_table(path: &Path) -> Result<RefTable, Error> {
	let bytes = match std::fs::read(path) {
		Ok(bytes) => bytes,
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
			return Err(Error::Configuration(
				"no snapshot ref table for this target; take a `snapshot` first".to_owned(),
			));
		}
		Err(error) => return Err(Error::Io(error)),
	};
	let table: RefTable = serde_json::from_slice(&bytes)?;
	Ok(table)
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

/// Parses an Android or Apple accessibility XML dump and renders the compact
/// snapshot text, hash, screen size, and ref map.
pub fn render_snapshot(raw_xml: &str, options: &SnapshotOptions) -> Result<SnapshotResult, Error> {
	let cleaned = clean_xml(raw_xml);
	if cleaned.is_empty() {
		return Err(Error::Response(
			"accessibility tree XML was empty".to_owned(),
		));
	}

	let doc = roxmltree::Document::parse(cleaned)
		.map_err(|error| Error::Response(format!("parsing accessibility tree XML: {error}")))?;
	let root = doc.root_element();
	let flavor = detect_flavor(root);
	let (width, height) = detect_screen_size(root, flavor);

	let mut roots = Vec::new();
	collect_nodes(root, flavor, width, height, &mut roots);
	for node in &mut roots {
		fold_clickable_labels(node);
	}

	let mut lines = Vec::new();
	let mut refs = BTreeMap::new();
	let mut next_ref = 1usize;

	for node in &roots {
		format_node(node, 0, options, &mut next_ref, &mut refs, &mut lines);
	}

	let body = lines.join("\n");
	let hash = stable_hash_hex(&body);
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

	Ok(SnapshotResult {
		output,
		hash,
		width,
		height,
		refs,
		unchanged,
	})
}

/// Stable 48-bit FNV-1a hash formatted as 12 lowercase hex characters.
#[must_use]
pub fn stable_hash_hex(text: &str) -> String {
	const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
	const PRIME: u64 = 0x0000_0100_0000_01b3;

	let mut hash = OFFSET_BASIS;
	for byte in text.as_bytes() {
		hash ^= u64::from(*byte);
		hash = hash.wrapping_mul(PRIME);
	}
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

fn detect_screen_size(root: roxmltree::Node<'_, '_>, flavor: XmlFlavor) -> (i64, i64) {
	match flavor {
		XmlFlavor::Android => {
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
struct ParsedNode {
	role: String,
	label: Option<String>,
	id: Option<String>,
	value: Option<String>,
	flags: NodeFlags,
	bounds: Option<Bounds>,
	children: Vec<ParsedNode>,
}

fn is_structural_root(tag: &str) -> bool {
	matches!(
		tag,
		"hierarchy" | "AppiumAUT" | "XCUIElementTypeApplication" | "XCUIElementTypeWindow"
	)
}

fn collect_nodes(
	xml: roxmltree::Node<'_, '_>,
	flavor: XmlFlavor,
	screen_w: i64,
	screen_h: i64,
	out: &mut Vec<ParsedNode>,
) {
	if !xml.is_element() {
		return;
	}

	if xml.attribute("visible") == Some("false") {
		return;
	}

	let tag = xml.tag_name().name();
	if is_structural_root(tag) {
		for child in xml.children().filter(roxmltree::Node::is_element) {
			collect_nodes(child, flavor, screen_w, screen_h, out);
		}
		return;
	}

	let bounds = parse_node_bounds(xml, flavor);
	if let Some(rect) = bounds
		&& (rect.is_empty() || rect.is_offscreen(screen_w, screen_h))
	{
		return;
	}

	let mut children = Vec::new();
	for child in xml.children().filter(roxmltree::Node::is_element) {
		collect_nodes(child, flavor, screen_w, screen_h, &mut children);
	}

	let parsed = parse_element(xml, flavor, bounds, children);
	out.push(parsed);
}

fn parse_element(
	xml: roxmltree::Node<'_, '_>,
	flavor: XmlFlavor,
	bounds: Option<Bounds>,
	children: Vec<ParsedNode>,
) -> ParsedNode {
	match flavor {
		XmlFlavor::Android => parse_android_element(xml, bounds, children),
		XmlFlavor::Apple => parse_apple_element(xml, bounds, children),
	}
}

fn parse_android_element(
	xml: roxmltree::Node<'_, '_>,
	bounds: Option<Bounds>,
	children: Vec<ParsedNode>,
) -> ParsedNode {
	let raw_class = xml
		.attribute("class")
		.filter(|value| !value.is_empty())
		.unwrap_or_else(|| xml.tag_name().name());
	let role = normalize_android_role(raw_class);

	let text = xml.attribute("text").and_then(clean_text);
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
		(text.or(desc), None)
	};

	let id = xml
		.attribute("resource-id")
		.and_then(strip_android_resource_prefix);

	let mut flags = NodeFlags::default();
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
				|| (role == "textfield" && focusable)),
	);

	ParsedNode {
		role,
		label,
		id,
		value,
		flags,
		bounds,
		children,
	}
}

fn parse_apple_element(
	xml: roxmltree::Node<'_, '_>,
	bounds: Option<Bounds>,
	children: Vec<ParsedNode>,
) -> ParsedNode {
	let raw_type = xml
		.attribute("type")
		.filter(|value| !value.is_empty())
		.unwrap_or_else(|| xml.tag_name().name());
	let role = normalize_apple_role(raw_type);

	let raw_label = xml
		.attribute("label")
		.and_then(clean_text)
		.or_else(|| xml.attribute("title").and_then(clean_text));
	let raw_name = xml.attribute("name").and_then(clean_text);
	let raw_identifier = xml.attribute("identifier").and_then(clean_text);

	let label = raw_label.clone().or_else(|| raw_name.clone());
	let id = raw_identifier
		.or_else(|| {
			raw_name.filter(|name| {
				raw_label.is_some()
					&& Some(name.as_str()) != label.as_deref()
					&& !name.chars().any(char::is_whitespace)
			})
		})
		.filter(|ident| !ident.chars().any(char::is_whitespace));

	let raw_value = xml.attribute("value").and_then(clean_text);
	let is_toggle = matches!(role.as_str(), "switch" | "checkbox" | "radio");
	let checked = xml.attribute("checked") == Some("true")
		|| (is_toggle && matches!(raw_value.as_deref(), Some("1" | "true")));
	let value = if is_toggle && matches!(raw_value.as_deref(), Some("0" | "1" | "true" | "false")) {
		None
	} else if raw_value.is_some() && raw_value != label {
		raw_value
	} else {
		None
	};

	let mut flags = NodeFlags::default();
	flags.set(NodeFlags::CHECKED, checked);
	flags.set(
		NodeFlags::SELECTED,
		xml.attribute("selected") == Some("true"),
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
				|| matches!(
					role.as_str(),
					"button"
						| "textfield" | "switch"
						| "checkbox" | "radio"
						| "slider" | "link"
						| "tab" | "menuitem"
						| "picker" | "stepper"
						| "segmented" | "scroll"
						| "list" | "cell"
				)),
	);

	ParsedNode {
		role,
		label,
		id,
		value,
		flags,
		bounds,
		children,
	}
}

/// Folds labels from non-actionable descendants onto a clickable/actionable
/// container that has no label of its own (e.g., an Android `LinearLayout`
/// wrapping a `TextView`), and suppresses purely duplicate text children.
fn fold_clickable_labels(node: &mut ParsedNode) {
	for child in &mut node.children {
		fold_clickable_labels(child);
	}

	if !node.flags.has(NodeFlags::ACTIONABLE) || node.flags.has(NodeFlags::SCROLLABLE) {
		return;
	}

	if node.label.is_none() {
		let mut collected = Vec::new();
		collect_non_actionable_labels(&node.children, &mut collected);
		if !collected.is_empty() {
			node.label = Some(collected.join(", "));
			// Drop non-actionable children whose labels were absorbed while
			// keeping any actionable descendants hoisted directly under `node`.
			let old_children = std::mem::take(&mut node.children);
			for child in old_children {
				retain_actionable_descendants(child, &mut node.children);
			}
			return;
		}
	}

	// Suppress a redundant non-actionable child whose entire contribution is
	// repeating its actionable parent's own label.
	if let Some(parent_label) = node.label.as_deref() {
		let parent_label = parent_label.to_owned();
		let old_children = std::mem::take(&mut node.children);
		for child in old_children {
			if !child.flags.has(NodeFlags::ACTIONABLE)
				&& !has_actionable_descendant(&child)
				&& child.label.as_deref() == Some(parent_label.as_str())
				&& child.value.is_none()
				&& !child.flags.has(NodeFlags::CHECKED)
				&& !child.flags.has(NodeFlags::SELECTED)
				&& !child.flags.has(NodeFlags::FOCUSED)
			{
				continue;
			}
			node.children.push(child);
		}
	}
}

fn collect_non_actionable_labels(nodes: &[ParsedNode], out: &mut Vec<String>) {
	for child in nodes {
		if child.flags.has(NodeFlags::ACTIONABLE) {
			continue;
		}
		if let Some(label) = &child.label
			&& out.last() != Some(label)
		{
			out.push(label.clone());
		}
		collect_non_actionable_labels(&child.children, out);
	}
}

fn retain_actionable_descendants(node: ParsedNode, out: &mut Vec<ParsedNode>) {
	if node.flags.has(NodeFlags::ACTIONABLE) {
		out.push(node);
		return;
	}
	for child in node.children {
		retain_actionable_descendants(child, out);
	}
}

fn has_actionable_descendant(node: &ParsedNode) -> bool {
	node.children
		.iter()
		.any(|child| child.flags.has(NodeFlags::ACTIONABLE) || has_actionable_descendant(child))
}

fn format_node(
	node: &ParsedNode,
	depth: usize,
	options: &SnapshotOptions,
	next_ref: &mut usize,
	refs: &mut BTreeMap<String, RefEntry>,
	lines: &mut Vec<String>,
) {
	let actionable = node.flags.has(NodeFlags::ACTIONABLE);
	let kept = if options.interactive {
		actionable
	} else {
		actionable || node.label.is_some()
	};

	if !kept {
		for child in &node.children {
			format_node(child, depth, options, next_ref, refs, lines);
		}
		return;
	}

	if options.depth.is_some_and(|max| depth > max as usize) {
		return;
	}

	let ref_id = if actionable {
		let id = format!("e{}", *next_ref);
		*next_ref += 1;
		if let Some(bounds) = node.bounds {
			refs.insert(
				id.clone(),
				RefEntry {
					bounds,
					label: node.label.clone(),
				},
			);
		}
		Some(id)
	} else {
		None
	};

	let mut line = String::new();
	for _ in 0..depth {
		line.push_str("  ");
	}
	if let Some(id) = ref_id {
		let _ = write!(line, "@{id} {}", node.role);
	} else {
		// Three spaces where `@eN` would sit, followed by the separator space.
		let _ = write!(line, "    {}", node.role);
	}

	if let Some(label) = &node.label {
		let shown = escape_quoted(&truncate_chars(label, MAX_LABEL_CHARS));
		let _ = write!(line, " \"{shown}\"");
	}
	if let Some(id) = &node.id {
		let _ = write!(line, " id={id}");
	}
	if let Some(value) = &node.value {
		let shown = escape_quoted(&truncate_chars(value, MAX_VALUE_CHARS));
		let _ = write!(line, " value=\"{shown}\"");
	}
	if node.flags.has(NodeFlags::CHECKED) {
		line.push_str(" checked");
	}
	if node.flags.has(NodeFlags::SELECTED) {
		line.push_str(" selected");
	}
	if node.flags.has(NodeFlags::FOCUSED) {
		line.push_str(" focused");
	}
	if node.flags.has(NodeFlags::DISABLED) {
		line.push_str(" disabled");
	}
	if node.flags.has(NodeFlags::SCROLLABLE) {
		line.push_str(" scrollable");
	}

	lines.push(line);

	for child in &node.children {
		format_node(child, depth + 1, options, next_ref, refs, lines);
	}
}

fn parse_node_bounds(xml: roxmltree::Node<'_, '_>, flavor: XmlFlavor) -> Option<Bounds> {
	match flavor {
		XmlFlavor::Android => xml.attribute("bounds").and_then(parse_android_bounds),
		XmlFlavor::Apple => {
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
	}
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
	if short.is_empty() || short.chars().any(char::is_whitespace) {
		None
	} else {
		Some(short.to_owned())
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
		| "ExtendedFloatingActionButton" => "button".to_owned(),
		"TextView" | "AppCompatTextView" | "MaterialTextView" => "text".to_owned(),
		"EditText"
		| "AppCompatEditText"
		| "TextInputEditText"
		| "AutoCompleteTextView"
		| "MultiAutoCompleteTextView" => "textfield".to_owned(),
		"Switch" | "SwitchCompat" | "SwitchMaterial" | "ToggleButton" => "switch".to_owned(),
		"CheckBox" | "AppCompatCheckBox" | "MaterialCheckBox" | "CheckedTextView" => {
			"checkbox".to_owned()
		}
		"RadioButton" | "AppCompatRadioButton" | "MaterialRadioButton" => "radio".to_owned(),
		"ImageView" | "AppCompatImageView" => "image".to_owned(),
		"SeekBar" | "AppCompatSeekBar" | "Slider" => "slider".to_owned(),
		"ScrollView" | "HorizontalScrollView" | "NestedScrollView" => "scroll".to_owned(),
		"RecyclerView" | "ListView" | "GridView" => "list".to_owned(),
		"WebView" => "webview".to_owned(),
		"Spinner" | "NumberPicker" => "picker".to_owned(),
		"ProgressBar" => "progress".to_owned(),
		"View" | "ViewGroup" | "FrameLayout" | "LinearLayout" | "RelativeLayout"
		| "ConstraintLayout" | "CoordinatorLayout" | "CardView" | "MaterialCardView" => "view".to_owned(),
		other => other.to_ascii_lowercase(),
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
		"Image" | "Icon" => "image".to_owned(),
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
		other => other.to_ascii_lowercase(),
	}
}

fn clean_text(raw: &str) -> Option<String> {
	let normalized: String = raw
		.chars()
		.map(|ch| {
			if matches!(ch, '\r' | '\n' | '\t') {
				' '
			} else {
				ch
			}
		})
		.collect();
	let trimmed = normalized.trim();
	if trimmed.is_empty() {
		None
	} else {
		Some(trimmed.to_owned())
	}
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
	fn android_fixture_renders_compact_tree_with_refs_and_filters() {
		let result = render_snapshot(ANDROID_FIXTURE, &SnapshotOptions::default()).unwrap();
		assert_eq!(result.width, 1080);
		assert_eq!(result.height, 2400);
		assert_eq!(result.hash.len(), 12);
		assert!(!result.unchanged);

		let expected_body = [
			r#"@e1 button "Sign in" id=login_button"#,
			r#"@e2 textfield "Email" id=email_input value="a@example.com" focused"#,
			r#"    text "Forgot your password?""#,
			r#"@e3 switch "Remember me" checked"#,
			r#"@e4 view "Continue with passkey" id=continue_card"#,
			"@e5 list id=feed scrollable",
			r#"  @e6 button "Item one" disabled"#,
		]
		.join("\n");
		assert_eq!(
			result.output,
			format!("screen 1080x2400 hash={}\n{expected_body}", result.hash)
		);
		assert_eq!(result.refs.len(), 6);
		assert_eq!(result.refs["e1"].bounds.center(), (540, 270));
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
			r#"    text "Forgot your password?""#,
			r#"@e3 switch "Remember me" checked"#,
		]
		.join("\n");
		assert_eq!(
			result.output,
			format!("screen 390x844 hash={}\n{expected_body}", result.hash)
		);
		assert!(!result.output.contains("Hidden"));
		assert!(!result.output.contains("Offscreen"));
		assert!(!result.output.contains("Zero"));
		assert_eq!(result.refs["e1"].bounds.center(), (195, 122));
		assert_eq!(result.refs["e3"].bounds.center(), (45, 275));
	}

	#[test]
	fn ref_table_roundtrips_and_reports_specific_errors() {
		let dir = std::env::temp_dir().join(format!("leptoskit-refs-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);

		let target = Target {
			kind: TargetKind::Android,
			device: Some("SM02E4060324957".to_owned()),
			remote: Some("studio".to_owned()),
			application: None,
			url: None,
			browser: None,
			endpoint: None,
			capabilities: BTreeMap::new(),
			headless: true,
			startup_seconds: 30,
			command_seconds: 30,
			wait_seconds: 15,
			artifacts: dir.clone(),
		};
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
				label: Some("Sign in".to_owned()),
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
				label: Some("Next".to_owned()),
			},
		);
		let table = RefTable {
			target: RefTarget::from_target(&target),
			source: SnapshotSource::Adb,
			hash: "0123456789ab".to_owned(),
			width: 1080,
			height: 2400,
			refs,
		};
		save_ref_table(&path, &table).unwrap();

		let loaded = load_ref_table(&path).unwrap();
		assert_eq!(loaded, table);

		let expected = RefTarget::from_target(&target);
		// Accepts with and without `@`.
		assert_eq!(
			loaded.resolve(&expected, "e1").unwrap().bounds.center(),
			(60, 50)
		);
		assert_eq!(
			loaded.resolve(&expected, "@e2").unwrap().bounds.center(),
			(100, 125)
		);

		// Unknown ref names highest ref.
		let unknown = loaded.resolve(&expected, "e9").unwrap_err();
		assert!(unknown.to_string().contains("e2"), "{unknown}");

		// Wrong target is rejected explicitly.
		let other = RefTarget {
			kind: TargetKind::Android,
			device: Some("emulator-5554".to_owned()),
			remote: None,
		};
		let wrong = loaded.resolve(&other, "e1").unwrap_err();
		assert!(wrong.to_string().contains("different target"), "{wrong}");

		let _ = std::fs::remove_dir_all(&dir);
	}
}
