//! Direct fine-grained DOM mount, single-pass hydration, and minimal keyed
//! patching — both for real browsers (`web_sys` on `wasm32`) and for native
//! host tests (`MemoryDom`) using the exact same [`crate::vdom::diff_node`]
//! reconciler.

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use std::borrow::Cow;
use std::collections::BTreeMap;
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
use crate::vdom::TreeScan;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::VNode;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::compile_element;
#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
use crate::vdom::diff_node;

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
	serde_json::from_str::<BTreeMap<u64, String>>(json)
		.map(|ordered| ordered.into_iter().collect())
		.unwrap_or_default()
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
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
type BindingWork = (Vec<(DomNodeId, Box<Bindings>)>, Vec<Owner>);

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
#[derive(Default)]
struct MemoryDomState {
	entries: Vec<MemEntry>,
	root: Option<DomNodeId>,
	stylesheet: String,
	last_scan: TreeScan,
	stats: DomStats,
	pending_bindings: Vec<(DomNodeId, Box<Bindings>)>,
	retired_owners: Vec<Owner>,
}

#[cfg(any(test, not(target_arch = "wasm32"), feature = "memory-dom"))]
impl MemoryDomState {
	fn take_binding_work(&mut self) -> BindingWork {
		(
			std::mem::take(&mut self.pending_bindings),
			std::mem::take(&mut self.retired_owners),
		)
	}

	fn retire_all_bindings(&mut self) -> Vec<Owner> {
		self.pending_bindings.clear();
		let mut retired = std::mem::take(&mut self.retired_owners);

		for entry in &mut self.entries {
			if let Some(owner) = entry.binding_owner.take() {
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
				let child_ids: Vec<DomNodeId> = el
					.children
					.iter()
					.map(|c| self.create_vnode(c, Some(id)))
					.collect();
				if let Some(MemNode::Element(slot)) = &mut self.entries[id.0].node {
					slot.children = child_ids;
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
					let new_children =
						self.hydrate_children(existing_id, &old_children, &expected.children);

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

					if let Some(bindings) = &expected.bindings {
						self.pending_bindings.push((existing_id, bindings.clone()));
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
				let new_children = self.apply_child_ops(id, &old_children, ops);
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
				let new_children = self.apply_child_ops(id, &old_children, ops);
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
				children: ops,
			} => {
				self.stats.nodes_reused += 1;
				let old_children = if let Some(MemNode::Element(el)) = &mut self.entries[id.0].node
				{
					self.stats.attr_updates += attrs.len();
					apply_mem_attr_patches(&mut el.attrs, attrs);
					el.props = props;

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

				let new_children = self.apply_child_ops(id, &old_children, ops);
				if let Some(MemNode::Element(el)) = &mut self.entries[id.0].node {
					el.children = new_children;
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
						child_id = self.apply_patch(child_id, *patch, Some(parent));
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
						child_id = self.apply_patch(child_id, *patch, Some(parent));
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
		// Reset counters so hydration stats reflect only hydration + post-hydration work.
		state.stats = DomStats::default();
	}

	fn register_binding_cleanup(&self) {
		let dom = self.clone();
		on_cleanup(move || {
			let retired = dom.inner.lock().retire_all_bindings();
			drop(retired);
		});
	}

	fn flush_bindings(&self, (pending, retired): BindingWork) {
		drop(retired);

		for (id, bindings) in pending {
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
	}

	fn commit_vnode(
		&self,
		prev: &mut Option<VNode>,
		next: VNode,
		compiled: Option<(String, TreeScan)>,
	) {
		let work = {
			let mut state = self.inner.lock();
			state.stats.commits += 1;
			if let Some((stylesheet, scan)) = compiled {
				state.stylesheet = stylesheet;
				state.last_scan = scan;
			}
			if let (Some(old), Some(root_id)) = (prev.as_ref(), state.root) {
				if let Some(patch) = diff_node(old, &next) {
					let new_root = state.apply_patch(root_id, patch, None);
					state.root = Some(new_root);
				}
			} else {
				let root_id = state.create_vnode(&next, None);

				state.root = Some(root_id);
			}
			*prev = Some(next);
			flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.commit");
			state.take_binding_work()
		};

		self.flush_bindings(work);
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
			state.take_binding_work()
		};
		self.flush_bindings(work);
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
	/// (`remember` support), deferred region expansion, and stylesheet updates.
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
				let compiled = compile_element(element);
				let mut prev_guard = prev.lock();
				dom.commit_vnode(
					&mut prev_guard,
					compiled.root,
					Some((compiled.stylesheet, compiled.scan)),
				);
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
	use std::cell::RefCell;
	use std::rc::Rc;

	use leptoskit_native::Element;
	use leptoskit_native::EventOutcome;
	use leptoskit_native::NativeEvent;
	use leptoskit_native::NativeEventSlot;
	use leptoskit_native::NativeKind;
	use leptoskit_native::SliderState;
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
	use super::parse_hydration_payload;
	use crate::adopt::RootStyles;
	use crate::post_commit;
	use crate::ssr::HYDRATION_SCRIPT_ID;
	use crate::styles::color_css;
	use crate::vdom::AttrPatch;
	use crate::vdom::ChildOp;
	use crate::vdom::Handlers;
	use crate::vdom::KeptNodes;
	use crate::vdom::NodePatch;
	use crate::vdom::ScopedTree;
	use crate::vdom::TreeScan;
	use crate::vdom::VNode;
	use crate::vdom::compile_scoped;
	use crate::vdom::diff_node;
	use crate::vdom::mark_root;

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

	struct BrowserNode {
		dom: web_sys::Node,
		listeners: Listeners,
		children: Vec<BrowserNode>,
		binding_owner: Option<Owner>,
	}

	fn document() -> web_sys::Document {
		web_sys::window()
			.expect("browser window")
			.document()
			.expect("browser document")
	}

	fn read_hydration_payload(doc: &web_sys::Document) -> std::collections::HashMap<u64, String> {
		doc.get_element_by_id(HYDRATION_SCRIPT_ID)
			.and_then(|el| el.text_content())
			.map(|json| parse_hydration_payload(&json))
			.unwrap_or_default()
	}

	fn sync_stylesheet(doc: &web_sys::Document, css: &str) {
		if css.is_empty() {
			return;
		}

		if let Ok(Some(existing)) = doc.query_selector("style[data-lk-styles]") {
			if existing.text_content().as_deref() != Some(css) {
				existing.set_text_content(Some(css));
			}

			return;
		}

		if let Some(head) = doc.head()
			&& let Ok(style_el) = doc.create_element("style")
		{
			let _ = style_el.set_attribute("data-lk-styles", "");
			style_el.set_text_content(Some(css));
			let _ = head.append_child(&style_el);
		}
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

	fn set_browser_text(doc: &web_sys::Document, el: &web_sys::Element, next: &str) {
		let children = el.child_nodes();

		for i in 0..children.length() {
			if let Some(child) = children.item(i)
				&& child.node_type() == web_sys::Node::TEXT_NODE
			{
				if child.text_content().as_deref() != Some(next) {
					child.set_text_content(Some(next));
				}

				return;
			}
		}

		if !next.is_empty() {
			let node = doc.create_text_node(next);
			let _ = el.insert_before(&node, el.first_child().as_ref());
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
			RenderEffect::new(move |first: Option<()>| {
				let next = binding.read();
				if first.is_some() {
					set_browser_text(&doc, &el, &next);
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
					sync_element_props(&el, &[(std::borrow::Cow::Borrowed("value"), next)]);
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

					sync_element_props(
						&el,
						&[(std::borrow::Cow::Borrowed("checked"), text.to_owned())],
					);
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

		let mut tree = compile_scoped(element, styles.known(), kept.as_ref());

		if tree.stale {
			// A kept subtree no longer fits where the screen puts it.
			tree = compile_scoped(build(), styles.known(), None);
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

	fn create_dom_node(doc: &web_sys::Document, vnode: &VNode) -> BrowserNode {
		match vnode {
			VNode::Text(text) => BrowserNode {
				dom: doc.create_text_node(text).into(),
				listeners: Listeners::default(),
				children: Vec::new(),
				binding_owner: None,
			},
			VNode::RawHtml(raw) => {
				let span = doc.create_element("span").expect("create raw wrapper");
				span.set_inner_html(raw.as_str());
				BrowserNode {
					dom: span.into(),
					listeners: Listeners::default(),
					children: Vec::new(),
					binding_owner: None,
				}
			}
			VNode::Fragment(children) => {
				let wrapper = doc.create_element("div").expect("create fragment wrapper");
				let _ = wrapper.set_attribute("style", "display:contents");
				let mut child_nodes = Vec::with_capacity(children.len());
				for child in children {
					let built = create_dom_node(doc, child);
					let _ = wrapper.append_child(&built.dom);
					child_nodes.push(built);
				}

				BrowserNode {
					dom: wrapper.into(),
					listeners: Listeners::default(),
					children: child_nodes,
					binding_owner: None,
				}
			}
			VNode::Island(island) => {
				let el = doc.create_element("lk-island").expect("create lk-island");
				let _ = el.set_attribute("data-lk-island", &island.name);
				let _ = el.set_attribute("data-lk-props", &island.props_json);
				if island.lazy {
					let _ = el.set_attribute("data-lk-lazy", "true");
				}

				let mut child_nodes = Vec::with_capacity(island.children.len());
				for child in &island.children {
					let built = create_dom_node(doc, child);
					let _ = el.append_child(&built.dom);
					child_nodes.push(built);
				}

				BrowserNode {
					dom: el.into(),
					listeners: Listeners::default(),
					children: child_nodes,
					binding_owner: None,
				}
			}
			VNode::Element(ve) => {
				let el = match ve.namespace {
					Some(ns) => doc
						.create_element_ns(Some(ns), &ve.tag)
						.expect("create namespaced element"),
					None => doc.create_element(&ve.tag).expect("create html element"),
				};
				for (name, value) in &ve.attrs {
					let _ = el.set_attribute(name, value.as_deref().unwrap_or(""));
				}

				sync_element_props(&el, &ve.props);
				let listeners = attach_element_listeners(
					&el,
					listening(ve),
					ve.kind,
					ve.is_link,
					ve.is_custom_control,
				);
				let mut child_nodes = Vec::with_capacity(ve.children.len());
				for child in &ve.children {
					let built = create_dom_node(doc, child);
					let _ = el.append_child(&built.dom);
					child_nodes.push(built);
				}

				let binding_owner = attach_browser_bindings(doc, &el, ve.bindings.as_deref());
				BrowserNode {
					dom: el.into(),
					listeners,
					children: child_nodes,
					binding_owner,
				}
			}
		}
	}

	fn sync_element_props(
		el: &web_sys::Element,
		props: &[(std::borrow::Cow<'static, str>, String)],
	) {
		for (name, val) in props {
			match name.as_ref() {
				"value" => {
					if let Some(input) = el.dyn_ref::<web_sys::HtmlInputElement>()
						&& input.value() != *val
					{
						input.set_value(val);
					} else if let Some(area) = el.dyn_ref::<web_sys::HtmlTextAreaElement>()
						&& area.value() != *val
					{
						area.set_value(val);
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
					let native = NativeEvent::Scroll {
						offset_x: el.scroll_left() as f32,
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
				&& area.value() != committed
			{
				area.set_value(&committed);
			}
		} else if let Ok(input) = target.dyn_into::<web_sys::HtmlInputElement>() {
			let native = NativeEvent::Change {
				value: input.value(),
			};
			let handled = dispatch_control_chain(control_chain, &native, ev);
			if handled
				&& !is_composing
				&& let Some(committed) = input.get_attribute("data-lk-value")
				&& input.value() != committed
			{
				input.set_value(&committed);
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

	fn apply_browser_patch(
		doc: &web_sys::Document,
		parent_dom: &web_sys::Node,
		node: &mut BrowserNode,
		patch: NodePatch,
		old_vnode: &VNode,
		new_vnode: &VNode,
	) {
		match patch {
			NodePatch::Replace(next) => {
				let fresh = create_dom_node(doc, &next);
				let _ = parent_dom.replace_child(&fresh.dom, &node.dom);
				*node = fresh;
			}
			NodePatch::SetText(text) => {
				node.dom.set_text_content(Some(&text));
			}
			NodePatch::SetRawHtml(raw) => {
				if let Some(el) = node.dom.dyn_ref::<web_sys::Element>() {
					el.set_inner_html(raw.as_str());
				}
			}
			NodePatch::PatchFragment(ops) => {
				if let (VNode::Fragment(old_c), VNode::Fragment(new_c)) = (old_vnode, new_vnode) {
					apply_browser_child_ops(doc, &node.dom, &mut node.children, ops, old_c, new_c);
				}
			}
			NodePatch::PatchIsland {
				props_json,
				children: ops,
			} => {
				if let Some(el) = node.dom.dyn_ref::<web_sys::Element>()
					&& let Some(props) = props_json
				{
					let _ = el.set_attribute("data-lk-props", &props);
				}
				if let (VNode::Island(old_i), VNode::Island(new_i)) = (old_vnode, new_vnode) {
					apply_browser_child_ops(
						doc,
						&node.dom,
						&mut node.children,
						ops,
						&old_i.children,
						&new_i.children,
					);
				}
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
				children: ops,
			} => {
				if let Some(el) = node.dom.dyn_ref::<web_sys::Element>() {
					for attr_patch in attrs {
						match attr_patch {
							AttrPatch::Set(name, value) => {
								let _ = el.set_attribute(&name, value.as_deref().unwrap_or(""));
							}
							AttrPatch::Remove(name) => {
								let _ = el.remove_attribute(&name);
							}
						}
					}

					sync_element_props(el, &props);

					if update_listeners {
						let (kind, is_link, custom_control) = match new_vnode {
							VNode::Element(ve) => (ve.kind, ve.is_link, ve.is_custom_control),
							_ => (None, false, false),
						};

						update_element_listeners(
							el,
							&mut node.listeners,
							Listening {
								handlers: new_handlers,
								control_chain: new_control_chain,
								scroll_chain: new_scroll_chain,
								slider: new_slider,
							},
							kind,
							is_link,
							custom_control,
						);
					}

					if let Some(next_bindings) = new_bindings {
						node.binding_owner = None;
						node.binding_owner =
							attach_browser_bindings(doc, el, next_bindings.as_deref());
					}
				}
				if let (VNode::Element(old_e), VNode::Element(new_e)) = (old_vnode, new_vnode) {
					apply_browser_child_ops(
						doc,
						&node.dom,
						&mut node.children,
						ops,
						&old_e.children,
						&new_e.children,
					);
					if new_e.kind == Some(NativeKind::Select)
						&& (old_e.props != new_e.props
							|| !same_options(&old_e.children, &new_e.children))
					{
						settle_select(node.dom.unchecked_ref(), &new_e.props);
					}
				}
			}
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
	fn settle_select(
		select: &web_sys::HtmlSelectElement,
		props: &[(std::borrow::Cow<'static, str>, String)],
	) {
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

	fn apply_browser_child_ops(
		doc: &web_sys::Document,
		parent_dom: &web_sys::Node,
		children: &mut Vec<BrowserNode>,
		ops: Vec<ChildOp>,
		old_vnodes: &[VNode],
		new_vnodes: &[VNode],
	) {
		// Keeps, removals, and in-place replacements leave the children in
		// order; only moves and insertions need the order pass below.
		let reorder = ops
			.iter()
			.any(|op| matches!(op, ChildOp::Move { .. } | ChildOp::Insert { .. }));
		let mut pool: Vec<Option<BrowserNode>> = children.drain(..).map(Some).collect();
		let mut next: Vec<(usize, BrowserNode)> = Vec::new();
		let mut next_seq = 0usize;

		for op in ops {
			match op {
				ChildOp::Remove { old_index } => {
					if let Some(removed) = pool[old_index].take() {
						let _ = parent_dom.remove_child(&removed.dom);
					}
				}
				ChildOp::Keep { old_index, patch } => {
					if let Some(mut existing) = pool[old_index].take() {
						if let Some(patch) = patch {
							let new_idx = next_seq.min(new_vnodes.len().saturating_sub(1));
							apply_browser_patch(
								doc,
								parent_dom,
								&mut existing,
								*patch,
								&old_vnodes[old_index],
								&new_vnodes[new_idx],
							);
						}

						next.push((next_seq, existing));
						next_seq += 1;
					}
				}
				ChildOp::Move {
					old_index,
					new_index,
					patch,
				} => {
					if let Some(mut existing) = pool[old_index].take() {
						if let Some(patch) = patch {
							apply_browser_patch(
								doc,
								parent_dom,
								&mut existing,
								*patch,
								&old_vnodes[old_index],
								&new_vnodes[new_index],
							);
						}

						next.push((new_index, existing));
						next_seq = next_seq.max(new_index + 1);
					}
				}
				ChildOp::Replace { old_index, node } => {
					let fresh = create_dom_node(doc, &node);
					if let Some(old) = pool[old_index].take() {
						let _ = parent_dom.replace_child(&fresh.dom, &old.dom);
					} else {
						let _ = parent_dom.append_child(&fresh.dom);
					}

					next.push((next_seq, fresh));
					next_seq += 1;
				}
				ChildOp::Insert { new_index, node } => {
					let fresh = create_dom_node(doc, &node);
					let _ = parent_dom.append_child(&fresh.dom);
					next.push((new_index, fresh));
					next_seq = next_seq.max(new_index + 1);
				}
			}
		}

		next.sort_by_key(|(idx, _)| *idx);
		let ordered: Vec<BrowserNode> = next.into_iter().map(|(_, n)| n).collect();

		if reorder {
			// Walks back from the last child, moving a child only where its
			// next sibling is not the one it should be.
			let mut after: Option<web_sys::Node> = None;

			for child in ordered.iter().rev() {
				if child.dom.next_sibling() != after {
					let _ = parent_dom.insert_before(&child.dom, after.as_ref());
				}

				after = Some(child.dom.clone());
			}
		}
		*children = ordered;
	}

	fn hydrate_browser_children(
		doc: &web_sys::Document,
		container: &web_sys::Element,
		expected: &[VNode],
	) -> Vec<BrowserNode> {
		let mut hydrated_children = Vec::with_capacity(expected.len());
		let mut cursor = container.first_child();
		for child in expected {
			let existing = cursor.take();
			cursor = existing.as_ref().and_then(web_sys::Node::next_sibling);
			hydrated_children.push(hydrate_browser_node(doc, container, existing, child));
		}
		while let Some(extra) = cursor {
			cursor = extra.next_sibling();
			let _ = container.remove_child(&extra);
		}

		hydrated_children
	}

	fn hydrate_browser_node(
		doc: &web_sys::Document,
		parent_dom: &web_sys::Node,
		existing: Option<web_sys::Node>,
		vnode: &VNode,
	) -> BrowserNode {
		if let Some(existing) = existing {
			match vnode {
				VNode::Text(expected) if existing.node_type() == web_sys::Node::TEXT_NODE => {
					if existing.text_content().as_deref() != Some(expected.as_str()) {
						existing.set_text_content(Some(expected));
					}
					return BrowserNode {
						dom: existing,
						listeners: Listeners::default(),
						children: Vec::new(),
						binding_owner: None,
					};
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
					return BrowserNode {
						dom: el.into(),
						listeners: Listeners::default(),
						children: Vec::new(),
						binding_owner: None,
					};
				}
				VNode::Fragment(children)
					if existing.node_type() == web_sys::Node::ELEMENT_NODE
						&& existing
							.dyn_ref::<web_sys::Element>()
							.is_some_and(|el| el.tag_name().eq_ignore_ascii_case("div")) =>
				{
					let el = existing.unchecked_into::<web_sys::Element>();
					let hydrated_children = hydrate_browser_children(doc, &el, children);
					return BrowserNode {
						dom: el.into(),
						listeners: Listeners::default(),
						children: hydrated_children,
						binding_owner: None,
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
					let hydrated_children = hydrate_browser_children(doc, &el, &island.children);
					return BrowserNode {
						dom: el.into(),
						listeners: Listeners::default(),
						children: hydrated_children,
						binding_owner: None,
					};
				}
				VNode::Element(ve)
					if existing.node_type() == web_sys::Node::ELEMENT_NODE
						&& existing
							.dyn_ref::<web_sys::Element>()
							.is_some_and(|el| el.tag_name().eq_ignore_ascii_case(&ve.tag)) =>
				{
					let el = existing.unchecked_into::<web_sys::Element>();
					sync_element_props(&el, &ve.props);
					let listeners = attach_element_listeners(
						&el,
						listening(ve),
						ve.kind,
						ve.is_link,
						ve.is_custom_control,
					);
					let hydrated_children = if ve.children.len() == 1
						&& let Some(VNode::RawHtml(raw)) = ve.children.first()
					{
						if el.inner_html() != raw.as_str() {
							el.set_inner_html(raw.as_str());
						}

						Vec::new()
					} else {
						hydrate_browser_children(doc, &el, &ve.children)
					};
					let binding_owner = attach_browser_bindings(doc, &el, ve.bindings.as_deref());
					return BrowserNode {
						dom: el.into(),
						listeners,
						children: hydrated_children,
						binding_owner,
					};
				}
				_ => {
					flight_recorder::breadcrumb(
						FlightEventKind::Operation,
						"dom.hydration_mismatch",
					);
					let fresh = create_dom_node(doc, vnode);
					let _ = parent_dom.replace_child(&fresh.dom, &existing);
					return fresh;
				}
			}
		}

		let fresh = create_dom_node(doc, vnode);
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
					if let Some(patch) = diff_node(old_vnode, &next) {
						apply_browser_patch(&doc, &parent, browser_node, patch, old_vnode, &next);
					}
					*old_vnode = next;
					browser_node.dom.clone()
				} else {
					let built = create_dom_node(&doc, &next);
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
			let styles = SendWrapper::new(Rc::new(RefCell::new(RootStyles::new())));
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
					if let Some(patch) = diff_node(old_vnode, &root) {
						apply_browser_patch(&doc, &parent, browser_node, patch, old_vnode, &root);
					}
					*old_vnode = root;
					browser_node.dom.clone()
				} else {
					let built = create_dom_node(&doc, &root);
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
	/// `document.body`.
	#[must_use]
	pub fn mount_html_to_body(
		view: impl Fn() -> crate::html::HtmlNode + Send + Sync + 'static,
	) -> MountedHandle {
		crate::browser::shortcuts::listen();
		let body: web_sys::Element = document().body().expect("document.body").into();
		mount_vnode_to(body, move || {
			let node = view();
			let mut stylesheets = Vec::new();
			let mut scan = TreeScan::default();
			let vnode = crate::vdom::compile_html(&node, &mut stylesheets, &mut scan);
			if !stylesheets.is_empty() {
				sync_stylesheet(&document(), &stylesheets.join("\n"));
			}

			(vnode, scan)
		})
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
					if let Some(patch) = diff_node(old_vnode, &next) {
						apply_browser_patch(&doc, &parent, browser_node, patch, old_vnode, &next);
					}
					*old_vnode = next;
					flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.commit");
					browser_node.dom.clone()
				} else {
					let existing_first = parent.first_child();
					let hydrated = hydrate_browser_node(&doc, &parent, existing_first, &next);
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
			let styles = SendWrapper::new(Rc::new(RefCell::new(RootStyles::for_hydration(&doc))));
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
					if let Some(patch) = diff_node(old_vnode, &root) {
						apply_browser_patch(&doc, &parent, browser_node, patch, old_vnode, &root);
					}
					*old_vnode = root;
					flight_recorder::breadcrumb(FlightEventKind::Operation, "dom.commit");
					browser_node.dom.clone()
				} else {
					let existing_first = parent.first_child();
					let hydrated = hydrate_browser_node(&doc, &parent, existing_first, &root);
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
	/// `document.body`.
	#[must_use]
	pub fn hydrate_html_body(
		view: impl Fn() -> crate::html::HtmlNode + Send + Sync + 'static,
	) -> MountedHandle {
		let body: web_sys::Element = document().body().expect("document.body").into();
		hydrate_vnode_to(body, move || {
			let node = view();
			let mut stylesheets = Vec::new();
			let mut scan = TreeScan::default();
			let vnode = crate::vdom::compile_html(&node, &mut stylesheets, &mut scan);
			if !stylesheets.is_empty() {
				sync_stylesheet(&document(), &stylesheets.join("\n"));
			}

			(vnode, scan)
		})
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
