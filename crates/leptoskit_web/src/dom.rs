//! Direct fine-grained DOM mount, single-pass hydration, and minimal keyed
//! patching — both for real browsers (`web_sys` on `wasm32`) and for native
//! host tests (`MemoryDom`) using the exact same [`crate::vdom::diff_node`]
//! reconciler.

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use std::borrow::Cow;
use std::collections::HashMap;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use std::fmt::Write as _;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use std::sync::Arc;

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_native::Element;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_native::EventOutcome;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_native::NativeEvent;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_native::NativeKind;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_native::SliderState;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_native::reactive::Bindings;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_native::remember::ScreenState;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_reactive::MemorySharedContext;
use leptoskit_reactive::Owner;

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_reactive::RenderEffect;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_reactive::SharedContext as _;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_reactive::flight_recorder;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_reactive::flight_recorder::FlightEventKind;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use leptoskit_reactive::on_cleanup;

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::html::is_void_element;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::html::write_escaped_attr;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::html::write_escaped_text;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::styles::ScopeSet;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::styles::assemble_stylesheet;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::styles::color_css;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::sync::Mutex;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::AttrPatch;

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::ChildOp;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::Handlers;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::NodePatch;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::ScopedTree;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::TreeScan;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::VNode;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::VRegion;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::compile_region_children;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::compile_scoped_reactive;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::diff_children;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::diff_node;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::mark_root;

/// Handle to a mounted or hydrated reactive root.
///
/// Dropping the handle disposes its reactive [`Owner`], stopping all render
/// effects and tearing down registered event listeners. Call
/// [`MountedHandle::forget`] when mounting a top-level browser application that
/// should live for the lifetime of the page.
pub struct MountedHandle {
	owner: Option<Owner>,
}

impl MountedHandle {
	/// Wraps a root [`Owner`] in a [`MountedHandle`].
	#[must_use]
	pub const fn new(owner: Owner) -> Self {
		Self { owner: Some(owner) }
	}

	/// Explicitly disposes the mounted root immediately.
	pub fn dispose(mut self) {
		if let Some(owner) = self.owner.take() {
			owner.dispose();
		}
	}

	/// Keeps the mounted root alive for the rest of the program/page lifetime.
	pub fn forget(mut self) {
		let _ = self.owner.take();
	}
}

impl Drop for MountedHandle {
	fn drop(&mut self) {
		if let Some(owner) = self.owner.take() {
			owner.dispose();
		}
	}
}

/// Parses the JSON payload emitted by SSR inside `<script id="__leptoskit_hydration__">`
/// into a `HashMap<u64, String>` ready for
/// [`leptoskit_reactive::MemorySharedContext::new_hydrate`].
#[must_use]
pub fn parse_hydration_payload(json: &str) -> HashMap<u64, String> {
	parse_hydration_payload_inner(json).unwrap_or_default()
}

fn parse_hydration_payload_inner(json: &str) -> Option<HashMap<u64, String>> {
	let bytes = json.as_bytes();
	let mut pos = skip_json_ws(bytes, 0);

	if bytes.get(pos) != Some(&b'{') {
		return None;
	}

	pos = skip_json_ws(bytes, pos + 1);
	let mut map = HashMap::new();

	if bytes.get(pos) == Some(&b'}') {
		return (skip_json_ws(bytes, pos + 1) == bytes.len()).then_some(map);
	}

	loop {
		let (key_str, next) = parse_json_string(json, pos)?;
		let key: u64 = key_str.parse().ok()?;
		pos = skip_json_ws(bytes, next);

		if bytes.get(pos) != Some(&b':') {
			return None;
		}

		pos = skip_json_ws(bytes, pos + 1);
		let (value, next) = parse_json_value(json, pos)?;
		map.insert(key, value);
		pos = skip_json_ws(bytes, next);

		match bytes.get(pos) {
			Some(&b',') => pos = skip_json_ws(bytes, pos + 1),
			Some(&b'}') => {
				return (skip_json_ws(bytes, pos + 1) == bytes.len()).then_some(map);
			}
			_ => return None,
		}
	}
}

const MAX_JSON_DEPTH: usize = 128;

fn parse_json_value(input: &str, start: usize) -> Option<(String, usize)> {
	if input.as_bytes().get(start) == Some(&b'"') {
		return parse_json_string(input, start);
	}

	let end = skip_json_value(input, start, 0)?;
	Some((input[start..end].to_owned(), end))
}

fn skip_json_value(input: &str, start: usize, depth: usize) -> Option<usize> {
	if depth >= MAX_JSON_DEPTH {
		return None;
	}

	let bytes = input.as_bytes();
	match bytes.get(start)? {
		b'"' => skip_json_string(input, start),
		b'{' => skip_json_object(input, start, depth + 1),
		b'[' => skip_json_array(input, start, depth + 1),
		b't' => (bytes.get(start..start + 4) == Some(b"true")).then_some(start + 4),
		b'f' => (bytes.get(start..start + 5) == Some(b"false")).then_some(start + 5),
		b'n' => (bytes.get(start..start + 4) == Some(b"null")).then_some(start + 4),
		b'-' | b'0'..=b'9' => skip_json_number(bytes, start),
		_ => None,
	}
}

fn skip_json_object(input: &str, start: usize, depth: usize) -> Option<usize> {
	let bytes = input.as_bytes();
	let mut pos = skip_json_ws(bytes, start + 1);

	if bytes.get(pos) == Some(&b'}') {
		return Some(pos + 1);
	}

	loop {
		pos = skip_json_string(input, pos)?;
		pos = skip_json_ws(bytes, pos);

		if bytes.get(pos) != Some(&b':') {
			return None;
		}

		pos = skip_json_ws(bytes, pos + 1);
		pos = skip_json_value(input, pos, depth)?;
		pos = skip_json_ws(bytes, pos);

		match bytes.get(pos) {
			Some(&b',') => pos = skip_json_ws(bytes, pos + 1),
			Some(&b'}') => return Some(pos + 1),
			_ => return None,
		}
	}
}

fn skip_json_array(input: &str, start: usize, depth: usize) -> Option<usize> {
	let bytes = input.as_bytes();
	let mut pos = skip_json_ws(bytes, start + 1);

	if bytes.get(pos) == Some(&b']') {
		return Some(pos + 1);
	}

	loop {
		pos = skip_json_value(input, pos, depth)?;
		pos = skip_json_ws(bytes, pos);

		match bytes.get(pos) {
			Some(&b',') => pos = skip_json_ws(bytes, pos + 1),
			Some(&b']') => return Some(pos + 1),
			_ => return None,
		}
	}
}

fn skip_json_string(input: &str, start: usize) -> Option<usize> {
	let bytes = input.as_bytes();

	if bytes.get(start) != Some(&b'"') {
		return None;
	}

	let mut pos = start + 1;

	while pos < bytes.len() {
		match bytes[pos] {
			b'"' => return Some(pos + 1),
			b'\\' => pos = skip_json_escape(bytes, pos + 1)?,
			0x00..=0x1F => return None,
			_ => pos += 1,
		}
	}

	None
}

fn skip_json_escape(bytes: &[u8], pos: usize) -> Option<usize> {
	let esc = *bytes.get(pos)?;
	let next = pos + 1;

	match esc {
		b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => Some(next),
		b'u' => {
			let code = parse_hex4(bytes, next)?;
			let after_high = next + 4;

			if (0xD800..=0xDBFF).contains(&code) {
				if bytes.get(after_high..after_high + 2) != Some(b"\\u") {
					return None;
				}

				let low = parse_hex4(bytes, after_high + 2)?;

				if !(0xDC00..=0xDFFF).contains(&low) {
					return None;
				}

				Some(after_high + 6)
			} else if (0xDC00..=0xDFFF).contains(&code) {
				None
			} else {
				Some(after_high)
			}
		}
		_ => None,
	}
}

fn skip_json_number(bytes: &[u8], start: usize) -> Option<usize> {
	let mut pos = start;

	if bytes.get(pos) == Some(&b'-') {
		pos += 1;
	}

	match bytes.get(pos) {
		Some(&b'0') => pos += 1,
		Some(b'1'..=b'9') => pos = skip_digits(bytes, pos + 1),
		_ => return None,
	}

	if bytes.get(pos) == Some(&b'.') {
		pos += 1;
		if !matches!(bytes.get(pos), Some(b'0'..=b'9')) {
			return None;
		}
		pos = skip_digits(bytes, pos + 1);
	}

	if matches!(bytes.get(pos), Some(b'e' | b'E')) {
		pos += 1;
		if matches!(bytes.get(pos), Some(b'+' | b'-')) {
			pos += 1;
		}
		if !matches!(bytes.get(pos), Some(b'0'..=b'9')) {
			return None;
		}
		pos = skip_digits(bytes, pos + 1);
	}

	Some(pos)
}

fn skip_digits(bytes: &[u8], mut pos: usize) -> usize {
	while matches!(bytes.get(pos), Some(b'0'..=b'9')) {
		pos += 1;
	}

	pos
}

fn skip_json_ws(bytes: &[u8], mut pos: usize) -> usize {
	while matches!(bytes.get(pos), Some(b' ' | b'\t' | b'\r' | b'\n')) {
		pos += 1;
	}

	pos
}

fn parse_hex4(bytes: &[u8], pos: usize) -> Option<u16> {
	let slice = bytes.get(pos..pos + 4)?;
	let mut val = 0_u16;

	for &b in slice {
		let digit = match b {
			b'0'..=b'9' => u16::from(b - b'0'),
			b'a'..=b'f' => u16::from(b - b'a' + 10),
			b'A'..=b'F' => u16::from(b - b'A' + 10),
			_ => return None,
		};

		val = (val << 4) | digit;
	}

	Some(val)
}

fn parse_json_string(input: &str, start: usize) -> Option<(String, usize)> {
	let bytes = input.as_bytes();

	if bytes.get(start) != Some(&b'"') {
		return None;
	}

	let mut pos = start + 1;
	let mut out = String::new();
	let mut chunk_start = pos;

	while pos < bytes.len() {
		match bytes[pos] {
			b'"' => {
				out.push_str(&input[chunk_start..pos]);
				return Some((out, pos + 1));
			}
			b'\\' => {
				out.push_str(&input[chunk_start..pos]);
				pos += 1;
				let esc = *bytes.get(pos)?;
				pos += 1;
				match esc {
					b'"' => out.push('"'),
					b'\\' => out.push('\\'),
					b'/' => out.push('/'),
					b'b' => out.push('\u{0008}'),
					b'f' => out.push('\u{000C}'),
					b'n' => out.push('\n'),
					b'r' => out.push('\r'),
					b't' => out.push('\t'),
					b'u' => {
						let code = parse_hex4(bytes, pos)?;
						pos += 4;
						let ch = if (0xD800..=0xDBFF).contains(&code) {
							if bytes.get(pos..pos + 2) != Some(b"\\u") {
								return None;
							}

							let low = parse_hex4(bytes, pos + 2)?;

							if !(0xDC00..=0xDFFF).contains(&low) {
								return None;
							}

							pos += 6;
							let scalar = 0x10000
								+ ((u32::from(code - 0xD800) << 10) | u32::from(low - 0xDC00));
							char::from_u32(scalar)?
						} else {
							char::from_u32(u32::from(code))?
						};

						out.push(ch);
					}
					_ => return None,
				}

				chunk_start = pos;
			}
			0x00..=0x1F => return None,
			_ => pos += 1,
		}
	}

	None
}

/// Marks the positions in `seq` belonging to a longest strictly increasing
/// subsequence using `O(N log N)` patience sorting.
///
/// Keyed browser DOM reconciliation keeps marked nodes stationary so moving an
/// item to the front of an `N`-item list performs `1` `insertBefore` call
/// instead of `N - 1`.
#[cfg_attr(
	not(any(test, all(target_arch = "wasm32", feature = "csr"))),
	expect(
		dead_code,
		reason = "used by browser keyed reconciliation and host unit tests"
	)
)]
pub(crate) fn lis_indices(seq: &[usize]) -> Vec<bool> {
	let n = seq.len();
	let mut keep = vec![false; n];

	if n == 0 {
		return keep;
	}

	let mut tails: Vec<usize> = Vec::with_capacity(n);
	let mut prev: Vec<Option<usize>> = vec![None; n];

	for (i, &value) in seq.iter().enumerate() {
		let pos = tails.partition_point(|&tail_i| seq[tail_i] < value);

		if pos > 0 {
			prev[i] = Some(tails[pos - 1]);
		}

		if pos == tails.len() {
			tails.push(i);
		} else {
			tails[pos] = i;
		}
	}

	let mut cursor = tails.last().copied();

	while let Some(idx) = cursor {
		keep[idx] = true;
		cursor = prev[idx];
	}

	keep
}

/// Returns a `Vec<bool>` aligned with `new_to_old` where `true` marks matched
/// nodes belonging to the longest strictly increasing subsequence of old
/// indices (stationary anchors that do not need `insertBefore`).
#[cfg_attr(
	not(any(test, all(target_arch = "wasm32", feature = "csr"))),
	expect(
		dead_code,
		reason = "used by browser keyed reconciliation and host unit tests"
	)
)]
pub(crate) fn keyed_stationary_mask(new_to_old: &[Option<usize>]) -> Vec<bool> {
	let mut matched_positions = Vec::with_capacity(new_to_old.len());
	let mut matched_old_indices = Vec::with_capacity(new_to_old.len());

	for (new_idx, &old_idx) in new_to_old.iter().enumerate() {
		if let Some(old_idx) = old_idx {
			matched_positions.push(new_idx);
			matched_old_indices.push(old_idx);
		}
	}

	let lis = lis_indices(&matched_old_indices);
	let mut stationary = vec![false; new_to_old.len()];

	for (pos, keep) in matched_positions.into_iter().zip(lis) {
		stationary[pos] = keep;
	}

	stationary
}

// ===========================================================================
// Host-testable MemoryDom (uses the exact same reconciler & hydrator)
// ===========================================================================

/// Opaque identifier of a node stored inside [`MemoryDom`].
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DomNodeId(pub usize);

/// Counters recorded by [`MemoryDom`] for asserting minimal DOM mutations,
/// node reuse across keyed moves, and clean hydration.
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DomStats {
	/// Number of reactive render commits applied.
	pub commits: usize,
	/// Number of DOM nodes newly allocated.
	pub nodes_created: usize,
	/// Number of existing DOM nodes reused in place during hydration or patching.
	pub nodes_reused: usize,
	/// Number of DOM nodes repositioned via keyed moves.
	pub nodes_moved: usize,
	/// Number of DOM nodes removed.
	pub nodes_removed: usize,
	/// Number of individual attribute sets or removals applied.
	pub attr_updates: usize,
	/// Number of text node updates applied in place.
	pub text_updates: usize,
	/// Number of hydration mismatches that required node replacement.
	pub hydration_mismatches: usize,
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
#[derive(Clone)]
struct MemElement {
	tag: Cow<'static, str>,
	namespace: Option<&'static str>,
	attrs: Vec<(Cow<'static, str>, Option<String>)>,
	props: Vec<(Cow<'static, str>, String)>,
	handlers: Option<Handlers>,
	control_chain: Vec<Handlers>,
	scroll_chain: Option<Vec<Handlers>>,
	kind: Option<NativeKind>,
	slider: Option<SliderState>,
	children: Vec<DomNodeId>,
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
#[derive(Clone)]
enum MemNode {
	Element(MemElement),
	Text(String),
	RawHtml(String),
	Fragment(Vec<DomNodeId>),
	Island {
		name: String,
		props_json: String,
		lazy: bool,
		children: Vec<DomNodeId>,
	},
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
struct MemEntry {
	node: Option<MemNode>,
	parent: Option<DomNodeId>,
	binding_owner: Option<Owner>,
	region_owner: Option<Owner>,
	region_vnodes: Vec<VNode>,
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
type EffectWork = (
	Vec<(DomNodeId, Box<Bindings>)>,
	Vec<(DomNodeId, Box<VRegion>)>,
	Vec<Owner>,
);

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
#[derive(Default)]
struct MemoryDomState {
	entries: Vec<MemEntry>,
	root: Option<DomNodeId>,
	stylesheet: String,
	scopes: ScopeSet,
	last_scan: TreeScan,
	stats: DomStats,
	pending_bindings: Vec<(DomNodeId, Box<Bindings>)>,
	pending_regions: Vec<(DomNodeId, Box<VRegion>)>,
	retired_owners: Vec<Owner>,
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
impl MemoryDomState {
	fn take_effect_work(&mut self) -> EffectWork {
		(
			std::mem::take(&mut self.pending_bindings),
			std::mem::take(&mut self.pending_regions),
			std::mem::take(&mut self.retired_owners),
		)
	}

	fn retire_all_effects(&mut self) -> Vec<Owner> {
		self.pending_bindings.clear();
		self.pending_regions.clear();
		let mut retired = std::mem::take(&mut self.retired_owners);

		for entry in &mut self.entries {
			if let Some(owner) = entry.binding_owner.take() {
				retired.push(owner);
			}

			if let Some(owner) = entry.region_owner.take() {
				retired.push(owner);
			}
		}

		retired
	}

	fn alloc(&mut self, node: MemNode, parent: Option<DomNodeId>) -> DomNodeId {
		let id = DomNodeId(self.entries.len());
		self.entries.push(MemEntry {
			node: Some(node),
			parent,
			binding_owner: None,
			region_owner: None,
			region_vnodes: Vec::new(),
		});
		self.stats.nodes_created += 1;
		id
	}

	fn create_vnode(&mut self, vnode: &VNode, parent: Option<DomNodeId>) -> DomNodeId {
		match vnode {
			VNode::Text(text) => self.alloc(MemNode::Text(text.clone()), parent),
			VNode::RawHtml(raw) => self.alloc(MemNode::RawHtml(raw.as_str().to_owned()), parent),
			VNode::Fragment(children) => {
				let id = self.alloc(MemNode::Fragment(Vec::new()), parent);
				let child_ids: Vec<DomNodeId> = children
					.iter()
					.map(|c| self.create_vnode(c, Some(id)))
					.collect();
				if let Some(MemNode::Fragment(slot)) = &mut self.entries[id.0].node {
					*slot = child_ids;
				}

				id
			}
			VNode::Island(island) => {
				let id = self.alloc(
					MemNode::Island {
						name: island.name.clone(),
						props_json: island.props_json.clone(),
						lazy: island.lazy,
						children: Vec::new(),
					},
					parent,
				);
				let child_ids: Vec<DomNodeId> = island
					.children
					.iter()
					.map(|c| self.create_vnode(c, Some(id)))
					.collect();
				if let Some(MemNode::Island { children, .. }) = &mut self.entries[id.0].node {
					*children = child_ids;
				}

				id
			}
			VNode::Element(el) => {
				let id = self.alloc(
					MemNode::Element(MemElement {
						tag: el.tag.clone(),
						namespace: el.namespace,
						attrs: el.attrs.clone(),
						props: el.props.clone(),
						handlers: el.handlers.clone(),
						control_chain: el.control_chain.clone(),
						scroll_chain: el.scroll_chain.clone(),
						kind: el.kind,
						slider: el.slider,
						children: Vec::new(),
					}),
					parent,
				);
				if let Some(region) = &el.region {
					self.pending_regions.push((id, region.clone()));
				} else {
					let child_ids: Vec<DomNodeId> = el
						.children
						.iter()
						.map(|c| self.create_vnode(c, Some(id)))
						.collect();

					if let Some(MemNode::Element(slot)) = &mut self.entries[id.0].node {
						slot.children = child_ids;
					}
				}
				if let Some(bindings) = &el.bindings {
					self.pending_bindings.push((id, bindings.clone()));
				}

				id
			}
		}
	}

	fn remove_subtree(&mut self, id: DomNodeId) {
		if let Some(owner) = self.entries[id.0].binding_owner.take() {
			self.retired_owners.push(owner);
		}

		if let Some(owner) = self.entries[id.0].region_owner.take() {
			self.retired_owners.push(owner);
		}

		self.entries[id.0].region_vnodes.clear();

		let children = match self.entries[id.0].node.take() {
			Some(MemNode::Element(el)) => el.children,
			Some(MemNode::Fragment(c) | MemNode::Island { children: c, .. }) => c,
			Some(MemNode::Text(_) | MemNode::RawHtml(_)) => Vec::new(),
			None => return,
		};

		self.stats.nodes_removed += 1;

		for child in children {
			self.remove_subtree(child);
		}
	}

	fn hydrate_node(
		&mut self,
		existing_id: DomNodeId,
		vnode: &VNode,
		parent: Option<DomNodeId>,
	) -> DomNodeId {
		match vnode {
			VNode::Text(expected) => {
				if let Some(MemNode::Text(actual)) = &mut self.entries[existing_id.0].node {
					self.stats.nodes_reused += 1;

					if actual != expected {
						actual.clone_from(expected);
						self.stats.text_updates += 1;
					}
					return existing_id;
				}
			}
			VNode::RawHtml(expected) => {
				if let Some(MemNode::RawHtml(actual)) = &mut self.entries[existing_id.0].node {
					self.stats.nodes_reused += 1;

					if actual != expected.as_str() {
						expected.as_str().clone_into(actual);
					}
					return existing_id;
				}
			}
			VNode::Fragment(expected_children) => {
				let old_children =
					if let Some(MemNode::Fragment(c)) = &self.entries[existing_id.0].node {
						Some(c.clone())
					} else {
						None
					};
				if let Some(old_children) = old_children {
					self.stats.nodes_reused += 1;
					let new_children =
						self.hydrate_children(existing_id, &old_children, expected_children);

					if let Some(MemNode::Fragment(slot)) = &mut self.entries[existing_id.0].node {
						*slot = new_children;
					}
					return existing_id;
				}
			}
			VNode::Island(expected) => {
				let matched = if let Some(MemNode::Island { name, children, .. }) =
					&self.entries[existing_id.0].node
					&& name == &expected.name
				{
					Some(children.clone())
				} else {
					None
				};
				if let Some(old_children) = matched {
					self.stats.nodes_reused += 1;
					let new_children =
						self.hydrate_children(existing_id, &old_children, &expected.children);
					if let Some(MemNode::Island {
						props_json,
						lazy,
						children,
						..
					}) = &mut self.entries[existing_id.0].node
					{
						props_json.clone_from(&expected.props_json);
						*lazy = expected.lazy;
						*children = new_children;
					}
					return existing_id;
				}
			}
			VNode::Element(expected) => {
				let matched = if let Some(MemNode::Element(actual)) =
					&self.entries[existing_id.0].node
					&& actual.tag == expected.tag
					&& actual.namespace == expected.namespace
				{
					Some(actual.children.clone())
				} else {
					None
				};
				if let Some(old_children) = matched {
					self.stats.nodes_reused += 1;
					let new_children = if expected.region.is_some() {
						old_children
					} else {
						self.hydrate_children(existing_id, &old_children, &expected.children)
					};

					if let Some(MemNode::Element(actual)) = &mut self.entries[existing_id.0].node {
						actual.attrs.clone_from(&expected.attrs);
						actual.props.clone_from(&expected.props);
						actual.handlers.clone_from(&expected.handlers);
						actual.control_chain.clone_from(&expected.control_chain);
						actual.scroll_chain.clone_from(&expected.scroll_chain);
						actual.kind = expected.kind;
						actual.slider = expected.slider;
						actual.children = new_children;
					}

					if let Some(owner) = self.entries[existing_id.0].binding_owner.take() {
						self.retired_owners.push(owner);
					}

					if let Some(owner) = self.entries[existing_id.0].region_owner.take() {
						self.retired_owners.push(owner);
					}

					if let Some(bindings) = &expected.bindings {
						self.pending_bindings.push((existing_id, bindings.clone()));
					}

					if let Some(region) = &expected.region {
						self.pending_regions.push((existing_id, region.clone()));
					}
					return existing_id;
				}
			}
		}

		// Hydration mismatch: record breadcrumb and fall back to fresh mount.
		self.stats.hydration_mismatches += 1;
		flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.hydration_mismatch");
		self.remove_subtree(existing_id);
		self.create_vnode(vnode, parent)
	}

	fn hydrate_children(
		&mut self,
		parent: DomNodeId,
		existing: &[DomNodeId],
		expected: &[VNode],
	) -> Vec<DomNodeId> {
		let shared = existing.len().min(expected.len());
		let mut next = Vec::with_capacity(expected.len());

		for i in 0..shared {
			next.push(self.hydrate_node(existing[i], &expected[i], Some(parent)));
		}

		for &extra in &existing[shared..] {
			self.stats.hydration_mismatches += 1;
			self.remove_subtree(extra);
		}

		for vnode in &expected[shared..] {
			self.stats.hydration_mismatches += 1;
			next.push(self.create_vnode(vnode, Some(parent)));
		}

		next
	}

	fn apply_patch(
		&mut self,
		id: DomNodeId,
		patch: NodePatch,
		parent: Option<DomNodeId>,
		new_vnode: Option<&VNode>,
	) -> DomNodeId {
		match patch {
			NodePatch::Replace(new_vnode) => {
				self.remove_subtree(id);
				self.create_vnode(&new_vnode, parent)
			}
			NodePatch::SetText(text) => {
				if let Some(MemNode::Text(slot)) = &mut self.entries[id.0].node {
					*slot = text;
					self.stats.text_updates += 1;
					self.stats.nodes_reused += 1;
				}

				id
			}
			NodePatch::SetRawHtml(raw) => {
				if let Some(MemNode::RawHtml(slot)) = &mut self.entries[id.0].node {
					*slot = raw.into_inner();
					self.stats.nodes_reused += 1;
				}

				id
			}
			NodePatch::PatchFragment(ops) => {
				let old_children = if let Some(MemNode::Fragment(c)) = &self.entries[id.0].node {
					c.clone()
				} else {
					return id;
				};

				self.stats.nodes_reused += 1;
				let new_c = match new_vnode {
					Some(VNode::Fragment(c)) => Some(c.as_slice()),
					_ => None,
				};

				let new_children = self.apply_child_ops(id, &old_children, ops, new_c);
				if let Some(MemNode::Fragment(slot)) = &mut self.entries[id.0].node {
					*slot = new_children;
				}

				id
			}
			NodePatch::PatchIsland {
				props_json,
				children: ops,
			} => {
				let old_children =
					if let Some(MemNode::Island { children, .. }) = &self.entries[id.0].node {
						children.clone()
					} else {
						return id;
					};

				self.stats.nodes_reused += 1;
				let new_c = match new_vnode {
					Some(VNode::Island(island)) => Some(island.children.as_slice()),
					_ => None,
				};

				let new_children = self.apply_child_ops(id, &old_children, ops, new_c);
				if let Some(MemNode::Island {
					props_json: slot_props,
					children,
					..
				}) = &mut self.entries[id.0].node
				{
					if let Some(new_props) = props_json {
						*slot_props = new_props;
						self.stats.attr_updates += 1;
					}
					*children = new_children;
				}

				id
			}
			NodePatch::PatchElement {
				attrs,
				props,
				update_listeners,
				new_handlers,
				new_control_chain,
				new_scroll_chain,
				new_slider,
				new_bindings,
				new_region,
				children: ops,
			} => {
				self.stats.nodes_reused += 1;
				let old_children = if let Some(MemNode::Element(el)) = &mut self.entries[id.0].node
				{
					self.stats.attr_updates += attrs.len();
					patch_mem_attrs_and_props(el, attrs, props);

					if update_listeners {
						el.handlers = new_handlers;
						el.control_chain = new_control_chain;
						el.scroll_chain = new_scroll_chain;
						el.slider = new_slider;
					}

					el.children.clone()
				} else {
					return id;
				};
				if let Some(next_bindings) = new_bindings {
					if let Some(owner) = self.entries[id.0].binding_owner.take() {
						self.retired_owners.push(owner);
					}

					if let Some(bindings) = next_bindings {
						self.pending_bindings.push((id, bindings));
					}
				}

				let has_live_region = match new_region {
					Some(Some(region)) => {
						if let Some(owner) = self.entries[id.0].region_owner.take() {
							self.retired_owners.push(owner);
						}

						self.pending_regions.push((id, region));
						true
					}
					Some(None) => {
						if let Some(owner) = self.entries[id.0].region_owner.take() {
							self.retired_owners.push(owner);
						}

						let prev_region_vnodes =
							std::mem::take(&mut self.entries[id.0].region_vnodes);
						let new_c = match new_vnode {
							Some(VNode::Element(ve)) => ve.children.as_slice(),
							_ => &[],
						};

						let transition_ops = diff_children(&prev_region_vnodes, new_c);
						let new_children =
							self.apply_child_ops(id, &old_children, transition_ops, Some(new_c));
						if let Some(MemNode::Element(el)) = &mut self.entries[id.0].node {
							el.children = new_children;
						}
						return id;
					}
					None => self.entries[id.0].region_owner.is_some(),
				};

				if !has_live_region {
					let new_c = match new_vnode {
						Some(VNode::Element(ve)) => Some(ve.children.as_slice()),
						_ => None,
					};

					let new_children = self.apply_child_ops(id, &old_children, ops, new_c);

					if let Some(MemNode::Element(el)) = &mut self.entries[id.0].node {
						el.children = new_children;
					}
				}

				id
			}
		}
	}

	fn apply_child_ops(
		&mut self,
		parent: DomNodeId,
		old_children: &[DomNodeId],
		ops: Vec<ChildOp>,
		new_vnodes: Option<&[VNode]>,
	) -> Vec<DomNodeId> {
		let mut removals = Vec::new();
		let mut ordered_entries: Vec<(usize, DomNodeId)> = Vec::new();
		let mut next_seq = 0usize;

		for op in ops {
			match op {
				ChildOp::Remove { old_index } => {
					removals.push(old_children[old_index]);
				}
				ChildOp::Keep { old_index, patch } => {
					let mut child_id = old_children[old_index];
					if let Some(patch) = patch {
						let target_vnode = new_vnodes.and_then(|nodes| nodes.get(next_seq));
						child_id = self.apply_patch(child_id, *patch, Some(parent), target_vnode);
					} else {
						self.stats.nodes_reused += 1;
					}

					ordered_entries.push((next_seq, child_id));
					next_seq += 1;
				}
				ChildOp::Move {
					old_index,
					new_index,
					patch,
				} => {
					let mut child_id = old_children[old_index];
					self.stats.nodes_moved += 1;
					if let Some(patch) = patch {
						let target_vnode = new_vnodes.and_then(|nodes| nodes.get(new_index));
						child_id = self.apply_patch(child_id, *patch, Some(parent), target_vnode);
					} else {
						self.stats.nodes_reused += 1;
					}

					ordered_entries.push((new_index, child_id));
					next_seq = next_seq.max(new_index + 1);
				}
				ChildOp::Replace { old_index, node } => {
					removals.push(old_children[old_index]);
					let fresh = self.create_vnode(&node, Some(parent));
					ordered_entries.push((next_seq, fresh));
					next_seq += 1;
				}
				ChildOp::Insert { new_index, node } => {
					let fresh = self.create_vnode(&node, Some(parent));
					ordered_entries.push((new_index, fresh));
					next_seq = next_seq.max(new_index + 1);
				}
			}
		}

		for removed in removals {
			self.remove_subtree(removed);
		}

		// Preserve final order (`Move`/`Insert` specify target positions; `Keep`
		// preserves relative order alongside them).
		ordered_entries.sort_by_key(|(idx, _)| *idx);
		ordered_entries.into_iter().map(|(_, id)| id).collect()
	}

	fn write_html(&self, id: DomNodeId, out: &mut String) {
		match &self.entries[id.0].node {
			Some(MemNode::Text(text)) => write_escaped_text(out, text),
			Some(MemNode::RawHtml(raw)) => out.push_str(raw),
			Some(MemNode::Fragment(children)) => {
				for &child in children {
					self.write_html(child, out);
				}
			}
			Some(MemNode::Island {
				name,
				props_json,
				lazy,
				children,
			}) => {
				out.push_str("<lk-island data-lk-island=\"");
				write_escaped_attr(out, name);
				out.push_str("\" data-lk-props=\"");
				write_escaped_attr(out, props_json);
				out.push('"');
				if *lazy {
					out.push_str(" data-lk-lazy=\"true\"");
				}

				out.push('>');
				for &child in children {
					self.write_html(child, out);
				}

				out.push_str("</lk-island>");
			}
			Some(MemNode::Element(el)) => {
				out.push('<');
				out.push_str(&el.tag);
				for (name, value) in &el.attrs {
					out.push(' ');
					out.push_str(name);

					if let Some(value) = value {
						out.push_str("=\"");
						write_escaped_attr(out, value);
						out.push('"');
					}
				}

				out.push('>');
				if is_void_element(&el.tag) && el.namespace.is_none() {
					return;
				}
				for &child in &el.children {
					self.write_html(child, out);
				}

				let _ = write!(out, "</{}>", el.tag);
			}
			None => {}
		}
	}

	fn is_interactive(&self, mut current: Option<DomNodeId>) -> bool {
		while let Some(id) = current {
			if let Some(MemNode::Element(el)) = &self.entries[id.0].node {
				let disabled = el.attrs.iter().any(|(k, v)| {
					k.as_ref() == "disabled"
						|| (k.as_ref() == "aria-disabled" && v.as_deref() == Some("true"))
				});

				if disabled {
					return false;
				}
			}

			current = self.entries[id.0].parent;
		}

		true
	}
}

/// Patches an element's attributes and replaces its properties. Like in a
/// browser, a field the app gives no value keeps what was typed into it.
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
fn patch_mem_attrs_and_props(
	el: &mut MemElement,
	attrs: Vec<AttrPatch>,
	props: Vec<(Cow<'static, str>, String)>,
) {
	let typed = el
		.props
		.iter()
		.position(|(name, _)| name == "value" && !has_committed_value(&el.attrs))
		.map(|at| el.props.swap_remove(at));
	apply_mem_attr_patches(&mut el.attrs, attrs);
	el.props = props;

	if !has_committed_value(&el.attrs) {
		el.props.extend(typed);
	}
}

/// Whether the app gives this field a value, which it then goes back to.
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
fn has_committed_value(attrs: &[(Cow<'static, str>, Option<String>)]) -> bool {
	attrs.iter().any(|(name, _)| name == "data-lk-value")
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
fn apply_mem_attr_patches(
	attrs: &mut Vec<(Cow<'static, str>, Option<String>)>,
	patches: Vec<AttrPatch>,
) {
	for attr_patch in patches {
		match attr_patch {
			AttrPatch::Set(name, value) => {
				if let Some(existing) = attrs.iter_mut().find(|(k, _)| *k == name) {
					existing.1 = value;
				} else {
					attrs.push((name, value));
				}
			}
			AttrPatch::Remove(name) => {
				attrs.retain(|(k, _)| *k != name);
			}
		}
	}
}

/// In-memory DOM driver used on native hosts and in tests to verify reactive
/// patching, keyed moves, memo skips, controlled inputs, event bubbling, and
/// SSR hydration without a browser process.
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
#[derive(Clone, Default)]
pub struct MemoryDom {
	inner: Arc<Mutex<MemoryDomState>>,
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
impl MemoryDom {
	/// Creates an empty [`MemoryDom`].
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Seeds this DOM with an initial SSR-rendered [`VNode`] before calling
	/// [`Self::hydrate`].
	pub fn seed_from_vnode(&self, vnode: &VNode) {
		let mut state = self.inner.lock();
		let root = state.create_vnode(vnode, None);
		state.root = Some(root);
		state.pending_bindings.clear();
		state.pending_regions.clear();
		// Reset counters so hydration stats reflect only hydration + post-hydration work.
		state.stats = DomStats::default();
	}

	fn register_binding_cleanup(&self) {
		let dom = self.clone();
		on_cleanup(move || {
			let retired = dom.inner.lock().retire_all_effects();
			drop(retired);
		});
	}

	fn flush_effects(&self, (pending_bindings, pending_regions, retired): EffectWork) {
		drop(retired);

		for (id, bindings) in pending_bindings {
			let owner = Owner::new();
			let dom = self.clone();
			owner.with(move || install_memory_binding_effects(&dom, id, &bindings));
			let stale = {
				let mut state = self.inner.lock();
				if let Some(entry) = state.entries.get_mut(id.0)
					&& entry.node.is_some()
				{
					entry.binding_owner.replace(owner)
				} else {
					Some(owner)
				}
			};

			drop(stale);
		}

		for (id, vregion) in pending_regions {
			self.install_memory_region_effect(id, vregion);
		}
	}

	fn install_memory_region_effect(&self, id: DomNodeId, vregion: Box<VRegion>) {
		let owner = Owner::new();
		let dom = self.clone();
		owner.with(move || {
			RenderEffect::new(move |_| {
				dom.commit_memory_region(id, &vregion);
			});
		});
		let stale = {
			let mut state = self.inner.lock();
			if let Some(entry) = state.entries.get_mut(id.0)
				&& entry.node.is_some()
			{
				entry.region_owner.replace(owner)
			} else {
				Some(owner)
			}
		};
		drop(stale);
	}

	fn commit_memory_region(&self, id: DomNodeId, vregion: &VRegion) {
		let items = leptoskit_native::reactive::defer_regions_scope(|| vregion.region.render());
		let work = {
			let mut state = self.inner.lock();
			let Some(MemNode::Element(el)) = state.entries.get(id.0).and_then(|e| e.node.as_ref())
			else {
				return;
			};
			let old_children = el.children.clone();
			let (next_vnodes, sheets, scan) =
				compile_region_children(items, vregion, Some(&state.scopes));
			for (scope, css) in sheets {
				if state.scopes.insert(scope) && !css.is_empty() {
					state.stylesheet.push_str(&css);
				}
			}

			state.last_scan.merge(scan);
			let old_vnodes = std::mem::take(&mut state.entries[id.0].region_vnodes);
			let new_children = if old_vnodes.is_empty() && !old_children.is_empty() {
				state.hydrate_children(id, &old_children, &next_vnodes)
			} else {
				let ops = diff_children(&old_vnodes, &next_vnodes);

				state.apply_child_ops(id, &old_children, ops, Some(&next_vnodes))
			};
			if let Some(MemNode::Element(el)) = &mut state.entries[id.0].node {
				el.children = new_children;
			}

			state.entries[id.0].region_vnodes = next_vnodes;
			state.take_effect_work()
		};
		self.flush_effects(work);
	}

	fn commit_vnode(
		&self,
		prev: &mut Option<VNode>,
		next: VNode,
		compiled: Option<(String, ScopeSet, TreeScan)>,
	) {
		let work = {
			let mut state = self.inner.lock();
			state.stats.commits += 1;
			if let Some((stylesheet, scopes, scan)) = compiled {
				state.stylesheet = stylesheet;
				state.scopes = scopes;
				state.last_scan = scan;
			}
			if let (Some(old), Some(root_id)) = (prev.as_ref(), state.root) {
				if let Some(patch) = diff_node(old, &next) {
					let new_root = state.apply_patch(root_id, patch, None, Some(&next));
					state.root = Some(new_root);
				}
			} else {
				let root_id = state.create_vnode(&next, None);

				state.root = Some(root_id);
			}
			*prev = Some(next);
			flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.commit");
			state.take_effect_work()
		};

		self.flush_effects(work);
	}

	fn commit_hydrated(
		&self,
		prev: &mut Option<VNode>,
		hydrated: &mut bool,
		shared: &Arc<MemorySharedContext>,
		next: VNode,
	) {
		if *hydrated {
			self.commit_vnode(prev, next, None);

			return;
		}

		let work = {
			let mut state = self.inner.lock();
			state.stats.commits += 1;
			*hydrated = true;
			let root_id = match state.root {
				Some(existing_root) => state.hydrate_node(existing_root, &next, None),
				None => state.create_vnode(&next, None),
			};

			state.root = Some(root_id);
			shared.set_is_hydrating(false);
			flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.hydrate");
			*prev = Some(next);
			state.take_effect_work()
		};
		self.flush_effects(work);
	}

	/// Mounts a reactive [`VNode`] view closure and patches this DOM whenever
	/// any tracked `leptoskit_reactive` signal changes.
	#[must_use]
	pub fn mount(&self, view: impl Fn() -> VNode + Send + Sync + 'static) -> MountedHandle {
		let owner = Owner::new_root(None);
		let dom = self.clone();
		owner.with(move || {
			dom.register_binding_cleanup();
			let prev: Arc<Mutex<Option<VNode>>> = Arc::new(Mutex::new(None));
			RenderEffect::new(move |_| {
				let next = view();
				let mut prev_guard = prev.lock();
				dom.commit_vnode(&mut prev_guard, next, None);
			});
		});
		MountedHandle::new(owner)
	}

	/// Mounts a reactive [`Element`] screen closure with [`ScreenState`]
	/// (`remember` support), per-region reactive updates, and stylesheet updates.
	#[must_use]
	pub fn mount_element(
		&self,
		view: impl Fn() -> Element + Send + Sync + 'static,
	) -> MountedHandle {
		let owner = Owner::new_root(None);
		let dom = self.clone();
		owner.with(move || {
			dom.register_binding_cleanup();
			let screen_state = ScreenState::new();
			screen_state.provide();
			let prev: Arc<Mutex<Option<VNode>>> = Arc::new(Mutex::new(None));
			RenderEffect::new(move |_| {
				let element =
					leptoskit_native::reactive::defer_regions_scope(|| screen_state.build(&view));
				let ScopedTree {
					mut root,
					sheets,
					scan,
					..
				} = compile_scoped_reactive(element, None, None);
				let (root_scope, stylesheet) = assemble_stylesheet(&sheets);
				mark_root(&mut root, root_scope);
				let scopes: ScopeSet = sheets.into_keys().collect();
				let mut prev_guard = prev.lock();
				dom.commit_vnode(&mut prev_guard, root, Some((stylesheet, scopes, scan)));
			});
		});
		MountedHandle::new(owner)
	}

	/// Hydrates the currently seeded DOM in a single pass against `view`,
	/// seeding the root reactive [`Owner`] with a [`MemorySharedContext`]
	/// parsed from `hydration_payload_json`.
	#[must_use]
	pub fn hydrate(
		&self,
		hydration_payload_json: Option<&str>,
		view: impl Fn() -> VNode + Send + Sync + 'static,
	) -> MountedHandle {
		let initial_data = hydration_payload_json
			.map(parse_hydration_payload)
			.unwrap_or_default();
		let shared = MemorySharedContext::new_hydrate(initial_data);
		let owner = Owner::new_root(Some(shared.clone()));
		let dom = self.clone();
		owner.with(move || {
			dom.register_binding_cleanup();
			let prev: Arc<Mutex<Option<VNode>>> = Arc::new(Mutex::new(None));
			let hydrated = Arc::new(Mutex::new(false));
			RenderEffect::new(move |_| {
				let next = view();
				let mut prev_guard = prev.lock();
				let mut hydrated_guard = hydrated.lock();
				dom.commit_hydrated(&mut prev_guard, &mut hydrated_guard, &shared, next);
			});
		});
		MountedHandle::new(owner)
	}

	/// Returns the root [`DomNodeId`], if mounted.
	#[must_use]
	pub fn root_id(&self) -> Option<DomNodeId> {
		self.inner.lock().root
	}

	/// Returns current mutation and hydration counters.
	#[must_use]
	pub fn stats(&self) -> DomStats {
		self.inner.lock().stats
	}

	/// Returns the latest compiled scoped stylesheet.
	#[must_use]
	pub fn stylesheet(&self) -> String {
		self.inner.lock().stylesheet.clone()
	}

	/// Returns the latest compiled [`TreeScan`] post-commit flags.
	#[must_use]
	pub fn last_scan(&self) -> TreeScan {
		self.inner.lock().last_scan
	}

	/// Serializes the current DOM tree to HTML.
	#[must_use]
	pub fn to_html(&self) -> String {
		let state = self.inner.lock();
		let mut out = String::new();

		if let Some(root) = state.root {
			state.write_html(root, &mut out);
		}

		out
	}

	/// Finds the first live element carrying `data-testid == test_id`.
	#[must_use]
	pub fn find_by_testid(&self, test_id: &str) -> Option<DomNodeId> {
		self.find_by_attr("data-testid", test_id)
	}

	/// Finds the first live element whose attribute `attr` equals `value`.
	#[must_use]
	pub fn find_by_attr(&self, attr: &str, value: &str) -> Option<DomNodeId> {
		let state = self.inner.lock();

		for (idx, entry) in state.entries.iter().enumerate() {
			if let Some(MemNode::Element(el)) = &entry.node
				&& el
					.attrs
					.iter()
					.any(|(k, v)| k.as_ref() == attr && v.as_deref() == Some(value))
			{
				return Some(DomNodeId(idx));
			}
		}

		None
	}

	/// Returns all live element node ids matching `tag`.
	#[must_use]
	pub fn find_by_tag(&self, tag: &str) -> Vec<DomNodeId> {
		let state = self.inner.lock();
		state
			.entries
			.iter()
			.enumerate()
			.filter_map(|(idx, entry)| {
				if let Some(MemNode::Element(el)) = &entry.node
					&& el.tag.as_ref() == tag
				{
					Some(DomNodeId(idx))
				} else {
					None
				}
			})
			.collect()
	}

	/// Returns the live children of element `id`.
	#[must_use]
	pub fn children_of(&self, id: DomNodeId) -> Vec<DomNodeId> {
		let state = self.inner.lock();

		match state.entries.get(id.0).and_then(|e| e.node.as_ref()) {
			Some(MemNode::Element(el)) => el.children.clone(),
			Some(MemNode::Fragment(c) | MemNode::Island { children: c, .. }) => c.clone(),
			_ => Vec::new(),
		}
	}

	/// Reads an attribute on node `id`.
	#[must_use]
	pub fn node_attr(&self, id: DomNodeId, name: &str) -> Option<String> {
		let state = self.inner.lock();

		if let Some(MemNode::Element(el)) = state.entries.get(id.0).and_then(|e| e.node.as_ref()) {
			return el
				.attrs
				.iter()
				.find(|(k, _)| k.as_ref() == name)
				.map(|(_, v)| v.clone().unwrap_or_default());
		}

		None
	}

	/// Reads a live DOM property (e.g. `"value"`, `"checked"`) on node `id`.
	#[must_use]
	pub fn node_prop(&self, id: DomNodeId, name: &str) -> Option<String> {
		let state = self.inner.lock();

		if let Some(MemNode::Element(el)) = state.entries.get(id.0).and_then(|e| e.node.as_ref()) {
			return el
				.props
				.iter()
				.find(|(k, _)| k.as_ref() == name)
				.map(|(_, v)| v.clone());
		}

		None
	}

	/// Dispatches a press/click event at `target`, bubbling up ancestors until
	/// a handler returns [`EventOutcome::Handled`]. Disabled nodes are ignored.
	pub fn dispatch_click(&self, target: DomNodeId) -> EventOutcome {
		let chain: Vec<Handlers> = {
			let state = self.inner.lock();
			if !state.is_interactive(Some(target)) {
				return EventOutcome::Unhandled;
			}

			let mut chain = Vec::new();
			let mut cursor = Some(target);
			while let Some(id) = cursor {
				if let Some(MemNode::Element(el)) = &state.entries[id.0].node
					&& let Some(handlers) = &el.handlers
				{
					chain.push(Arc::clone(handlers));
				}
				cursor = state.entries[id.0].parent;
			}

			chain
		};

		flight_recorder::breadcrumb(FlightEventKind::Action, "dom.click");

		for handlers in chain {
			let mut outcome = EventOutcome::Unhandled;

			for entry in handlers.iter() {
				if entry.event.matches(&NativeEvent::Press)
					&& (entry.handler)(&NativeEvent::Press) == EventOutcome::Handled
				{
					outcome = EventOutcome::Handled;
				}
			}

			if outcome == EventOutcome::Handled {
				return EventOutcome::Handled;
			}
		}

		EventOutcome::Unhandled
	}

	/// Dispatches a controlled text input proposal (`NativeEvent::Change`) on
	/// `target` and restores the committed `data-lk-value` if the app rejects
	/// or modifies the proposal.
	pub fn dispatch_input(&self, target: DomNodeId, proposed: &str) -> EventOutcome {
		let chain: Vec<Handlers> = {
			let mut state = self.inner.lock();
			if !state.is_interactive(Some(target)) {
				return EventOutcome::Unhandled;
			}
			if let Some(MemNode::Element(el)) = &mut state.entries[target.0].node {
				// Simulate browser mutating live `.value` before firing `input`.
				if let Some(existing) = el.props.iter_mut().find(|(k, _)| k.as_ref() == "value") {
					proposed.clone_into(&mut existing.1);
				} else {
					el.props.push((Cow::Borrowed("value"), proposed.to_owned()));
				}

				el.control_chain.clone()
			} else {
				return EventOutcome::Unhandled;
			}
		};

		flight_recorder::breadcrumb(FlightEventKind::Action, "dom.input");
		let native = NativeEvent::Change {
			value: proposed.to_owned(),
		};
		let mut outcome = EventOutcome::Unhandled;

		for handlers in chain.iter().rev() {
			for entry in handlers.iter() {
				if entry.event.matches(&native) && (entry.handler)(&native) == EventOutcome::Handled
				{
					outcome = EventOutcome::Handled;
				}
			}

			if outcome == EventOutcome::Handled {
				break;
			}
		}

		// Controlled restoration: snap live `value` back to committed `data-lk-value`.
		let mut state = self.inner.lock();

		if let Some(MemNode::Element(el)) = &mut state.entries[target.0].node
			&& let Some(committed) = el
				.attrs
				.iter()
				.find(|(k, _)| k.as_ref() == "data-lk-value")
				.and_then(|(_, v)| v.clone())
			&& let Some(existing) = el.props.iter_mut().find(|(k, _)| k.as_ref() == "value")
		{
			existing.1 = committed;
		}
		outcome
	}

	/// Dispatches a controlled toggle proposal (`NativeEvent::Toggle`) on a
	/// checkbox, switch, or radio input and restores `checked` to committed
	/// `data-lk-checked`.
	pub fn dispatch_toggle(&self, target: DomNodeId, checked: bool) -> EventOutcome {
		let chain: Vec<Handlers> = {
			let mut state = self.inner.lock();
			if !state.is_interactive(Some(target)) {
				return EventOutcome::Unhandled;
			}
			if let Some(MemNode::Element(el)) = &mut state.entries[target.0].node {
				let proposed = if checked { "true" } else { "false" }.to_owned();

				if let Some(existing) = el.props.iter_mut().find(|(k, _)| k.as_ref() == "checked") {
					existing.1 = proposed;
				} else {
					el.props.push((Cow::Borrowed("checked"), proposed));
				}

				el.control_chain.clone()
			} else {
				return EventOutcome::Unhandled;
			}
		};

		flight_recorder::breadcrumb(FlightEventKind::Action, "dom.toggle");
		let native = NativeEvent::Toggle { checked };
		let mut outcome = EventOutcome::Unhandled;

		for handlers in chain.iter().rev() {
			for entry in handlers.iter() {
				if entry.event.matches(&native) && (entry.handler)(&native) == EventOutcome::Handled
				{
					outcome = EventOutcome::Handled;
				}
			}

			if outcome == EventOutcome::Handled {
				break;
			}
		}

		let mut state = self.inner.lock();

		if let Some(MemNode::Element(el)) = &mut state.entries[target.0].node
			&& let Some(committed) = el
				.attrs
				.iter()
				.find(|(k, _)| k.as_ref() == "data-lk-checked")
				.and_then(|(_, v)| v.clone())
			&& let Some(existing) = el.props.iter_mut().find(|(k, _)| k.as_ref() == "checked")
		{
			existing.1 = committed;
		}
		outcome
	}

	/// Dispatches a dismiss request (`NativeEvent::Dismiss`) on a `Modal` or
	/// `Popover` target.
	pub fn dispatch_dismiss(&self, target: DomNodeId) -> EventOutcome {
		let handlers: Option<Handlers> = {
			let state = self.inner.lock();
			if let Some(MemNode::Element(el)) = &state.entries[target.0].node {
				el.handlers
					.clone()
					.or_else(|| el.control_chain.last().cloned())
			} else {
				return EventOutcome::Unhandled;
			}
		};

		let Some(handlers) = handlers else {
			return EventOutcome::Unhandled;
		};
		flight_recorder::breadcrumb(FlightEventKind::Action, "dom.dismiss");
		let mut outcome = EventOutcome::Unhandled;

		for entry in handlers.iter() {
			if entry.event.matches(&NativeEvent::Dismiss)
				&& (entry.handler)(&NativeEvent::Dismiss) == EventOutcome::Handled
			{
				outcome = EventOutcome::Handled;
			}
		}

		outcome
	}

	/// Dispatches a form submission (`NativeEvent::Submit`) at `target`.
	pub fn dispatch_submit(&self, target: DomNodeId) -> EventOutcome {
		let handlers: Option<Handlers> = {
			let state = self.inner.lock();
			if !state.is_interactive(Some(target)) {
				return EventOutcome::Unhandled;
			}
			if let Some(MemNode::Element(el)) = &state.entries[target.0].node {
				el.handlers.clone()
			} else {
				return EventOutcome::Unhandled;
			}
		};

		let Some(handlers) = handlers else {
			return EventOutcome::Unhandled;
		};
		flight_recorder::breadcrumb(FlightEventKind::Action, "dom.submit");
		let native = NativeEvent::Submit {
			value: String::new(),
		};
		let mut outcome = EventOutcome::Unhandled;

		for entry in handlers.iter() {
			if entry.event.matches(&native) && (entry.handler)(&native) == EventOutcome::Handled {
				outcome = EventOutcome::Handled;
			}
		}

		outcome
	}

	/// Dispatches any [`NativeEvent`] at `target`, bubbling through interactive
	/// ancestors for bubbling events (`Press`, `Key`, `Pointer`, `Wheel`,
	/// `ContextMenu`, …) and staying on `target` alone for non-bubbling events
	/// (`Dismiss`, `Hover`, `Layout`, `Gesture`).
	pub fn dispatch_event(&self, target: DomNodeId, event: &NativeEvent) -> EventOutcome {
		let target_only = matches!(
			event,
			NativeEvent::Dismiss
				| NativeEvent::Hover { .. }
				| NativeEvent::Layout(_)
				| NativeEvent::Gesture(_)
		);
		let chain: Vec<Handlers> = {
			let state = self.inner.lock();
			if !state.is_interactive(Some(target)) {
				return EventOutcome::Unhandled;
			}

			let mut out = Vec::new();
			let mut cur = Some(target);
			while let Some(id) = cur {
				let entry = &state.entries[id.0];

				if let Some(MemNode::Element(el)) = &entry.node
					&& let Some(h) = &el.handlers
				{
					out.push(Arc::clone(h));
				}

				if target_only {
					break;
				}

				cur = entry.parent;
			}

			out
		};

		for handlers in chain {
			let mut handled = false;

			for entry in handlers.iter() {
				if entry.event.matches(event) && (entry.handler)(event) == EventOutcome::Handled {
					handled = true;
				}
			}

			if handled {
				return EventOutcome::Handled;
			}
		}

		EventOutcome::Unhandled
	}
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
fn set_mem_attr(
	attrs: &mut Vec<(Cow<'static, str>, Option<String>)>,
	name: &'static str,
	value: Option<String>,
) -> bool {
	if let Some(existing) = attrs.iter_mut().find(|(k, _)| k.as_ref() == name) {
		if existing.1 == value {
			return false;
		}

		existing.1 = value;

		return true;
	}

	attrs.push((Cow::Borrowed(name), value));
	true
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
fn remove_mem_attr(
	attrs: &mut Vec<(Cow<'static, str>, Option<String>)>,
	name: &'static str,
) -> bool {
	let before = attrs.len();
	attrs.retain(|(k, _)| k.as_ref() != name);
	attrs.len() != before
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
fn set_mem_prop(
	props: &mut Vec<(Cow<'static, str>, String)>,
	name: &'static str,
	value: String,
) -> bool {
	if let Some(existing) = props.iter_mut().find(|(k, _)| k.as_ref() == name) {
		if existing.1 == value {
			return false;
		}

		existing.1 = value;

		return true;
	}

	props.push((Cow::Borrowed(name), value));
	true
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
fn set_mem_style_prop(
	attrs: &mut Vec<(Cow<'static, str>, Option<String>)>,
	prop: &str,
	value: Option<&str>,
) -> bool {
	let existing = attrs
		.iter()
		.find(|(k, _)| k.as_ref() == "style")
		.and_then(|(_, v)| v.as_deref())
		.unwrap_or("");
	let mut entries: Vec<(&str, &str)> = existing
		.split(';')
		.filter_map(|decl| {
			let (k, v) = decl.split_once(':')?;
			let k = k.trim();
			let v = v.trim();
			(!k.is_empty()).then_some((k, v))
		})
		.collect();
	entries.retain(|(k, _)| !k.eq_ignore_ascii_case(prop));

	if let Some(val) = value {
		entries.push((prop, val));
	}

	if entries.is_empty() {
		return remove_mem_attr(attrs, "style");
	}

	let mut next = String::new();

	for (idx, (k, v)) in entries.iter().enumerate() {
		if idx > 0 {
			next.push(';');
		}

		next.push_str(k);
		next.push(':');
		next.push_str(v);
	}

	set_mem_attr(attrs, "style", Some(next))
}

#[cfg(any(
	test,
	not(target_arch = "wasm32"),
	feature = "memory-dom",
	all(target_arch = "wasm32", feature = "csr")
))]
fn is_disabled_capable_tag(tag: &str) -> bool {
	matches!(tag, "button" | "input" | "select" | "textarea" | "fieldset")
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
fn install_memory_binding_effects(dom: &MemoryDom, id: DomNodeId, bindings: &Bindings) {
	install_memory_content_bindings(dom, id, bindings);
	install_memory_control_bindings(dom, id, bindings);
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
fn install_memory_content_bindings(dom: &MemoryDom, id: DomNodeId, bindings: &Bindings) {
	if let Some(binding) = bindings.text.clone() {
		let dom = dom.clone();
		RenderEffect::new(move |first: Option<()>| {
			let next = binding.read();
			if first.is_none() {
				return;
			}

			let mut state = dom.inner.lock();
			let text_child = match state.entries.get(id.0).and_then(|e| e.node.as_ref()) {
				Some(MemNode::Element(el)) => el
					.children
					.iter()
					.copied()
					.find(|&cid| matches!(state.entries[cid.0].node, Some(MemNode::Text(_)))),
				_ => return,
			};
			if let Some(cid) = text_child {
				if let Some(MemNode::Text(current)) = &mut state.entries[cid.0].node
					&& *current != next
				{
					*current = next;
					state.stats.text_updates += 1;
				}
			} else if !next.is_empty() {
				let cid = state.alloc(MemNode::Text(next), Some(id));
				if let Some(MemNode::Element(el)) = &mut state.entries[id.0].node {
					el.children.insert(0, cid);
					state.stats.text_updates += 1;
				}
			}
		});
	}

	if let Some(binding) = bindings.background.clone() {
		let dom = dom.clone();
		RenderEffect::new(move |first: Option<()>| {
			let css = color_css(binding.read());
			if first.is_none() {
				return;
			}

			let mut state = dom.inner.lock();
			if let Some(MemNode::Element(el)) =
				state.entries.get_mut(id.0).and_then(|e| e.node.as_mut())
				&& set_mem_style_prop(&mut el.attrs, "background-color", Some(&css))
			{
				state.stats.attr_updates += 1;
			}
		});
	}

	if let Some(binding) = bindings.color.clone() {
		let dom = dom.clone();

		RenderEffect::new(move |first: Option<()>| {
			let css = color_css(binding.read());
			if first.is_none() {
				return;
			}

			let mut state = dom.inner.lock();
			if let Some(MemNode::Element(el)) =
				state.entries.get_mut(id.0).and_then(|e| e.node.as_mut())
				&& set_mem_style_prop(&mut el.attrs, "color", Some(&css))
			{
				state.stats.attr_updates += 1;
			}
		});
	}

	if let Some(binding) = bindings.opacity.clone() {
		let dom = dom.clone();
		RenderEffect::new(move |first: Option<()>| {
			let opacity = binding.read();
			if first.is_none() {
				return;
			}
			let clamped = if opacity.is_finite() {
				opacity.clamp(0.0, 1.0)
			} else {
				1.0
			};

			let formatted = format!("{clamped}");
			let mut state = dom.inner.lock();
			if let Some(MemNode::Element(el)) =
				state.entries.get_mut(id.0).and_then(|e| e.node.as_mut())
				&& set_mem_style_prop(&mut el.attrs, "opacity", Some(&formatted))
			{
				state.stats.attr_updates += 1;
			}
		});
	}
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
fn install_memory_control_bindings(dom: &MemoryDom, id: DomNodeId, bindings: &Bindings) {
	if let Some(binding) = bindings.value.clone() {
		let dom = dom.clone();
		RenderEffect::new(move |_| {
			let next = binding.read();
			let mut state = dom.inner.lock();
			if let Some(MemNode::Element(el)) =
				state.entries.get_mut(id.0).and_then(|e| e.node.as_mut())
			{
				let mut changed = set_mem_prop(&mut el.props, "value", next.clone());
				changed |= set_mem_attr(&mut el.attrs, "data-lk-value", Some(next.clone()));
				if el.tag.as_ref() == "input" {
					changed |= set_mem_attr(&mut el.attrs, "value", Some(next));
				}
				if changed {
					state.stats.attr_updates += 1;
				}
			}
		});
	}

	if let Some(binding) = bindings.checked.clone() {
		let dom = dom.clone();
		RenderEffect::new(move |_| {
			let next = binding.read();
			let mut state = dom.inner.lock();
			if let Some(MemNode::Element(el)) =
				state.entries.get_mut(id.0).and_then(|e| e.node.as_mut())
			{
				let text = if next { "true" } else { "false" };
				let mut changed = set_mem_prop(&mut el.props, "checked", text.to_owned());
				if el.tag.as_ref() == "input" {
					changed |= if next {
						set_mem_attr(&mut el.attrs, "checked", None)
					} else {
						remove_mem_attr(&mut el.attrs, "checked")
					};
				}
				if el.attrs.iter().any(|(k, _)| k.as_ref() == "aria-checked") {
					changed |= set_mem_attr(&mut el.attrs, "aria-checked", Some(text.to_owned()));
				}
				if changed {
					state.stats.attr_updates += 1;
				}
			}
		});
	}

	if let Some(binding) = bindings.enabled.clone() {
		let dom = dom.clone();

		RenderEffect::new(move |_| {
			let enabled = binding.read();
			let mut state = dom.inner.lock();
			if let Some(MemNode::Element(el)) =
				state.entries.get_mut(id.0).and_then(|e| e.node.as_mut())
			{
				let mut changed = if enabled {
					remove_mem_attr(&mut el.attrs, "aria-disabled")
				} else {
					set_mem_attr(&mut el.attrs, "aria-disabled", Some("true".to_owned()))
				};
				if is_disabled_capable_tag(&el.tag) {
					changed |= if enabled {
						remove_mem_attr(&mut el.attrs, "disabled")
					} else {
						set_mem_attr(&mut el.attrs, "disabled", None)
					};
				}
				if changed {
					state.stats.attr_updates += 1;
				}
			}
		});
	}

	if let Some(binding) = bindings.hidden.clone() {
		let dom = dom.clone();
		RenderEffect::new(move |first: Option<()>| {
			let hidden = binding.read();
			if first.is_none() {
				return;
			}

			let mut state = dom.inner.lock();
			if let Some(MemNode::Element(el)) =
				state.entries.get_mut(id.0).and_then(|e| e.node.as_mut())
			{
				let mut changed = if hidden {
					set_mem_attr(&mut el.attrs, "aria-hidden", Some("true".to_owned()))
				} else {
					remove_mem_attr(&mut el.attrs, "aria-hidden")
				};

				changed |= set_mem_style_prop(&mut el.attrs, "display", hidden.then_some("none"));
				if changed {
					state.stats.attr_updates += 1;
				}
			}
		});
	}
}

// ===========================================================================
// Browser web_sys DOM renderer (wasm32 + csr/hydrate)
// ===========================================================================

#[cfg(all(target_arch = "wasm32", feature = "csr"))]
mod browser {
	use std::borrow::Cow;
	use std::cell::RefCell;
	use std::collections::BTreeMap;
	use std::collections::HashMap;
	use std::hash::BuildHasherDefault;
	use std::rc::Rc;

	use leptoskit_native::Element;
	use leptoskit_native::EventOutcome;
	use leptoskit_native::NativeEvent;
	use leptoskit_native::NativeEventSlot;
	use leptoskit_native::NativeKind;
	use leptoskit_native::SliderState;
	use leptoskit_native::caret_in_new_text;
	use leptoskit_native::memo;
	use leptoskit_native::reactive::Bindings;
	use leptoskit_native::remember::ScreenState;
	use leptoskit_reactive::MemorySharedContext;
	use leptoskit_reactive::Owner;
	use leptoskit_reactive::RenderEffect;
	use leptoskit_reactive::SharedContext as _;
	use leptoskit_reactive::flight_recorder;
	use leptoskit_reactive::flight_recorder::FlightEventKind;
	use leptoskit_reactive::on_cleanup;
	use send_wrapper::SendWrapper;
	use wasm_bindgen::JsCast as _;
	use wasm_bindgen::closure::Closure;

	use super::MountedHandle;
	use super::is_disabled_capable_tag;
	use super::keyed_stationary_mask;
	use super::parse_hydration_payload;
	use crate::adopt::RootStyles;
	use crate::post_commit;
	use crate::ssr::HYDRATION_SCRIPT_ID;
	use crate::styles::KeyHasher;
	use crate::styles::color_css;
	use crate::vdom::Handlers;
	use crate::vdom::KeptNodes;
	use crate::vdom::ScopedTree;
	use crate::vdom::TreeScan;
	use crate::vdom::VNode;
	use crate::vdom::VRegion;
	use crate::vdom::compile_html_scoped;
	use crate::vdom::compile_region_children;
	use crate::vdom::compile_scoped_reactive;
	use crate::vdom::mark_native_roots;
	use crate::vdom::mark_root;
	use crate::vdom::same_bindings;
	use crate::vdom::same_handler_chain;
	use crate::vdom::same_handlers;
	use crate::vdom::same_memo;
	use crate::vdom::same_scroll_chain;

	type SharedStyles = Rc<RefCell<RootStyles>>;

	mod fast_dom {
		use wasm_bindgen::prelude::wasm_bindgen;

		#[wasm_bindgen(inline_js = r#"
let d, s;
export function mk(p, k, c, t) {
	const e = (k
		? (s || (s = document.createElement("span"), s.setAttribute("data-lk-style", ""), s))
		: (d || (d = document.createElement("div"), d.setAttribute("data-lk-style", ""), d))
	).cloneNode(false);
	if (c) e.className = c;
	if (t !== undefined) e.textContent = t;
	if (p) p.appendChild(e);
	return e;
}
export function ap(p, c) { p.appendChild(c); }
export function rm(p, c) { p.removeChild(c); }
export function ib(p, c, b) { p.insertBefore(c, b || null); }
export function rc(p, n, o) { p.replaceChild(n, o); }
"#)]
		extern "C" {
			pub(super) fn mk(
				parent: Option<&web_sys::Node>,
				tag_kind: u8,
				cls: &str,
				text: Option<&str>,
			) -> web_sys::Element;
			pub(super) fn ap(parent: &web_sys::Node, child: &web_sys::Node);
			pub(super) fn rm(parent: &web_sys::Node, child: &web_sys::Node);
			pub(super) fn ib(
				parent: &web_sys::Node,
				child: &web_sys::Node,
				before: Option<&web_sys::Node>,
			);
			pub(super) fn rc(parent: &web_sys::Node, next: &web_sys::Node, old: &web_sys::Node);
		}
	}

	#[inline]
	fn styled_tag_kind(tag: &str) -> Option<u8> {
		match tag {
			"div" => Some(0),
			"span" => Some(1),
			_ => None,
		}
	}

	struct ListenerHandle {
		target: web_sys::EventTarget,
		event_type: &'static str,
		closure: Closure<dyn FnMut(web_sys::Event)>,
	}

	impl Drop for ListenerHandle {
		fn drop(&mut self) {
			let _ = self.target.remove_event_listener_with_callback(
				self.event_type,
				self.closure.as_ref().unchecked_ref(),
			);
		}
	}

	struct RegionState {
		vnodes: Vec<VNode>,
		children: Vec<BrowserNode>,
	}

	struct RegionSlot {
		#[expect(
			dead_code,
			reason = "owning handle drops the region RenderEffect when replaced or unmounted"
		)]
		owner: Owner,
		state: Rc<RefCell<RegionState>>,
	}

	struct BrowserNode {
		dom: web_sys::Node,
		listeners: Listeners,
		children: Vec<BrowserNode>,
		inline_text: bool,
		inline_text_node: Option<web_sys::Text>,
		binding_owner: Option<Owner>,
		region_slot: Option<RegionSlot>,
	}

	impl BrowserNode {
		fn leaf(dom: web_sys::Node) -> Self {
			Self {
				dom,
				listeners: Listeners::default(),
				children: Vec::new(),
				inline_text: false,
				inline_text_node: None,
				binding_owner: None,
				region_slot: None,
			}
		}
	}

	fn document() -> web_sys::Document {
		web_sys::window()
			.expect("browser window")
			.document()
			.expect("browser document")
	}

	fn read_hydration_payload(doc: &web_sys::Document) -> HashMap<u64, String> {
		doc.get_element_by_id(HYDRATION_SCRIPT_ID)
			.and_then(|el| el.text_content())
			.map(|json| parse_hydration_payload(&json))
			.unwrap_or_default()
	}

	/// Appends or updates a dedicated `<style data-lk-island-styles="...">` tag
	/// for a hydrated island's compiled stylesheet.
	pub(crate) fn sync_island_stylesheet(name: &str, css: &str) {
		if css.is_empty() {
			return;
		}

		let doc = document();
		let selector = format!("style[data-lk-island-styles=\"{name}\"]");

		if let Ok(Some(existing)) = doc.query_selector(&selector) {
			if existing.text_content().as_deref() != Some(css) {
				existing.set_text_content(Some(css));
			}

			return;
		}

		if let Some(head) = doc.head()
			&& let Ok(style_el) = doc.create_element("style")
		{
			let _ = style_el.set_attribute("data-lk-island-styles", name);
			style_el.set_text_content(Some(css));
			let _ = head.append_child(&style_el);
		}
	}

	fn set_browser_style_prop(el: &web_sys::Element, name: &str, value: Option<&str>) {
		if let Some(html) = el.dyn_ref::<web_sys::HtmlElement>() {
			let style = html.style();

			match value {
				Some(val) => {
					let _ = style.set_property(name, val);
				}
				None => {
					let _ = style.remove_property(name);
				}
			}
		}
	}

	fn attach_browser_bindings(
		doc: &web_sys::Document,
		el: &web_sys::Element,
		bindings: Option<&Bindings>,
	) -> Option<Owner> {
		let bindings = bindings?;

		if bindings.is_empty() {
			return None;
		}

		let owner = Owner::new();
		owner.with(|| {
			install_browser_content_bindings(doc, el, bindings);
			install_browser_control_bindings(el, bindings);
		});
		Some(owner)
	}

	fn set_browser_text_cached(
		doc: &web_sys::Document,
		el: &web_sys::Element,
		cached: &RefCell<Option<web_sys::Text>>,
		next: &str,
	) {
		if let Some(text_node) = cached.borrow().as_ref()
			&& text_node.parent_node().as_deref() == Some(el.as_ref())
		{
			if text_node.data() != next {
				text_node.set_data(next);
			}

			return;
		}

		if let Some(first) = el.first_child()
			&& first.node_type() == web_sys::Node::TEXT_NODE
			&& let Ok(text_node) = first.dyn_into::<web_sys::Text>()
		{
			if text_node.data() != next {
				text_node.set_data(next);
			}
			*cached.borrow_mut() = Some(text_node);

			return;
		}

		let children = el.child_nodes();

		for i in 0..children.length() {
			if let Some(child) = children.item(i)
				&& child.node_type() == web_sys::Node::TEXT_NODE
				&& let Ok(text_node) = child.dyn_into::<web_sys::Text>()
			{
				if text_node.data() != next {
					text_node.set_data(next);
				}
				*cached.borrow_mut() = Some(text_node);

				return;
			}
		}

		if !next.is_empty() {
			let node = doc.create_text_node(next);
			let _ = el.insert_before(&node, el.first_child().as_ref());
			*cached.borrow_mut() = Some(node);
		}
	}

	fn set_browser_enabled(el: &web_sys::Element, enabled: bool) {
		if enabled {
			let _ = el.remove_attribute("aria-disabled");
		} else {
			let _ = el.set_attribute("aria-disabled", "true");
		}

		let tag = el.tag_name().to_ascii_lowercase();

		if !is_disabled_capable_tag(&tag) {
			return;
		}

		if enabled {
			let _ = el.remove_attribute("disabled");
		} else {
			let _ = el.set_attribute("disabled", "");
		}
	}

	fn install_browser_content_bindings(
		doc: &web_sys::Document,
		el: &web_sys::Element,
		bindings: &Bindings,
	) {
		if let Some(binding) = bindings.text.clone() {
			let doc = SendWrapper::new(doc.clone());
			let el = SendWrapper::new(el.clone());
			let cached: SendWrapper<RefCell<Option<web_sys::Text>>> =
				SendWrapper::new(RefCell::new(None));
			RenderEffect::new(move |first: Option<()>| {
				let next = binding.read();
				if first.is_some() {
					set_browser_text_cached(&doc, &el, &cached, &next);
				}
			});
		}

		if let Some(binding) = bindings.background.clone() {
			let el = SendWrapper::new(el.clone());
			RenderEffect::new(move |first: Option<()>| {
				let css = color_css(binding.read());
				if first.is_some() {
					set_browser_style_prop(&el, "background-color", Some(&css));
				}
			});
		}

		if let Some(binding) = bindings.color.clone() {
			let el = SendWrapper::new(el.clone());
			RenderEffect::new(move |first: Option<()>| {
				let css = color_css(binding.read());
				if first.is_some() {
					set_browser_style_prop(&el, "color", Some(&css));
				}
			});
		}

		if let Some(binding) = bindings.opacity.clone() {
			let el = SendWrapper::new(el.clone());
			RenderEffect::new(move |first: Option<()>| {
				let opacity = binding.read();
				if first.is_some() {
					let clamped = if opacity.is_finite() {
						opacity.clamp(0.0, 1.0)
					} else {
						1.0
					};

					let formatted = format!("{clamped}");
					set_browser_style_prop(&el, "opacity", Some(&formatted));
				}
			});
		}
	}

	fn install_browser_control_bindings(el: &web_sys::Element, bindings: &Bindings) {
		if let Some(binding) = bindings.value.clone() {
			let el = SendWrapper::new(el.clone());
			RenderEffect::new(move |first: Option<()>| {
				let next = binding.read();
				if first.is_some() {
					let _ = el.set_attribute("data-lk-value", &next);
					sync_element_props(&el, &[(Cow::Borrowed("value"), next)]);
				}
			});
		}

		if let Some(binding) = bindings.checked.clone() {
			let el = SendWrapper::new(el.clone());
			RenderEffect::new(move |first: Option<()>| {
				let checked = binding.read();
				if first.is_some() {
					let text = if checked { "true" } else { "false" };
					if el.has_attribute("aria-checked") {
						let _ = el.set_attribute("aria-checked", text);
					}

					sync_element_props(&el, &[(Cow::Borrowed("checked"), text.to_owned())]);
				}
			});
		}

		if let Some(binding) = bindings.enabled.clone() {
			let el = SendWrapper::new(el.clone());

			RenderEffect::new(move |first: Option<()>| {
				let enabled = binding.read();
				if first.is_some() {
					set_browser_enabled(&el, enabled);
				}
			});
		}

		if let Some(binding) = bindings.hidden.clone() {
			let el = SendWrapper::new(el.clone());
			RenderEffect::new(move |first: Option<()>| {
				let hidden = binding.read();
				if first.is_some() {
					if hidden {
						let _ = el.set_attribute("aria-hidden", "true");
					} else {
						let _ = el.remove_attribute("aria-hidden");
					}

					set_browser_style_prop(&el, "display", hidden.then_some("none"));
				}
			});
		}
	}

	fn attach_browser_region<const HYDRATE: bool>(
		doc: &web_sys::Document,
		el: &web_sys::Element,
		vregion: &VRegion,
		styles: Option<&SharedStyles>,
		initial_state: Option<Rc<RefCell<RegionState>>>,
	) -> RegionSlot {
		let state = initial_state.unwrap_or_else(|| {
			Rc::new(RefCell::new(RegionState {
				vnodes: Vec::new(),
				children: Vec::new(),
			}))
		});
		let owner = Owner::new();
		let effect_state = SendWrapper::new(Rc::clone(&state));
		let doc = SendWrapper::new(doc.clone());
		let el = SendWrapper::new(el.clone());
		let styles = styles.map(|s| SendWrapper::new(Rc::clone(s)));
		let vregion = vregion.clone();

		owner.with(move || {
			RenderEffect::new(move |first: Option<()>| {
				let items =
					leptoskit_native::reactive::defer_regions_scope(|| vregion.region.render());
				let (next_vnodes, sheets, scan) = match styles.as_deref() {
					Some(shared) => {
						let guard = shared.borrow();
						compile_region_children(items, &vregion, guard.known())
					}
					None => compile_region_children(items, &vregion, None),
				};
				if !sheets.is_empty()
					&& let Some(shared) = styles.as_deref()
				{
					shared.borrow_mut().adopt_extra(&doc, &sheets);
				}

				{
					let mut region_state = effect_state.borrow_mut();
					if HYDRATE && first.is_none() {
						region_state.children =
							hydrate_browser_children(&doc, &el, &next_vnodes, styles.as_deref());
						region_state.vnodes = next_vnodes;
					} else {
						let old_vnodes = std::mem::take(&mut region_state.vnodes);
						patch_browser_children(
							&doc,
							&el,
							&mut region_state.children,
							&old_vnodes,
							&next_vnodes,
							styles.as_deref(),
						);
						region_state.vnodes = next_vnodes;
					}
				}

				if scan.any() {
					post_commit::run(&el, scan);
				}
			});
		});

		RegionSlot { owner, state }
	}

	/// Compiles `element` for a root whose sheets `styles` keeps, adopting
	/// the scopes it adds and marking it with the root's first scope.
	/// Builds and compiles the screen `build` returns, keeping the memoized
	/// subtrees of `shown`, the tree on screen, that the screen still holds.
	fn scoped_root(
		doc: &web_sys::Document,
		styles: &RefCell<RootStyles>,
		shown: Option<&VNode>,
		build: impl Fn() -> Element,
	) -> (VNode, TreeScan) {
		let mut styles = styles.borrow_mut();
		styles.begin(doc);
		// A kept subtree's scopes must already be in the document, and the
		// devtools paths of a kept subtree would not follow it as it moves.
		let kept = shown
			.filter(|_| styles.keeps() && !cfg!(feature = "devtools"))
			.map(KeptNodes::collect);

		let element = match &kept {
			Some(kept) => {
				memo::keep(kept.shown());
				let element = build();
				memo::release();
				element
			}
			None => build(),
		};

		let mut tree = compile_scoped_reactive(element, styles.known(), kept.as_ref());

		if tree.stale {
			// A kept subtree no longer fits where the screen puts it.
			tree = compile_scoped_reactive(build(), styles.known(), None);
		}

		let ScopedTree {
			mut root,
			sheets,
			scan,
			keepable,
			..
		} = tree;
		styles.hold(keepable);

		styles.sync(doc, &sheets);
		mark_root(&mut root, styles.scope(&sheets));
		(root, scan)
	}

	fn set_element_attr(el: &web_sys::Element, name: &str, value: Option<&str>) {
		if name == "class" {
			el.set_class_name(value.unwrap_or(""));
		} else {
			let _ = el.set_attribute(name, value.unwrap_or(""));
		}
	}

	fn create_dom_node(
		doc: &web_sys::Document,
		vnode: &VNode,
		styles: Option<&SharedStyles>,
	) -> BrowserNode {
		create_dom_node_into(doc, vnode, None, styles)
	}

	fn plain_styled_class(ve: &crate::vdom::VElement) -> Option<(u8, &str)> {
		if ve.namespace.is_some() {
			return None;
		}

		let tag_kind = styled_tag_kind(&ve.tag)?;

		match ve.attrs.as_slice() {
			[(k0, None), (k1, Some(cls))]
				if k0.as_ref() == "data-lk-style" && k1.as_ref() == "class" =>
			{
				Some((tag_kind, cls.as_str()))
			}

			[(k0, None)] if k0.as_ref() == "data-lk-style" => Some((tag_kind, "")),
			_ => None,
		}
	}

	fn create_dom_node_into(
		doc: &web_sys::Document,
		vnode: &VNode,
		parent: Option<&web_sys::Node>,
		styles: Option<&SharedStyles>,
	) -> BrowserNode {
		match vnode {
			VNode::Text(text) => {
				let node: web_sys::Node = doc.create_text_node(text).into();
				if let Some(p) = parent {
					fast_dom::ap(p, &node);
				}

				BrowserNode::leaf(node)
			}
			VNode::RawHtml(raw) => {
				let span = doc.create_element("span").expect("create raw wrapper");
				span.set_inner_html(raw.as_str());
				let node: web_sys::Node = span.into();
				if let Some(p) = parent {
					fast_dom::ap(p, &node);
				}

				BrowserNode::leaf(node)
			}
			VNode::Fragment(children) => {
				let wrapper = doc.create_element("div").expect("create fragment wrapper");
				let _ = wrapper.set_attribute("style", "display:contents");
				let wrapper_node: web_sys::Node = wrapper.into();
				let mut child_nodes = Vec::with_capacity(children.len());
				for child in children {
					child_nodes.push(create_dom_node_into(
						doc,
						child,
						Some(&wrapper_node),
						styles,
					));
				}
				if let Some(p) = parent {
					fast_dom::ap(p, &wrapper_node);
				}

				BrowserNode {
					dom: wrapper_node,
					listeners: Listeners::default(),
					children: child_nodes,
					inline_text: false,
					inline_text_node: None,
					binding_owner: None,
					region_slot: None,
				}
			}
			VNode::Island(island) => {
				let el = doc.create_element("lk-island").expect("create lk-island");
				let _ = el.set_attribute("data-lk-island", &island.name);
				let _ = el.set_attribute("data-lk-props", &island.props_json);
				if island.lazy {
					let _ = el.set_attribute("data-lk-lazy", "true");
				}

				let el_node: web_sys::Node = el.into();
				let mut child_nodes = Vec::with_capacity(island.children.len());
				for child in &island.children {
					child_nodes.push(create_dom_node_into(doc, child, Some(&el_node), styles));
				}
				if let Some(p) = parent {
					fast_dom::ap(p, &el_node);
				}

				BrowserNode {
					dom: el_node,
					listeners: Listeners::default(),
					children: child_nodes,
					inline_text: false,
					inline_text_node: None,
					binding_owner: None,
					region_slot: None,
				}
			}
			VNode::Element(ve) => create_dom_element_into(doc, ve, parent, styles),
		}
	}

	fn create_dom_element_into(
		doc: &web_sys::Document,
		ve: &crate::vdom::VElement,
		parent: Option<&web_sys::Node>,
		styles: Option<&SharedStyles>,
	) -> BrowserNode {
		let is_plain_interactive = ve.props.is_empty()
			&& ve.handlers.is_none()
			&& ve.control_chain.is_empty()
			&& ve.scroll_chain.is_none()
			&& ve.bindings.is_none()
			&& ve.region.is_none()
			&& !ve.is_link
			&& !ve.is_custom_control
			&& !matches!(
				ve.kind,
				Some(
					NativeKind::Modal
						| NativeKind::Popover
						| NativeKind::Form | NativeKind::Select
						| NativeKind::FileInput
				)
			);

		if is_plain_interactive && let Some((tag_kind, cls)) = plain_styled_class(ve) {
			if let [VNode::Text(text)] = ve.children.as_slice() {
				let el = fast_dom::mk(parent, tag_kind, cls, Some(text));

				return BrowserNode {
					dom: el.into(),
					listeners: Listeners::default(),
					children: Vec::new(),
					inline_text: true,
					inline_text_node: None,
					binding_owner: None,
					region_slot: None,
				};
			}

			let el = fast_dom::mk(parent, tag_kind, cls, None);
			let el_node: web_sys::Node = el.into();
			let mut child_nodes = Vec::with_capacity(ve.children.len());

			for child in &ve.children {
				child_nodes.push(create_dom_node_into(doc, child, Some(&el_node), styles));
			}

			return BrowserNode {
				dom: el_node,
				listeners: Listeners::default(),
				children: child_nodes,
				inline_text: false,
				inline_text_node: None,
				binding_owner: None,
				region_slot: None,
			};
		}

		let mut cloned_styled = false;
		let el = if let Some(ns) = ve.namespace {
			doc.create_element_ns(Some(ns), &ve.tag)
				.expect("create namespaced element")
		} else {
			let has_lk_style = ve
				.attrs
				.iter()
				.any(|(k, v)| k.as_ref() == "data-lk-style" && v.is_none());

			if has_lk_style && let Some(tag_kind) = styled_tag_kind(&ve.tag) {
				cloned_styled = true;
				fast_dom::mk(None, tag_kind, "", None)
			} else {
				doc.create_element(&ve.tag).expect("create html element")
			}
		};

		for (name, value) in &ve.attrs {
			if cloned_styled && name.as_ref() == "data-lk-style" && value.is_none() {
				continue;
			}

			set_element_attr(&el, name, value.as_deref());
		}

		if !ve.props.is_empty() {
			sync_element_props(&el, &ve.props);
		}
		let listeners = if is_plain_interactive {
			Listeners::default()
		} else {
			attach_element_listeners(
				&el,
				listening(ve),
				ve.kind,
				ve.is_link,
				ve.is_custom_control,
			)
		};

		let (child_nodes, inline_text, region_slot) = if let Some(region) = &ve.region {
			let slot = attach_browser_region::<false>(doc, &el, region, styles, None);
			(Vec::new(), false, Some(slot))
		} else if let [VNode::Text(text)] = ve.children.as_slice() {
			el.set_text_content(Some(text));
			(Vec::new(), true, None)
		} else {
			let mut child_nodes = Vec::with_capacity(ve.children.len());
			let el_ref: &web_sys::Node = el.as_ref();

			for child in &ve.children {
				child_nodes.push(create_dom_node_into(doc, child, Some(el_ref), styles));
			}

			(child_nodes, false, None)
		};

		let binding_owner = attach_browser_bindings(doc, &el, ve.bindings.as_deref());
		let dom: web_sys::Node = el.into();

		if let Some(p) = parent {
			fast_dom::ap(p, &dom);
		}

		BrowserNode {
			dom,
			listeners,
			children: child_nodes,
			inline_text,
			inline_text_node: None,
			binding_owner,
			region_slot,
		}
	}

	/// Writes a text into an input or a text area. A browser moves the caret
	/// to the end of a new text; the one of a field someone is typing in goes
	/// back to the text it was at.
	fn write_text(field: &web_sys::Element, text: &str) {
		// A text area has each property used here under the same name.
		let field = field.unchecked_ref::<web_sys::HtmlInputElement>();
		let old = field.value();

		if old == text {
			return;
		}

		// A number or an email field has no caret to ask for.
		let caret = if field.matches(":focus").unwrap_or(false) {
			field.selection_end().ok().flatten()
		} else {
			None
		};
		field.set_value(text);

		if let Some(caret) = caret {
			let [old, new] =
				[old.as_str(), text].map(|text| text.encode_utf16().collect::<Vec<_>>());
			let caret = caret_in_new_text(&old, caret as usize, &new) as u32;
			let _ = field.set_selection_range(caret, caret);
		}
	}

	fn sync_element_props(el: &web_sys::Element, props: &[(Cow<'static, str>, String)]) {
		for (name, val) in props {
			match name.as_ref() {
				"value" => {
					if el.is_instance_of::<web_sys::HtmlInputElement>()
						|| el.is_instance_of::<web_sys::HtmlTextAreaElement>()
					{
						write_text(el, val);
					} else if let Some(select) = el.dyn_ref::<web_sys::HtmlSelectElement>()
						&& select.value() != *val
					{
						select.set_value(val);
					}
				}
				"checked" => {
					if let Some(input) = el.dyn_ref::<web_sys::HtmlInputElement>() {
						input.set_checked(val == "true");
					}
				}
				"indeterminate" => {
					if let Some(input) = el.dyn_ref::<web_sys::HtmlInputElement>() {
						input.set_indeterminate(val == "true");
					}
				}
				_ => {}
			}
		}
	}

	/// What an element's listeners dispatch to. The listeners read it when an
	/// event fires, so a render that brings new handlers only swaps it.
	struct Listening {
		handlers: Option<Handlers>,
		control_chain: Vec<Handlers>,
		scroll_chain: Option<Vec<Handlers>>,
		slider: Option<SliderState>,
	}

	/// An element's DOM listeners and the handlers they dispatch to.
	#[derive(Default)]
	struct Listeners {
		/// Which listeners are attached, from [`listener_shape`].
		shape: u32,
		state: Option<Rc<RefCell<Listening>>>,
		handles: Vec<ListenerHandle>,
	}

	const PRESS: u32 = 1;
	const FOCUS: u32 = 1 << 1;
	const BLUR: u32 = 1 << 2;
	const KEY: u32 = 1 << 3;
	const TEXT_INPUT: u32 = 1 << 4;
	const CONTROL_INPUT: u32 = 1 << 5;
	const SCROLL: u32 = 1 << 6;
	const LINK: u32 = 1 << 7;
	const CUSTOM_CONTROL: u32 = 1 << 8;
	const MODAL: u32 = 1 << 9;
	const POPOVER: u32 = 1 << 10;
	const FORM_SUBMIT: u32 = 1 << 11;
	const SELECT_CHANGE: u32 = 1 << 12;
	const FILE_CHANGE: u32 = 1 << 13;
	const POINTER: u32 = 1 << 14;
	const HOVER: u32 = 1 << 15;
	const WHEEL: u32 = 1 << 16;
	const CONTEXT_MENU: u32 = 1 << 17;
	const LAYOUT: u32 = 1 << 18;

	/// The listeners an element with `listening` needs, as bits: two
	/// renders of the same shape keep the same listeners.
	fn listener_shape(
		listening: &Listening,
		kind: Option<NativeKind>,
		is_link: bool,
		custom_control: bool,
	) -> u32 {
		let mut shape = 0;

		if let Some(handlers) = &listening.handlers {
			let has = |slot| handlers.iter().any(|h| h.event == slot);
			let press = has(NativeEventSlot::Press);

			if press {
				shape |= PRESS;

				if is_link {
					shape |= LINK;
				}
			}

			if has(NativeEventSlot::Focus) {
				shape |= FOCUS;
			}

			if has(NativeEventSlot::Blur) {
				shape |= BLUR;
			}

			if has(NativeEventSlot::Submit) && kind == Some(NativeKind::Form) {
				shape |= FORM_SUBMIT;
			}

			if has(NativeEventSlot::Key)
				|| (has(NativeEventSlot::Submit) && kind != Some(NativeKind::Form))
				|| (custom_control && press)
			{
				shape |= KEY;

				if custom_control {
					shape |= CUSTOM_CONTROL;
				}
			}

			if has(NativeEventSlot::Pointer) {
				shape |= POINTER;
			}

			if has(NativeEventSlot::Hover) {
				shape |= HOVER;
			}

			if has(NativeEventSlot::Wheel) {
				shape |= WHEEL;
			}

			if has(NativeEventSlot::ContextMenu) {
				shape |= CONTEXT_MENU;
			}

			if has(NativeEventSlot::Layout) {
				shape |= LAYOUT;
			}
		}

		if !listening.control_chain.is_empty() {
			match kind {
				Some(
					NativeKind::TextInput
					| NativeKind::TextArea
					| NativeKind::PasswordInput
					| NativeKind::NumberInput
					| NativeKind::ColorPicker,
				) => {
					shape |= TEXT_INPUT;
				}
				Some(
					NativeKind::Checkbox
					| NativeKind::Radio
					| NativeKind::Switch
					| NativeKind::Slider,
				) => shape |= CONTROL_INPUT,
				Some(NativeKind::Select) => shape |= SELECT_CHANGE,
				Some(NativeKind::FileInput) => shape |= FILE_CHANGE,
				_ => {}
			}
		}

		match kind {
			Some(NativeKind::Modal) => shape |= MODAL,
			Some(NativeKind::Popover) => shape |= POPOVER,
			_ => {}
		}

		if listening.scroll_chain.is_some() {
			shape |= SCROLL;
		}

		shape
	}

	/// Points `listeners` at `listening`, attaching DOM listeners to `el`
	/// only when it needs a different set than it has.
	fn update_element_listeners(
		el: &web_sys::Element,
		listeners: &mut Listeners,
		listening: Listening,
		kind: Option<NativeKind>,
		is_link: bool,
		custom_control: bool,
	) {
		let shape = listener_shape(&listening, kind, is_link, custom_control);

		if shape == listeners.shape {
			if let Some(state) = &listeners.state {
				*state.borrow_mut() = listening;
			}

			return;
		}

		listeners.handles.clear();
		listeners.state = None;
		*listeners = attach_element_listeners(el, listening, kind, is_link, custom_control);
	}

	fn attach_element_listeners(
		el: &web_sys::Element,
		listening: Listening,
		kind: Option<NativeKind>,
		is_link: bool,
		custom_control: bool,
	) -> Listeners {
		let shape = listener_shape(&listening, kind, is_link, custom_control);

		if shape == 0 {
			return Listeners::default();
		}

		let state = Rc::new(RefCell::new(listening));
		let mut attached = Vec::new();
		let target: web_sys::EventTarget = el.clone().into();

		let mut register = |event_type: &'static str, handler: Box<dyn FnMut(web_sys::Event)>| {
			let closure = Closure::wrap(handler);
			let _ = target
				.add_event_listener_with_callback(event_type, closure.as_ref().unchecked_ref());
			attached.push(ListenerHandle {
				target: target.clone(),
				event_type,
				closure,
			});
		};
		// Each listener copies what it dispatches to out of the state before
		// running a handler, which may render again and swap the state.
		let handlers = |state: &Rc<RefCell<Listening>>| state.borrow().handlers.clone();

		if shape & PRESS != 0 {
			let state = Rc::clone(&state);
			register(
				"click",
				Box::new(move |ev: web_sys::Event| {
					let Some(h) = handlers(&state) else {
						return;
					};
					let outcome = dispatch_native(&h, &NativeEvent::Press, &ev);
					if is_link && outcome == EventOutcome::Handled {
						ev.prevent_default();
					}
				}),
			);
		}

		if shape & FOCUS != 0 {
			let state = Rc::clone(&state);
			register(
				"focusin",
				Box::new(move |ev: web_sys::Event| {
					if let Some(h) = handlers(&state) {
						let _ = dispatch_native(&h, &NativeEvent::Focus, &ev);
					}
				}),
			);
		}

		if shape & BLUR != 0 {
			let state = Rc::clone(&state);
			register(
				"focusout",
				Box::new(move |ev: web_sys::Event| {
					if let Some(h) = handlers(&state) {
						let _ = dispatch_native(&h, &NativeEvent::Blur, &ev);
					}
				}),
			);
		}

		if shape & KEY != 0 {
			let state = Rc::clone(&state);
			register(
				"keydown",
				Box::new(move |ev: web_sys::Event| {
					let Some(h) = handlers(&state) else {
						return;
					};
					let has_key = h.iter().any(|h| h.event == NativeEventSlot::Key);
					let has_submit = h.iter().any(|h| h.event == NativeEventSlot::Submit);
					handle_browser_keydown(&h, has_key, has_submit, custom_control, ev);
				}),
			);
		}

		if shape & (POINTER | HOVER | WHEEL | CONTEXT_MENU | LAYOUT) != 0 {
			attach_interaction_listeners(&target, el, shape, &state, &mut attached);
		}

		if shape & (TEXT_INPUT | CONTROL_INPUT | SELECT_CHANGE | SCROLL | FORM_SUBMIT) != 0 {
			attach_control_listeners(&target, shape, &state, &mut attached);
		}

		if shape & (MODAL | POPOVER) != 0 {
			attach_overlay_listeners(&target, shape, &state, &mut attached);
		}

		Listeners {
			shape,
			state: Some(state),
			handles: attached,
		}
	}

	fn attach_interaction_listeners(
		target: &web_sys::EventTarget,
		el: &web_sys::Element,
		shape: u32,
		state: &Rc<RefCell<Listening>>,
		attached: &mut Vec<ListenerHandle>,
	) {
		if shape & (POINTER | HOVER) != 0 {
			attach_pointer_hover_listeners(target, el, shape, state, attached);
		}

		if shape & (WHEEL | CONTEXT_MENU | LAYOUT) != 0 {
			attach_wheel_context_layout_listeners(target, el, shape, state, attached);
		}
	}

	fn attach_pointer_hover_listeners(
		target: &web_sys::EventTarget,
		el: &web_sys::Element,
		shape: u32,
		state: &Rc<RefCell<Listening>>,
		attached: &mut Vec<ListenerHandle>,
	) {
		let mut register = |event_type: &'static str, handler: Box<dyn FnMut(web_sys::Event)>| {
			let closure = Closure::wrap(handler);
			let _ = target
				.add_event_listener_with_callback(event_type, closure.as_ref().unchecked_ref());
			attached.push(ListenerHandle {
				target: target.clone(),
				event_type,
				closure,
			});
		};
		let handlers = |state: &Rc<RefCell<Listening>>| state.borrow().handlers.clone();

		if shape & POINTER != 0 {
			for (name, phase) in [
				("pointerdown", leptoskit_native::PointerPhase::Down),
				("pointermove", leptoskit_native::PointerPhase::Move),
				("pointerup", leptoskit_native::PointerPhase::Up),
				("pointercancel", leptoskit_native::PointerPhase::Cancel),
			] {
				let state = Rc::clone(state);
				let element = el.clone();
				register(
					name,
					Box::new(move |ev: web_sys::Event| {
						let Some(h) = handlers(&state) else {
							return;
						};
						let Ok(pe) = ev.dyn_into::<web_sys::PointerEvent>() else {
							return;
						};
						let rect = element.get_bounding_client_rect();
						let x = pe.client_x() as f32;
						let y = pe.client_y() as f32;
						let kind = match pe.pointer_type().as_str() {
							"touch" => leptoskit_native::PointerKind::Touch,
							"pen" => leptoskit_native::PointerKind::Pen,
							_ => leptoskit_native::PointerKind::Mouse,
						};

						let native = NativeEvent::Pointer(leptoskit_native::PointerEvent {
							phase,
							x,
							y,
							local_x: x - rect.left() as f32,
							local_y: y - rect.top() as f32,
							pointer_id: u64::try_from(pe.pointer_id()).unwrap_or(0),
							kind,
							button: u8::try_from(pe.button()).unwrap_or(0),
							pressure: pe.pressure(),
						});
						let _ = dispatch_native(&h, &native, pe.as_ref());
					}),
				);
			}
		}

		if shape & HOVER != 0 {
			for (name, entered) in [("pointerenter", true), ("pointerleave", false)] {
				let state = Rc::clone(state);
				register(
					name,
					Box::new(move |ev: web_sys::Event| {
						if let Some(h) = handlers(&state) {
							let _ = dispatch_native(&h, &NativeEvent::Hover { entered }, &ev);
						}
					}),
				);
			}
		}
	}

	fn emit_layout_rect(el: &web_sys::Element, h: &[leptoskit_native::element::HandlerEntry]) {
		let rect = el.get_bounding_client_rect();
		let native = NativeEvent::Layout(leptoskit_native::LayoutRect {
			x: rect.x() as f32,
			y: rect.y() as f32,
			width: rect.width() as f32,
			height: rect.height() as f32,
		});

		for entry in h {
			if entry.event.matches(&native) {
				let _ = (entry.handler)(&native);
			}
		}
	}

	fn attach_wheel_context_layout_listeners(
		target: &web_sys::EventTarget,
		el: &web_sys::Element,
		shape: u32,
		state: &Rc<RefCell<Listening>>,
		attached: &mut Vec<ListenerHandle>,
	) {
		let mut register = |event_type: &'static str, handler: Box<dyn FnMut(web_sys::Event)>| {
			let closure = Closure::wrap(handler);
			let _ = target
				.add_event_listener_with_callback(event_type, closure.as_ref().unchecked_ref());
			attached.push(ListenerHandle {
				target: target.clone(),
				event_type,
				closure,
			});
		};
		let handlers = |state: &Rc<RefCell<Listening>>| state.borrow().handlers.clone();

		if shape & WHEEL != 0 {
			let state = Rc::clone(state);
			register(
				"wheel",
				Box::new(move |ev: web_sys::Event| {
					let Some(h) = handlers(&state) else {
						return;
					};
					let Ok(we) = ev.dyn_into::<web_sys::WheelEvent>() else {
						return;
					};
					let native = NativeEvent::Wheel(leptoskit_native::WheelEvent {
						delta_x: we.delta_x() as f32,
						delta_y: we.delta_y() as f32,
						ctrl: we.ctrl_key(),
						shift: we.shift_key(),
						alt: we.alt_key(),
						meta: we.meta_key(),
					});
					if dispatch_native(&h, &native, we.as_ref()) == EventOutcome::Handled {
						we.prevent_default();
					}
				}),
			);
		}

		if shape & CONTEXT_MENU != 0 {
			let state = Rc::clone(state);
			register(
				"contextmenu",
				Box::new(move |ev: web_sys::Event| {
					let Some(h) = handlers(&state) else {
						return;
					};
					let Ok(me) = ev.dyn_into::<web_sys::MouseEvent>() else {
						return;
					};
					let native = NativeEvent::ContextMenu {
						x: me.client_x() as f32,
						y: me.client_y() as f32,
					};
					if dispatch_native(&h, &native, me.as_ref()) == EventOutcome::Handled {
						me.prevent_default();
					}
				}),
			);
		}

		if shape & LAYOUT != 0 {
			if let Some(h) = handlers(state) {
				emit_layout_rect(el, &h);
			}

			// An element whose listeners attach before it joins the
			// document, as one a rebuild mounts does, has no box yet: it
			// reports its laid-out rect on the next frame as well.
			if let Some(win) = web_sys::window() {
				let state = Rc::clone(state);
				let element = el.clone();
				let frame = Closure::once_into_js(move || {
					if element.is_connected()
						&& let Some(h) = handlers(&state)
					{
						emit_layout_rect(&element, &h);
					}
				});
				let _ = win.request_animation_frame(frame.unchecked_ref());
			}

			if let Some(win) = web_sys::window() {
				let win_target: web_sys::EventTarget = win.into();
				let state = Rc::clone(state);
				let element = el.clone();
				let closure = Closure::wrap(Box::new(move |_ev: web_sys::Event| {
					if let Some(h) = handlers(&state) {
						emit_layout_rect(&element, &h);
					}
				}) as Box<dyn FnMut(web_sys::Event)>);
				let _ = win_target
					.add_event_listener_with_callback("resize", closure.as_ref().unchecked_ref());
				attached.push(ListenerHandle {
					target: win_target,
					event_type: "resize",
					closure,
				});
			}
		}
	}

	fn attach_control_listeners(
		target: &web_sys::EventTarget,
		shape: u32,
		state: &Rc<RefCell<Listening>>,
		attached: &mut Vec<ListenerHandle>,
	) {
		let mut register = |event_type: &'static str, handler: Box<dyn FnMut(web_sys::Event)>| {
			let closure = Closure::wrap(handler);
			let _ = target
				.add_event_listener_with_callback(event_type, closure.as_ref().unchecked_ref());
			attached.push(ListenerHandle {
				target: target.clone(),
				event_type,
				closure,
			});
		};
		let handlers = |state: &Rc<RefCell<Listening>>| state.borrow().handlers.clone();

		if shape & TEXT_INPUT != 0 {
			let state = Rc::clone(state);
			register(
				"input",
				Box::new(move |ev: web_sys::Event| {
					let chain = state.borrow().control_chain.clone();
					handle_browser_text_input(&chain, &ev);
				}),
			);
		}

		if shape & CONTROL_INPUT != 0 {
			let state = Rc::clone(state);
			register(
				"input",
				Box::new(move |ev: web_sys::Event| {
					let (chain, slider) = {
						let state = state.borrow();
						(state.control_chain.clone(), state.slider)
					};
					handle_browser_control_input(&chain, slider, &ev);
				}),
			);
		}

		if shape & SELECT_CHANGE != 0 {
			let state = Rc::clone(state);

			register(
				"change",
				Box::new(move |ev: web_sys::Event| {
					let chain = state.borrow().control_chain.clone();
					handle_browser_select_change(&chain, &ev);
				}),
			);
		}

		if shape & FILE_CHANGE != 0 {
			let state = Rc::clone(state);
			register(
				"change",
				Box::new(move |ev: web_sys::Event| {
					let chain = state.borrow().control_chain.clone();
					handle_browser_file_change(&chain, &ev);
				}),
			);
		}

		if shape & SCROLL != 0 {
			let state = Rc::clone(state);
			register(
				"scroll",
				Box::new(move |ev: web_sys::Event| {
					let Some(el) = ev
						.target()
						.and_then(|t| t.dyn_into::<web_sys::Element>().ok())
					else {
						return;
					};
					let Some(scroll_chain) = state.borrow().scroll_chain.clone() else {
						return;
					};
					// A browser counts down from zero in a right-to-left
					// element, and also while Safari bounces at the left.
					let left = el.scroll_left();
					let rtl = left < 0 && el.matches(":dir(rtl)").unwrap_or(false);
					let native = NativeEvent::Scroll {
						offset_x: if rtl { -left } else { left } as f32,
						offset_y: el.scroll_top() as f32,
					};
					for group in scroll_chain.iter().rev() {
						if dispatch_native(group, &native, &ev) == EventOutcome::Handled {
							break;
						}
					}

					ev.stop_propagation();
				}),
			);
		}

		if shape & FORM_SUBMIT != 0 {
			let state = Rc::clone(state);
			register(
				"submit",
				Box::new(move |ev: web_sys::Event| {
					let Some(h) = handlers(&state) else {
						return;
					};
					let outcome = dispatch_native(
						&h,
						&NativeEvent::Submit {
							value: String::new(),
						},
						&ev,
					);
					if outcome == EventOutcome::Handled {
						ev.prevent_default();
					}
				}),
			);
		}
	}

	fn attach_overlay_listeners(
		target: &web_sys::EventTarget,
		shape: u32,
		state: &Rc<RefCell<Listening>>,
		attached: &mut Vec<ListenerHandle>,
	) {
		let mut register = |event_type: &'static str, handler: Box<dyn FnMut(web_sys::Event)>| {
			let closure = Closure::wrap(handler);
			let _ = target
				.add_event_listener_with_callback(event_type, closure.as_ref().unchecked_ref());
			attached.push(ListenerHandle {
				target: target.clone(),
				event_type,
				closure,
			});
		};
		let dismiss_handlers = |state: &Rc<RefCell<Listening>>| {
			let state = state.borrow();
			state
				.handlers
				.clone()
				.or_else(|| state.control_chain.last().cloned())
		};

		if shape & MODAL != 0 {
			let cancel_state = Rc::clone(state);
			register(
				"cancel",
				Box::new(move |ev: web_sys::Event| {
					ev.prevent_default();
					if let Some(h) = dismiss_handlers(&cancel_state) {
						let _ = dispatch_native(&h, &NativeEvent::Dismiss, &ev);
					}
				}),
			);
			let close_state = Rc::clone(state);
			register(
				"close",
				Box::new(move |ev: web_sys::Event| {
					if post_commit::closed_by_browser(&ev, post_commit::MODAL_ATTR)
						&& let Some(h) = dismiss_handlers(&close_state)
					{
						let _ = dispatch_native(&h, &NativeEvent::Dismiss, &ev);
					}
				}),
			);
			register(
				"keydown",
				Box::new(move |ev: web_sys::Event| {
					if let Ok(kb) = ev.dyn_into::<web_sys::KeyboardEvent>() {
						post_commit::keep_tab_inside(&kb);
					}
				}),
			);
			let backdrop_state = Rc::clone(state);
			register(
				"click",
				Box::new(move |ev: web_sys::Event| {
					if ev.target() == ev.current_target()
						&& let Some(h) = dismiss_handlers(&backdrop_state)
					{
						let _ = dispatch_native(&h, &NativeEvent::Dismiss, &ev);
					}
				}),
			);
		}

		if shape & POPOVER != 0 {
			let toggle_state = Rc::clone(state);
			register(
				"toggle",
				Box::new(move |ev: web_sys::Event| {
					if post_commit::closed_by_browser(&ev, post_commit::POPOVER_ATTR)
						&& let Some(h) = dismiss_handlers(&toggle_state)
					{
						let _ = dispatch_native(&h, &NativeEvent::Dismiss, &ev);
					}
				}),
			);
		}
	}

	/// What an element's listeners dispatch to, from its virtual node.
	fn listening(ve: &crate::vdom::VElement) -> Listening {
		Listening {
			handlers: ve.handlers.clone(),
			control_chain: ve.control_chain.clone(),
			scroll_chain: ve.scroll_chain.clone(),
			slider: ve.slider,
		}
	}

	fn handle_browser_keydown(
		h: &[leptoskit_native::element::HandlerEntry],
		has_key: bool,
		has_submit: bool,
		custom_control: bool,
		ev: web_sys::Event,
	) {
		let Ok(kb) = ev.dyn_into::<web_sys::KeyboardEvent>() else {
			return;
		};

		if has_key && !kb.is_composing() {
			let native = NativeEvent::Key(leptoskit_native::KeyPress {
				key: kb.key(),
				ctrl: kb.ctrl_key(),
				alt: kb.alt_key(),
				shift: kb.shift_key(),
				meta: kb.meta_key(),
			});

			if dispatch_native(h, &native, kb.as_ref()) == EventOutcome::Handled {
				kb.prevent_default();

				return;
			}
		}

		if has_submit
			&& kb.key() == "Enter"
			&& !kb.is_composing()
			&& let Some(input) = kb
				.target()
				.and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
		{
			let native = NativeEvent::Submit {
				value: input.value(),
			};

			if dispatch_native(h, &native, kb.as_ref()) == EventOutcome::Handled {
				kb.prevent_default();
			}

			return;
		}

		if custom_control
			&& matches!(kb.key().as_str(), "Enter" | " ")
			&& !kb.is_composing()
			&& kb.target() == kb.current_target()
			&& dispatch_native(h, &NativeEvent::Press, kb.as_ref()) == EventOutcome::Handled
		{
			kb.prevent_default();
		}
	}

	fn dispatch_control_chain(
		control_chain: &[Handlers],
		native: &NativeEvent,
		ev: &web_sys::Event,
	) -> bool {
		for group in control_chain.iter().rev() {
			if dispatch_native(group, native, ev) == EventOutcome::Handled {
				return true;
			}
		}

		false
	}

	fn handle_browser_text_input(control_chain: &[Handlers], ev: &web_sys::Event) {
		let Some(target) = ev.target() else { return };
		let is_composing = ev
			.dyn_ref::<web_sys::InputEvent>()
			.is_some_and(web_sys::InputEvent::is_composing);

		if let Ok(area) = target.clone().dyn_into::<web_sys::HtmlTextAreaElement>() {
			let native = NativeEvent::Change {
				value: area.value(),
			};
			let handled = dispatch_control_chain(control_chain, &native, ev);

			if handled
				&& !is_composing
				&& let Some(committed) = area.get_attribute("data-lk-value")
			{
				write_text(&area, &committed);
			}
		} else if let Ok(input) = target.dyn_into::<web_sys::HtmlInputElement>() {
			let native = NativeEvent::Change {
				value: input.value(),
			};
			let handled = dispatch_control_chain(control_chain, &native, ev);

			if handled
				&& !is_composing
				&& let Some(committed) = input.get_attribute("data-lk-value")
			{
				write_text(&input, &committed);
			}
		} else {
			return;
		}

		ev.stop_propagation();
	}

	fn handle_browser_control_input(
		control_chain: &[Handlers],
		slider: Option<SliderState>,
		ev: &web_sys::Event,
	) {
		let Some(input) = ev
			.target()
			.and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
		else {
			return;
		};
		let native = if let Some(slider) = slider {
			slider
				.proposed_value(input.value_as_number())
				.map(|value| NativeEvent::ValueChange { value })
		} else {
			Some(NativeEvent::Toggle {
				checked: input.checked(),
			})
		};

		if let Some(native) = native {
			for group in control_chain.iter().rev() {
				if dispatch_native(group, &native, ev) == EventOutcome::Handled {
					break;
				}
			}
		}

		if input.type_() == "radio" {
			post_commit::restore_radio_group(&input);
		} else if let Some(committed) = input.get_attribute("data-lk-checked") {
			input.set_checked(committed == "true");
		}

		if let Some(committed) = input.get_attribute("data-lk-value")
			&& input.value() != committed
		{
			input.set_value(&committed);
		}
		ev.stop_propagation();
	}

	fn handle_browser_select_change(control_chain: &[Handlers], ev: &web_sys::Event) {
		let Some(select) = ev
			.target()
			.and_then(|t| t.dyn_into::<web_sys::HtmlSelectElement>().ok())
		else {
			return;
		};
		let native = NativeEvent::Change {
			value: select.value(),
		};

		for group in control_chain.iter().rev() {
			if dispatch_native(group, &native, ev) == EventOutcome::Handled {
				break;
			}
		}

		if let Some(committed) = select.get_attribute("data-lk-value")
			&& select.value() != committed
		{
			select.set_value(&committed);
		}
		ev.stop_propagation();
	}

	fn handle_browser_file_change(control_chain: &[Handlers], ev: &web_sys::Event) {
		let Some(input) = ev
			.target()
			.and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
		else {
			return;
		};
		let value = if let Some(files) = input.files() {
			let mut names = Vec::with_capacity(files.length() as usize);

			for idx in 0..files.length() {
				if let Some(file) = files.item(idx) {
					names.push(file.name());
				}
			}

			if names.is_empty() {
				input.value()
			} else {
				names.join(", ")
			}
		} else {
			input.value()
		};

		let native = NativeEvent::Change { value };

		for group in control_chain.iter().rev() {
			if dispatch_native(group, &native, ev) == EventOutcome::Handled {
				break;
			}
		}

		ev.stop_propagation();
	}

	fn dispatch_native(
		handlers: &[leptoskit_native::element::HandlerEntry],
		native: &NativeEvent,
		event: &web_sys::Event,
	) -> EventOutcome {
		let mut outcome = EventOutcome::Unhandled;

		for entry in handlers {
			if entry.event.matches(native) && (entry.handler)(native) == EventOutcome::Handled {
				outcome = EventOutcome::Handled;
			}
		}

		if outcome == EventOutcome::Handled {
			event.stop_propagation();
		}

		outcome
	}

	fn set_inline_text(node: &mut BrowserNode, next: &str) {
		if let Some(text_node) = &node.inline_text_node {
			text_node.set_data(next);

			return;
		}

		if let Some(first) = node.dom.first_child()
			&& first.node_type() == web_sys::Node::TEXT_NODE
		{
			let text_node: web_sys::Text = first.unchecked_into();
			text_node.set_data(next);
			node.inline_text_node = Some(text_node);

			return;
		}
		node.dom.set_text_content(Some(next));
	}

	fn materialize_inline_text(node: &mut BrowserNode) {
		if !node.inline_text {
			return;
		}

		node.inline_text = false;
		let dom_child = node
			.inline_text_node
			.take()
			.map(Into::into)
			.or_else(|| node.dom.first_child());

		if let Some(dom_child) = dom_child {
			node.children.push(BrowserNode::leaf(dom_child));
		}
	}

	fn patch_browser_attrs(
		el: &web_sys::Element,
		old: &[(Cow<'static, str>, Option<String>)],
		new: &[(Cow<'static, str>, Option<String>)],
	) {
		if old.len() == new.len() && old.iter().zip(new).all(|((k1, _), (k2, _))| k1 == k2) {
			for ((name, old_val), (_, new_val)) in old.iter().zip(new) {
				if old_val != new_val {
					set_element_attr(el, name, new_val.as_deref());
				}
			}

			return;
		}

		for (name, old_val) in old {
			match new.iter().find(|(k, _)| k == name) {
				None => {
					let _ = el.remove_attribute(name);
				}

				Some((_, new_val)) if new_val != old_val => {
					set_element_attr(el, name, new_val.as_deref());
				}

				Some(_) => {}
			}
		}

		for (name, new_val) in new {
			if !old.iter().any(|(k, _)| k == name) {
				set_element_attr(el, name, new_val.as_deref());
			}
		}
	}

	fn patch_browser_node(
		doc: &web_sys::Document,
		parent_dom: &web_sys::Node,
		node: &mut BrowserNode,
		old_vnode: &VNode,
		new_vnode: &VNode,
		styles: Option<&SharedStyles>,
	) {
		match (old_vnode, new_vnode) {
			(VNode::Text(a), VNode::Text(b)) => {
				if a != b {
					if node.dom.node_type() == web_sys::Node::TEXT_NODE {
						node.dom.unchecked_ref::<web_sys::Text>().set_data(b);
					} else {
						node.dom.set_text_content(Some(b));
					}
				}
			}
			(VNode::RawHtml(a), VNode::RawHtml(b)) => {
				if a != b {
					node.dom
						.unchecked_ref::<web_sys::Element>()
						.set_inner_html(b.as_str());
				}
			}
			(VNode::Fragment(old_c), VNode::Fragment(new_c)) => {
				patch_browser_children(doc, &node.dom, &mut node.children, old_c, new_c, styles);
			}
			(VNode::Island(old_i), VNode::Island(new_i))
				if old_i.name == new_i.name && old_i.lazy == new_i.lazy =>
			{
				if old_i.props_json != new_i.props_json {
					let _ = node
						.dom
						.unchecked_ref::<web_sys::Element>()
						.set_attribute("data-lk-props", &new_i.props_json);
				}

				patch_browser_children(
					doc,
					&node.dom,
					&mut node.children,
					&old_i.children,
					&new_i.children,
					styles,
				);
			}
			(VNode::Element(old_e), VNode::Element(new_e))
				if old_e.tag == new_e.tag && old_e.namespace == new_e.namespace =>
			{
				patch_browser_element(doc, node, old_e, new_e, styles);
			}
			_ => {
				let fresh = create_dom_node(doc, new_vnode, styles);
				fast_dom::rc(parent_dom, &fresh.dom, &node.dom);
				*node = fresh;
			}
		}
	}

	fn patch_browser_element(
		doc: &web_sys::Document,
		node: &mut BrowserNode,
		old_e: &crate::vdom::VElement,
		new_e: &crate::vdom::VElement,
		styles: Option<&SharedStyles>,
	) {
		if same_memo(old_e, new_e) {
			return;
		}

		let attrs_changed = old_e.attrs != new_e.attrs;
		let props_changed = !new_e.props.is_empty() && old_e.props != new_e.props;
		// The app took a field's value away, so the field starts empty.
		let value_dropped = new_e.props.is_empty()
			&& old_e.props.iter().any(|(name, _)| name == "value")
			&& matches!(new_e.tag.as_ref(), "input" | "textarea");
		let update_listeners = !same_handlers(old_e.handlers.as_ref(), new_e.handlers.as_ref())
			|| !same_handler_chain(&old_e.control_chain, &new_e.control_chain)
			|| !same_scroll_chain(old_e.scroll_chain.as_deref(), new_e.scroll_chain.as_deref())
			|| old_e.slider != new_e.slider;
		let bindings_changed = !same_bindings(old_e.bindings.as_deref(), new_e.bindings.as_deref());
		let has_region = old_e.region.is_some() || new_e.region.is_some();

		if attrs_changed
			|| props_changed
			|| value_dropped
			|| update_listeners
			|| bindings_changed
			|| has_region
		{
			let el = node.dom.unchecked_ref::<web_sys::Element>();

			if attrs_changed {
				patch_browser_attrs(el, &old_e.attrs, &new_e.attrs);
			}

			if props_changed {
				sync_element_props(el, &new_e.props);
			}
			if value_dropped {
				sync_element_props(el, &[(Cow::Borrowed("value"), String::new())]);
			}
			if update_listeners {
				update_element_listeners(
					el,
					&mut node.listeners,
					listening(new_e),
					new_e.kind,
					new_e.is_link,
					new_e.is_custom_control,
				);
			}

			if bindings_changed {
				node.binding_owner = None;
				node.binding_owner = attach_browser_bindings(doc, el, new_e.bindings.as_deref());
			}

			if has_region {
				let el = el.clone();
				patch_browser_region_slot(doc, &el, node, old_e, new_e, styles);

				return;
			}
		}

		if node.inline_text {
			if let [VNode::Text(new_text)] = new_e.children.as_slice() {
				let unchanged = matches!(
					old_e.children.as_slice(),
					[VNode::Text(old_text)] if old_text == new_text
				);

				if !unchanged {
					set_inline_text(node, new_text);
				}

				return;
			}

			if new_e.children.is_empty() {
				node.dom.set_text_content(Some(""));

				node.inline_text = false;
				node.inline_text_node = None;

				return;
			}

			materialize_inline_text(node);
		} else if node.children.is_empty()
			&& old_e.children.is_empty()
			&& let [VNode::Text(new_text)] = new_e.children.as_slice()
		{
			node.dom.set_text_content(Some(new_text));
			node.inline_text = true;
			node.inline_text_node = None;

			return;
		}

		patch_browser_children(
			doc,
			&node.dom,
			&mut node.children,
			&old_e.children,
			&new_e.children,
			styles,
		);

		if new_e.kind == Some(NativeKind::Select)
			&& (props_changed || !same_options(&old_e.children, &new_e.children))
		{
			settle_select(node.dom.unchecked_ref(), &new_e.props);
		}
	}

	/// Whether two selects list the same options in the same order.
	fn same_options(old: &[VNode], new: &[VNode]) -> bool {
		old.len() == new.len()
			&& old.iter().zip(new).all(|(old, new)| match (old, new) {
				(VNode::Element(old), VNode::Element(new)) => {
					old.tag == new.tag
						&& old.attrs == new.attrs
						&& same_options(&old.children, &new.children)
				}
				(VNode::Text(old), VNode::Text(new)) => old == new,
				_ => false,
			})
	}

	/// Shows a select's value once its options are in place. A browser keeps
	/// its own mark on the option that was picked, and a value set while the
	/// option for it is still missing selects nothing, so setting it before
	/// the options change leaves the wrong one showing.
	fn settle_select(select: &web_sys::HtmlSelectElement, props: &[(Cow<'static, str>, String)]) {
		let Some((_, value)) = props.iter().find(|(name, _)| name == "value") else {
			return;
		};

		if select.multiple() || select.value() == *value {
			return;
		}

		let shown = select.selected_index();
		select.set_value(value);
		// No option has this value. What was showing stays.
		if select.selected_index() < 0 {
			select.set_selected_index(shown);
		}
	}

	fn patch_browser_region_slot(
		doc: &web_sys::Document,
		el: &web_sys::Element,
		node: &mut BrowserNode,
		old_e: &crate::vdom::VElement,
		new_e: &crate::vdom::VElement,
		styles: Option<&SharedStyles>,
	) {
		match (&old_e.region, &new_e.region) {
			(Some(old_r), Some(new_r)) => {
				if old_r.same(new_r) {
					return;
				}

				let prev_state = node.region_slot.take().map(|slot| slot.state);
				node.region_slot = Some(attach_browser_region::<false>(
					doc, el, new_r, styles, prev_state,
				));
			}
			(None, Some(new_r)) => {
				materialize_inline_text(node);
				let prev_state = Rc::new(RefCell::new(RegionState {
					vnodes: old_e.children.clone(),
					children: std::mem::take(&mut node.children),
				}));
				node.region_slot = Some(attach_browser_region::<false>(
					doc,
					el,
					new_r,
					styles,
					Some(prev_state),
				));
			}
			(Some(_), None) => {
				let Some(old_slot) = node.region_slot.take() else {
					return;
				};
				let (prev_vnodes, prev_children) = {
					let mut guard = old_slot.state.borrow_mut();
					(
						std::mem::take(&mut guard.vnodes),
						std::mem::take(&mut guard.children),
					)
				};
				node.children = prev_children;
				patch_browser_children(
					doc,
					&node.dom,
					&mut node.children,
					&prev_vnodes,
					&new_e.children,
					styles,
				);
			}
			(None, None) => {}
		}
	}

	fn append_browser_nodes(
		doc: &web_sys::Document,
		parent_dom: &web_sys::Node,
		children: &mut Vec<BrowserNode>,
		new_vnodes: &[VNode],
		styles: Option<&SharedStyles>,
	) {
		if new_vnodes.is_empty() {
			return;
		}

		children.reserve(new_vnodes.len());

		if new_vnodes.len() == 1 {
			children.push(create_dom_node_into(
				doc,
				&new_vnodes[0],
				Some(parent_dom),
				styles,
			));

			return;
		}

		let fragment = doc.create_document_fragment();
		let frag_node: &web_sys::Node = fragment.as_ref();

		for vnode in new_vnodes {
			children.push(create_dom_node_into(doc, vnode, Some(frag_node), styles));
		}

		fast_dom::ap(parent_dom, frag_node);
	}

	fn patch_browser_children(
		doc: &web_sys::Document,
		parent_dom: &web_sys::Node,
		children: &mut Vec<BrowserNode>,
		old_vnodes: &[VNode],
		new_vnodes: &[VNode],
		styles: Option<&SharedStyles>,
	) {
		if old_vnodes.is_empty() && new_vnodes.is_empty() {
			return;
		}

		if new_vnodes.is_empty() {
			children.clear();
			parent_dom.set_text_content(Some(""));

			return;
		}

		if old_vnodes.is_empty() && children.is_empty() {
			append_browser_nodes(doc, parent_dom, children, new_vnodes, styles);

			return;
		}

		let has_keys = old_vnodes.iter().any(|n| n.key().is_some())
			|| new_vnodes.iter().any(|n| n.key().is_some());

		if !has_keys {
			let shared = old_vnodes.len().min(new_vnodes.len()).min(children.len());

			for i in 0..shared {
				patch_browser_node(
					doc,
					parent_dom,
					&mut children[i],
					&old_vnodes[i],
					&new_vnodes[i],
					styles,
				);
			}

			if children.len() > shared {
				for removed in children.drain(shared..) {
					fast_dom::rm(parent_dom, &removed.dom);
				}
			}

			if new_vnodes.len() > shared {
				append_browser_nodes(doc, parent_dom, children, &new_vnodes[shared..], styles);
			}

			return;
		}

		patch_browser_children_keyed(doc, parent_dom, children, old_vnodes, new_vnodes, styles);
	}

	fn patch_browser_children_keyed(
		doc: &web_sys::Document,
		parent_dom: &web_sys::Node,
		children: &mut Vec<BrowserNode>,
		old_vnodes: &[VNode],
		new_vnodes: &[VNode],
		styles: Option<&SharedStyles>,
	) {
		let mut old_by_key: HashMap<&str, usize, BuildHasherDefault<KeyHasher>> =
			HashMap::with_capacity_and_hasher(old_vnodes.len(), BuildHasherDefault::default());

		for (idx, node) in old_vnodes.iter().enumerate() {
			if let Some(key) = node.key() {
				old_by_key.insert(key, idx);
			}
		}

		let mut matched_old = vec![false; old_vnodes.len()];
		let mut new_to_old: Vec<Option<usize>> = vec![None; new_vnodes.len()];
		let mut matched_count = 0_usize;
		let mut prev_old_idx: Option<usize> = None;
		let mut has_move = false;
		let mut last_matched_new: Option<usize> = None;

		for (new_idx, node) in new_vnodes.iter().enumerate() {
			let matched = if let Some(key) = node.key() {
				old_by_key
					.get(key)
					.copied()
					.filter(|&old_idx| !matched_old[old_idx])
			} else if new_idx < old_vnodes.len()
				&& old_vnodes[new_idx].key().is_none()
				&& !matched_old[new_idx]
			{
				Some(new_idx)
			} else {
				None
			};

			if let Some(old_idx) = matched {
				matched_old[old_idx] = true;
				new_to_old[new_idx] = Some(old_idx);
				matched_count += 1;
				last_matched_new = Some(new_idx);

				if prev_old_idx.is_some_and(|prev| old_idx <= prev) {
					has_move = true;
				}

				prev_old_idx = Some(old_idx);
			}
		}

		if matched_count == 0 {
			children.clear();
			parent_dom.set_text_content(Some(""));
			append_browser_nodes(doc, parent_dom, children, new_vnodes, styles);

			return;
		}

		let mut pool: Vec<Option<BrowserNode>> = children.drain(..).map(Some).collect();

		for (old_idx, used) in matched_old.iter().enumerate() {
			if !used && let Some(removed) = pool.get_mut(old_idx).and_then(Option::take) {
				fast_dom::rm(parent_dom, &removed.dom);
			}
		}

		let has_mid_insert =
			last_matched_new.is_some_and(|last| new_to_old[..last].iter().any(Option::is_none));
		let needs_reorder = has_move || has_mid_insert;

		let mut ordered = Vec::with_capacity(new_vnodes.len());
		let mut ordered_old = Vec::with_capacity(new_vnodes.len());
		let mut trailing_fragment: Option<web_sys::DocumentFragment> = None;

		for (new_idx, new_node) in new_vnodes.iter().enumerate() {
			if let Some(old_idx) = new_to_old[new_idx] {
				if let Some(mut existing) = pool.get_mut(old_idx).and_then(Option::take) {
					patch_browser_node(
						doc,
						parent_dom,
						&mut existing,
						&old_vnodes[old_idx],
						new_node,
						styles,
					);
					ordered.push(existing);
					ordered_old.push(Some(old_idx));
				}
			} else if !needs_reorder {
				let fresh = if new_vnodes.len() - new_idx >= 2 || trailing_fragment.is_some() {
					let frag =
						trailing_fragment.get_or_insert_with(|| doc.create_document_fragment());
					create_dom_node_into(doc, new_node, Some(frag.as_ref()), styles)
				} else {
					create_dom_node_into(doc, new_node, Some(parent_dom), styles)
				};

				ordered.push(fresh);
				ordered_old.push(None);
			} else {
				ordered.push(create_dom_node(doc, new_node, styles));
				ordered_old.push(None);
			}
		}

		if let Some(frag) = trailing_fragment {
			fast_dom::ap(parent_dom, frag.as_ref());
		} else if needs_reorder {
			let stationary = keyed_stationary_mask(&ordered_old);
			let mut after: Option<&web_sys::Node> = None;

			for (child, &keep) in ordered.iter().zip(stationary.iter()).rev() {
				if !keep {
					fast_dom::ib(parent_dom, &child.dom, after);
				}

				after = Some(&child.dom);
			}
		}

		*children = ordered;
	}

	fn hydrate_browser_children(
		doc: &web_sys::Document,
		container: &web_sys::Element,
		expected: &[VNode],
		styles: Option<&SharedStyles>,
	) -> Vec<BrowserNode> {
		let mut hydrated_children = Vec::with_capacity(expected.len());
		let mut cursor = container.first_child();

		for child in expected {
			let existing = cursor.take();
			cursor = existing.as_ref().and_then(web_sys::Node::next_sibling);
			hydrated_children.push(hydrate_browser_node(
				doc, container, existing, child, styles,
			));
		}

		while let Some(extra) = cursor {
			cursor = extra.next_sibling();
			let _ = container.remove_child(&extra);
		}

		hydrated_children
	}

	fn hydrate_inline_text(el: &web_sys::Element, expected: &str) -> Option<web_sys::Text> {
		if let Some(first) = el.first_child()
			&& first.node_type() == web_sys::Node::TEXT_NODE
			&& first.next_sibling().is_none()
			&& let Ok(text_node) = first.dyn_into::<web_sys::Text>()
		{
			if text_node.data() != expected {
				text_node.set_data(expected);
			}

			return Some(text_node);
		}
		el.set_text_content(Some(expected));
		None
	}

	/// Adds what `DevTools` reads about an element to one the server drew. The
	/// server is built without the `devtools` feature, so its HTML has none of
	/// it.
	#[cfg(feature = "devtools")]
	fn describe_hydrated(el: &web_sys::Element, expected: &crate::vdom::VElement) {
		for (name, value) in &expected.attrs {
			let is_read = matches!(
				name.as_ref(),
				"data-lk-node"
					| "data-lk-key" | "data-lk-source"
					| "data-lk-kind"
					| "data-lk-component"
			);

			if let Some(value) = value.as_deref().filter(|_| is_read) {
				let _ = el.set_attribute(name, value);
			}
		}
	}

	fn hydrate_browser_node(
		doc: &web_sys::Document,
		parent_dom: &web_sys::Node,
		existing: Option<web_sys::Node>,
		vnode: &VNode,
		styles: Option<&SharedStyles>,
	) -> BrowserNode {
		if let Some(existing) = existing {
			match vnode {
				VNode::Text(expected) if existing.node_type() == web_sys::Node::TEXT_NODE => {
					if existing.text_content().as_deref() != Some(expected.as_str()) {
						existing.set_text_content(Some(expected));
					}
					return BrowserNode::leaf(existing);
				}

				VNode::RawHtml(expected)
					if existing.node_type() == web_sys::Node::ELEMENT_NODE
						&& existing
							.dyn_ref::<web_sys::Element>()
							.is_some_and(|el| el.tag_name().eq_ignore_ascii_case("span")) =>
				{
					let el = existing.unchecked_into::<web_sys::Element>();

					if el.inner_html() != expected.as_str() {
						el.set_inner_html(expected.as_str());
					}
					return BrowserNode::leaf(el.into());
				}
				VNode::Fragment(children)
					if existing.node_type() == web_sys::Node::ELEMENT_NODE
						&& existing
							.dyn_ref::<web_sys::Element>()
							.is_some_and(|el| el.tag_name().eq_ignore_ascii_case("div")) =>
				{
					let el = existing.unchecked_into::<web_sys::Element>();
					let hydrated_children = hydrate_browser_children(doc, &el, children, styles);
					return BrowserNode {
						dom: el.into(),
						listeners: Listeners::default(),
						children: hydrated_children,
						inline_text: false,
						inline_text_node: None,
						binding_owner: None,
						region_slot: None,
					};
				}
				VNode::Island(island)
					if existing.node_type() == web_sys::Node::ELEMENT_NODE
						&& existing.dyn_ref::<web_sys::Element>().is_some_and(|el| {
							el.tag_name().eq_ignore_ascii_case("lk-island")
								&& el.get_attribute("data-lk-island").as_deref()
									== Some(island.name.as_str())
						}) =>
				{
					let el = existing.unchecked_into::<web_sys::Element>();
					let hydrated_children =
						hydrate_browser_children(doc, &el, &island.children, styles);
					return BrowserNode {
						dom: el.into(),
						listeners: Listeners::default(),
						children: hydrated_children,
						inline_text: false,
						inline_text_node: None,
						binding_owner: None,
						region_slot: None,
					};
				}
				VNode::Element(ve)
					if existing.node_type() == web_sys::Node::ELEMENT_NODE
						&& existing
							.dyn_ref::<web_sys::Element>()
							.is_some_and(|el| el.tag_name().eq_ignore_ascii_case(&ve.tag)) =>
				{
					let el = existing.unchecked_into::<web_sys::Element>();

					#[cfg(feature = "devtools")]
					describe_hydrated(&el, ve);

					if !ve.props.is_empty() {
						sync_element_props(&el, &ve.props);
					}

					let listeners = attach_element_listeners(
						&el,
						listening(ve),
						ve.kind,
						ve.is_link,
						ve.is_custom_control,
					);
					let (hydrated_children, inline_text, inline_text_node, region_slot) =
						if let Some(region) = &ve.region {
							let slot =
								attach_browser_region::<true>(doc, &el, region, styles, None);
							(Vec::new(), false, None, Some(slot))
						} else if let [VNode::RawHtml(raw)] = ve.children.as_slice() {
							if el.inner_html() != raw.as_str() {
								el.set_inner_html(raw.as_str());
							}

							(Vec::new(), false, None, None)
						} else if let [VNode::Text(expected)] = ve.children.as_slice() {
							(Vec::new(), true, hydrate_inline_text(&el, expected), None)
						} else {
							(
								hydrate_browser_children(doc, &el, &ve.children, styles),
								false,
								None,
								None,
							)
						};

					let binding_owner = attach_browser_bindings(doc, &el, ve.bindings.as_deref());
					return BrowserNode {
						dom: el.into(),
						listeners,
						children: hydrated_children,
						inline_text,
						inline_text_node,
						binding_owner,
						region_slot,
					};
				}
				_ => {
					flight_recorder::breadcrumb(
						FlightEventKind::Operation,
						"dom.hydration_mismatch",
					);
					let fresh = create_dom_node(doc, vnode, styles);
					let _ = parent_dom.replace_child(&fresh.dom, &existing);
					return fresh;
				}
			}
		}

		let fresh = create_dom_node(doc, vnode, styles);
		let _ = parent_dom.append_child(&fresh.dom);
		fresh
	}

	type MountedSlot = SendWrapper<Rc<RefCell<Option<(VNode, BrowserNode)>>>>;

	fn mount_vnode_to(
		parent: web_sys::Element,
		view: impl Fn() -> (VNode, TreeScan) + Send + Sync + 'static,
	) -> MountedHandle {
		leptoskit_log::install();
		crate::browser::install_platform_hooks();
		let owner = Owner::new_root(None);
		owner.with(move || {
			let screen_state = ScreenState::new();
			screen_state.provide();
			let doc = SendWrapper::new(document());
			let parent = SendWrapper::new(parent);
			let state: MountedSlot = SendWrapper::new(Rc::new(RefCell::new(None)));
			let cleanup_state = SendWrapper::new(Rc::clone(&*state));
			let cleanup_parent = SendWrapper::new((*parent).clone());
			on_cleanup(move || {
				if let Some((_, node)) = cleanup_state.borrow_mut().take() {
					let _ = cleanup_parent.remove_child(&node.dom);
				}
			});
			RenderEffect::new(move |_| {
				let (next, scan) =
					leptoskit_native::reactive::defer_regions_scope(|| screen_state.build(&view));
				let mut slot = state.borrow_mut();
				let root_dom = if let Some((old_vnode, browser_node)) = slot.as_mut() {
					patch_browser_node(&doc, &parent, browser_node, old_vnode, &next, None);
					*old_vnode = next;
					browser_node.dom.clone()
				} else {
					let built = create_dom_node(&doc, &next, None);
					let dom = built.dom.clone();
					let _ = parent.append_child(&built.dom);
					*slot = Some((next, built));
					dom
				};

				drop(slot);
				if scan.any() {
					post_commit::run(&root_dom, scan);
				}

				crate::browser::splash::lift_splash_after_render();
				flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.commit");
			});
		});
		MountedHandle::new(owner)
	}

	/// Mounts a reactive [`VNode`] closure directly into `parent`.
	#[must_use]
	pub fn mount_to(
		parent: web_sys::Element,
		view: impl Fn() -> VNode + Send + Sync + 'static,
	) -> MountedHandle {
		mount_vnode_to(parent, move || (view(), TreeScan::default()))
	}

	/// Mounts a reactive [`VNode`] closure directly into `document.body`.
	#[must_use]
	pub fn mount_to_body(view: impl Fn() -> VNode + Send + Sync + 'static) -> MountedHandle {
		let body: web_sys::Element = document().body().expect("document.body").into();
		mount_to(body, view)
	}

	/// Mounts a reactive [`Element`] screen closure directly into `parent` with
	/// [`ScreenState`] (`remember`) and live `<style data-lk-styles>` adoption.
	#[must_use]
	pub fn mount_element_to(
		parent: impl Into<web_sys::Element>,
		view: impl Fn() -> Element + Send + Sync + 'static,
	) -> MountedHandle {
		let parent: web_sys::Element = parent.into();
		leptoskit_log::install();
		crate::browser::install_platform_hooks();
		let owner = Owner::new_root(None);
		owner.with(move || {
			let screen_state = ScreenState::new();
			screen_state.provide();
			let doc = SendWrapper::new(document());
			let parent = SendWrapper::new(parent);
			let state: MountedSlot = SendWrapper::new(Rc::new(RefCell::new(None)));
			let styles: SendWrapper<SharedStyles> =
				SendWrapper::new(Rc::new(RefCell::new(RootStyles::new())));
			let cleanup_state = SendWrapper::new(Rc::clone(&*state));
			let cleanup_parent = SendWrapper::new((*parent).clone());
			let cleanup_styles = SendWrapper::new(Rc::clone(&*styles));
			let cleanup_doc = SendWrapper::new((*doc).clone());
			on_cleanup(move || {
				if let Some((_, node)) = cleanup_state.borrow_mut().take() {
					let _ = cleanup_parent.remove_child(&node.dom);
				}

				cleanup_styles.borrow_mut().remove(&cleanup_doc);
			});
			RenderEffect::new(move |_| {
				let screen = || {
					leptoskit_native::reactive::defer_regions_scope(|| screen_state.build(&view))
				};
				let shown = state.borrow();
				let (root, scan) = scoped_root(
					&doc,
					&styles,
					shown.as_ref().map(|(shown, _)| shown),
					screen,
				);
				drop(shown);
				let mut slot = state.borrow_mut();
				let root_dom = if let Some((old_vnode, browser_node)) = slot.as_mut() {
					patch_browser_node(
						&doc,
						&parent,
						browser_node,
						old_vnode,
						&root,
						Some(&styles),
					);
					*old_vnode = root;
					browser_node.dom.clone()
				} else {
					let built = create_dom_node(&doc, &root, Some(&styles));
					let dom = built.dom.clone();
					let _ = parent.append_child(&built.dom);
					*slot = Some((root, built));
					dom
				};

				drop(slot);
				if scan.any() {
					post_commit::run(&root_dom, scan);
				}

				crate::browser::splash::lift_splash_after_render();
				flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.commit");
			});
		});
		MountedHandle::new(owner)
	}

	/// Mounts a reactive [`Element`] screen closure directly into `document.body`.
	#[must_use]
	pub fn mount_element_to_body(
		view: impl Fn() -> Element + Send + Sync + 'static,
	) -> MountedHandle {
		crate::browser::shortcuts::listen();
		let body: web_sys::Element = document().body().expect("document.body").into();
		mount_element_to(body, view)
	}

	/// Mounts a reactive [`crate::html::HtmlNode`] closure directly into
	/// `document.body` without cloning embedded native [`Element`] trees and
	/// with incremental constructed-stylesheet adoption.
	#[must_use]
	pub fn mount_html_to_body(
		view: impl Fn() -> crate::html::HtmlNode + Send + Sync + 'static,
	) -> MountedHandle {
		crate::browser::shortcuts::listen();
		let body: web_sys::Element = document().body().expect("document.body").into();
		leptoskit_log::install();
		crate::browser::install_platform_hooks();
		let owner = Owner::new_root(None);
		owner.with(move || {
			let screen_state = ScreenState::new();
			screen_state.provide();
			let doc = SendWrapper::new(document());
			let parent = SendWrapper::new(body);
			let state: MountedSlot = SendWrapper::new(Rc::new(RefCell::new(None)));
			let styles: SendWrapper<SharedStyles> =
				SendWrapper::new(Rc::new(RefCell::new(RootStyles::new())));
			let cleanup_state = SendWrapper::new(Rc::clone(&*state));
			let cleanup_parent = SendWrapper::new((*parent).clone());
			let cleanup_styles = SendWrapper::new(Rc::clone(&*styles));
			let cleanup_doc = SendWrapper::new((*doc).clone());
			on_cleanup(move || {
				if let Some((_, node)) = cleanup_state.borrow_mut().take() {
					let _ = cleanup_parent.remove_child(&node.dom);
				}

				cleanup_styles.borrow_mut().remove(&cleanup_doc);
			});
			RenderEffect::new(move |_| {
				let node =
					leptoskit_native::reactive::defer_regions_scope(|| screen_state.build(&view));
				let mut sheets = BTreeMap::new();
				let mut scan = TreeScan::default();
				let mut has_native = false;
				let mut next = {
					let mut s = styles.borrow_mut();
					s.begin(&doc);
					compile_html_scoped(node, s.known(), &mut sheets, &mut scan, &mut has_native)
				};
				if has_native {
					let mut s = styles.borrow_mut();
					s.sync(&doc, &sheets);
					let root_scope = s.scope(&sheets);
					drop(s);
					mark_native_roots(&mut next, &root_scope);
				}

				let mut slot = state.borrow_mut();
				let root_dom = if let Some((old_vnode, browser_node)) = slot.as_mut() {
					patch_browser_node(
						&doc,
						&parent,
						browser_node,
						old_vnode,
						&next,
						Some(&styles),
					);
					*old_vnode = next;
					browser_node.dom.clone()
				} else {
					let built = create_dom_node(&doc, &next, Some(&styles));
					let dom = built.dom.clone();
					let _ = parent.append_child(&built.dom);
					*slot = Some((next, built));
					dom
				};

				drop(slot);
				if scan.any() {
					post_commit::run(&root_dom, scan);
				}

				crate::browser::splash::lift_splash_after_render();
				flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.commit");
			});
		});
		MountedHandle::new(owner)
	}

	fn hydrate_vnode_to(
		parent: web_sys::Element,
		view: impl Fn() -> (VNode, TreeScan) + Send + Sync + 'static,
	) -> MountedHandle {
		leptoskit_log::install();
		crate::browser::install_platform_hooks();
		crate::browser::shortcuts::listen();
		let doc = document();
		let payload = read_hydration_payload(&doc);
		let shared = MemorySharedContext::new_hydrate(payload);
		let owner = Owner::new_root(Some(shared.clone()));
		owner.with(move || {
			let screen_state = ScreenState::new();
			screen_state.provide();
			let doc = SendWrapper::new(doc);
			let parent = SendWrapper::new(parent);
			let state: MountedSlot = SendWrapper::new(Rc::new(RefCell::new(None)));
			RenderEffect::new(move |_| {
				let (next, scan) =
					leptoskit_native::reactive::defer_regions_scope(|| screen_state.build(&view));
				let mut slot = state.borrow_mut();
				let root_dom = if let Some((old_vnode, browser_node)) = slot.as_mut() {
					patch_browser_node(&doc, &parent, browser_node, old_vnode, &next, None);
					*old_vnode = next;
					flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.commit");
					browser_node.dom.clone()
				} else {
					let existing_first = parent.first_child();
					let hydrated = hydrate_browser_node(&doc, &parent, existing_first, &next, None);
					let dom = hydrated.dom.clone();
					shared.set_is_hydrating(false);
					*slot = Some((next, hydrated));
					flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.hydrate");
					dom
				};

				drop(slot);
				if scan.any() {
					post_commit::run(&root_dom, scan);
				}

				crate::browser::splash::lift_splash_after_render();
			});
		});
		MountedHandle::new(owner)
	}

	/// Hydrates SSR markup inside `parent` in a single pass, loading any
	/// `<script id="__leptoskit_hydration__">` payload into [`MemorySharedContext`].
	#[must_use]
	pub fn hydrate_to(
		parent: web_sys::Element,
		view: impl Fn() -> VNode + Send + Sync + 'static,
	) -> MountedHandle {
		hydrate_vnode_to(parent, move || (view(), TreeScan::default()))
	}

	/// Hydrates SSR markup directly inside `document.body`.
	#[must_use]
	pub fn hydrate_body(view: impl Fn() -> VNode + Send + Sync + 'static) -> MountedHandle {
		let body: web_sys::Element = document().body().expect("document.body").into();
		hydrate_to(body, view)
	}

	/// Hydrates a reactive [`Element`] screen closure inside `document.body`
	/// with [`ScreenState`] (`remember`) and live `<style data-lk-styles>` adoption.
	#[must_use]
	pub fn hydrate_element_body(
		view: impl Fn() -> Element + Send + Sync + 'static,
	) -> MountedHandle {
		let body: web_sys::Element = document().body().expect("document.body").into();
		leptoskit_log::install();
		crate::browser::install_platform_hooks();
		crate::browser::shortcuts::listen();
		let doc = document();
		let payload = read_hydration_payload(&doc);
		let shared = MemorySharedContext::new_hydrate(payload);
		let owner = Owner::new_root(Some(shared.clone()));
		owner.with(move || {
			let screen_state = ScreenState::new();
			screen_state.provide();
			let doc = SendWrapper::new(doc);
			let parent = SendWrapper::new(body);
			let state: MountedSlot = SendWrapper::new(Rc::new(RefCell::new(None)));
			let styles: SendWrapper<SharedStyles> =
				SendWrapper::new(Rc::new(RefCell::new(RootStyles::for_hydration(&doc))));
			RenderEffect::new(move |_| {
				let screen = || {
					leptoskit_native::reactive::defer_regions_scope(|| screen_state.build(&view))
				};
				let shown = state.borrow();
				let (root, scan) = scoped_root(
					&doc,
					&styles,
					shown.as_ref().map(|(shown, _)| shown),
					screen,
				);
				drop(shown);
				let mut slot = state.borrow_mut();
				let root_dom = if let Some((old_vnode, browser_node)) = slot.as_mut() {
					patch_browser_node(
						&doc,
						&parent,
						browser_node,
						old_vnode,
						&root,
						Some(&styles),
					);
					*old_vnode = root;
					flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.commit");
					browser_node.dom.clone()
				} else {
					let existing_first = parent.first_child();
					let hydrated =
						hydrate_browser_node(&doc, &parent, existing_first, &root, Some(&styles));
					let dom = hydrated.dom.clone();
					shared.set_is_hydrating(false);
					*slot = Some((root, hydrated));
					flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.hydrate");
					dom
				};

				drop(slot);
				if scan.any() {
					post_commit::run(&root_dom, scan);
				}

				crate::browser::splash::lift_splash_after_render();
			});
		});
		MountedHandle::new(owner)
	}

	/// Hydrates a reactive [`crate::html::HtmlNode`] closure inside
	/// `document.body` without cloning embedded native [`Element`] trees and
	/// with incremental constructed-stylesheet adoption.
	#[must_use]
	pub fn hydrate_html_body(
		view: impl Fn() -> crate::html::HtmlNode + Send + Sync + 'static,
	) -> MountedHandle {
		let body: web_sys::Element = document().body().expect("document.body").into();
		leptoskit_log::install();
		crate::browser::install_platform_hooks();
		crate::browser::shortcuts::listen();
		let doc = document();
		let payload = read_hydration_payload(&doc);
		let shared = MemorySharedContext::new_hydrate(payload);
		let owner = Owner::new_root(Some(shared.clone()));
		owner.with(move || {
			let screen_state = ScreenState::new();
			screen_state.provide();
			let doc = SendWrapper::new(doc);
			let parent = SendWrapper::new(body);
			let state: MountedSlot = SendWrapper::new(Rc::new(RefCell::new(None)));
			let styles: SendWrapper<SharedStyles> =
				SendWrapper::new(Rc::new(RefCell::new(RootStyles::for_hydration(&doc))));
			RenderEffect::new(move |_| {
				let node =
					leptoskit_native::reactive::defer_regions_scope(|| screen_state.build(&view));
				let mut sheets = BTreeMap::new();
				let mut scan = TreeScan::default();
				let mut has_native = false;
				let mut next = {
					let mut s = styles.borrow_mut();
					s.begin(&doc);
					compile_html_scoped(node, s.known(), &mut sheets, &mut scan, &mut has_native)
				};
				if has_native {
					let mut s = styles.borrow_mut();
					s.sync(&doc, &sheets);
					let root_scope = s.scope(&sheets);
					drop(s);
					mark_native_roots(&mut next, &root_scope);
				}

				let mut slot = state.borrow_mut();
				let root_dom = if let Some((old_vnode, browser_node)) = slot.as_mut() {
					patch_browser_node(
						&doc,
						&parent,
						browser_node,
						old_vnode,
						&next,
						Some(&styles),
					);
					*old_vnode = next;
					flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.commit");
					browser_node.dom.clone()
				} else {
					let existing_first = parent.first_child();
					let hydrated =
						hydrate_browser_node(&doc, &parent, existing_first, &next, Some(&styles));
					let dom = hydrated.dom.clone();
					shared.set_is_hydrating(false);
					*slot = Some((next, hydrated));
					flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.hydrate");
					dom
				};

				drop(slot);
				if scan.any() {
					post_commit::run(&root_dom, scan);
				}

				crate::browser::splash::lift_splash_after_render();
			});
		});
		MountedHandle::new(owner)
	}
}

#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use browser::hydrate_body;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use browser::hydrate_element_body;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use browser::hydrate_html_body;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use browser::hydrate_to;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use browser::mount_element_to;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use browser::mount_element_to_body;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use browser::mount_html_to_body;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use browser::mount_to;

#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub use browser::mount_to_body;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
pub(crate) use browser::sync_island_stylesheet;

#[cfg(test)]
mod tests {
	use super::*;

	fn simulate_keyed_reconcile(
		old: &[&'static str],
		new: &[&'static str],
	) -> (Vec<&'static str>, usize, usize) {
		let old_by_key: HashMap<&str, usize> = old
			.iter()
			.enumerate()
			.map(|(idx, &key)| (key, idx))
			.collect();
		let mut matched_old = vec![false; old.len()];
		let mut new_to_old = vec![None; new.len()];

		for (new_idx, &key) in new.iter().enumerate() {
			if let Some(&old_idx) = old_by_key.get(key)
				&& !matched_old[old_idx]
			{
				matched_old[old_idx] = true;
				new_to_old[new_idx] = Some(old_idx);
			}
		}

		// Remove unmatched old nodes, leaving matched old nodes in their existing DOM order.
		let mut dom: Vec<&'static str> = old
			.iter()
			.enumerate()
			.filter_map(|(idx, &key)| matched_old[idx].then_some(key))
			.collect();

		let stationary = keyed_stationary_mask(&new_to_old);
		let mut insert_before_calls = 0_usize;
		let mut existing_moved = 0_usize;
		let mut after: Option<&'static str> = None;

		for (i, &item) in new.iter().enumerate().rev() {
			if !stationary[i] {
				insert_before_calls += 1;

				if new_to_old[i].is_some() {
					existing_moved += 1;
				}

				if let Some(pos) = dom.iter().position(|&existing| existing == item) {
					dom.remove(pos);
				}

				if let Some(anchor) = after {
					let insert_at = dom
						.iter()
						.position(|&existing| existing == anchor)
						.expect("anchor must already be in DOM");
					dom.insert(insert_at, item);
				} else {
					dom.push(item);
				}
			}

			after = Some(item);
		}

		(dom, insert_before_calls, existing_moved)
	}

	#[test]
	fn lis_indices_handles_empty_singleton_and_general_sequences() {
		assert_eq!(lis_indices(&[]), Vec::<bool>::new());
		assert_eq!(lis_indices(&[0]), vec![true]);
		assert_eq!(lis_indices(&[0, 1, 2, 3]), vec![true, true, true, true]);
		// Move-to-front: [4, 0, 1, 2, 3] -> keep [0, 1, 2, 3]
		assert_eq!(
			lis_indices(&[4, 0, 1, 2, 3]),
			vec![false, true, true, true, true]
		);
		// Move-to-back: [1, 2, 3, 4, 0] -> keep [1, 2, 3, 4]
		assert_eq!(
			lis_indices(&[1, 2, 3, 4, 0]),
			vec![true, true, true, true, false]
		);
		// Reversed: LIS has length 1.
		assert_eq!(
			lis_indices(&[4, 3, 2, 1, 0])
				.into_iter()
				.filter(|&keep| keep)
				.count(),
			1
		);
	}

	#[test]
	fn keyed_lis_reconciliation_performs_minimal_moves() {
		let base = ["a", "b", "c", "d", "e"];

		// No change: 0 DOM ops.
		let (dom, ops, moved) = simulate_keyed_reconcile(&base, &base);
		assert_eq!(dom, base);
		assert_eq!((ops, moved), (0, 0));

		// Prepend: 1 insertBefore for new item, 0 existing moved.
		let prepended = ["x", "a", "b", "c", "d", "e"];
		let (dom, ops, moved) = simulate_keyed_reconcile(&base, &prepended);
		assert_eq!(dom, prepended);
		assert_eq!((ops, moved), (1, 0));

		// Append: 1 insertBefore for new item, 0 existing moved.
		let appended = ["a", "b", "c", "d", "e", "x"];
		let (dom, ops, moved) = simulate_keyed_reconcile(&base, &appended);
		assert_eq!(dom, appended);
		assert_eq!((ops, moved), (1, 0));

		// Move-to-front: 1 move instead of N - 1.
		let to_front = ["e", "a", "b", "c", "d"];
		let (dom, ops, moved) = simulate_keyed_reconcile(&base, &to_front);
		assert_eq!(dom, to_front);
		assert_eq!((ops, moved), (1, 1));

		// Move-to-back: 1 move.
		let to_back = ["b", "c", "d", "e", "a"];
		let (dom, ops, moved) = simulate_keyed_reconcile(&base, &to_back);
		assert_eq!(dom, to_back);
		assert_eq!((ops, moved), (1, 1));

		// Adjacent swap: 1 move.
		let swap_adj = ["a", "c", "b", "d", "e"];
		let (dom, ops, moved) = simulate_keyed_reconcile(&base, &swap_adj);
		assert_eq!(dom, swap_adj);
		assert_eq!((ops, moved), (1, 1));

		// Distant swap (first <-> last): 2 moves.
		let swap_ends = ["e", "b", "c", "d", "a"];
		let (dom, ops, moved) = simulate_keyed_reconcile(&base, &swap_ends);
		assert_eq!(dom, swap_ends);
		assert_eq!((ops, moved), (2, 2));

		// Full reverse: N - 1 moves.
		let reversed = ["e", "d", "c", "b", "a"];
		let (dom, ops, moved) = simulate_keyed_reconcile(&base, &reversed);
		assert_eq!(dom, reversed);
		assert_eq!((ops, moved), (4, 4));

		// Partial overlap with removals, insertions, and moves:
		// `a` removed; `b`, `c`, `e` form the LIS (3 stationary); `d` moved + `x`, `y`, `z` inserted.
		let partial = ["x", "d", "b", "y", "c", "e", "z"];
		let (dom, ops, moved) = simulate_keyed_reconcile(&base, &partial);
		assert_eq!(dom, partial);
		assert_eq!((ops, moved), (4, 1));
	}

	#[test]
	fn parse_hydration_payload_decodes_raw_json_and_legacy_strings() {
		let mixed = r#"{"0":{"user":"Ada","scores":[1,2.5,-3e2]},"1":[true,false,null],"2":42,"3":"{\"legacy\":\"ok\"}","4":"\"quoted-str\""}"#;
		let parsed = parse_hydration_payload(mixed);

		assert_eq!(parsed.len(), 5);
		assert_eq!(parsed[&0], r#"{"user":"Ada","scores":[1,2.5,-3e2]}"#);
		assert_eq!(parsed[&1], "[true,false,null]");
		assert_eq!(parsed[&2], "42");
		assert_eq!(parsed[&3], r#"{"legacy":"ok"}"#);
		assert_eq!(parsed[&4], r#""quoted-str""#);

		// Malformed values still fall back to an empty map without panicking.
		assert!(parse_hydration_payload(r#"{"1":tru}"#).is_empty());
		assert!(parse_hydration_payload(r#"{"1":01}"#).is_empty());
		assert!(parse_hydration_payload(r#"{"1":[1,2}"#).is_empty());
		assert!(parse_hydration_payload(r#"{"1":}"#).is_empty());
	}
}
