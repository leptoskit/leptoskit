use std::collections::HashMap;
use std::collections::HashSet;

use serde::Deserialize;

use super::binding::BindingSlot;
use super::region::RegionSlot;
use super::region::drain_dirty;
use crate::Element;
use crate::EventOutcome;
use crate::NativeEvent;
use crate::NativeKind;
use crate::element::HandlerEntry;
use crate::hash::FastHash;

/// The UI imports, separated from tree reconciliation so it can run in tests.
pub(super) trait Host {
	fn create(&mut self, id: i64, kind: i32);
	fn props(&mut self, id: i64, bytes: &[u8]);
	fn insert(&mut self, parent: i64, child: i64, index: i32);
	fn delete(&mut self, id: i64);
	fn commit(&mut self);
}

/// A committed element without duplicate copies of its descendants.
#[derive(Clone)]
struct Node {
	element: Element,
	parent: Option<i64>,
	children: Vec<i64>,
	/// The key a rebuild reuses this node by: the element's own
	/// [`key`](crate::Element::key), or the one a
	/// [`For`](crate::reactive::For) or [`Show`](crate::reactive::Show)
	/// gave it. `None` for a node matched by position.
	key: Option<crate::keyed::Key>,
	/// Whether the element's style is the default, so the host was sent none.
	default_style: bool,
	/// The signals the element's bindings read, once a refresh read them.
	binding: Option<std::sync::Arc<BindingSlot>>,
}

impl Node {
	/// Makes `element`, whose style `default_style` says is the default or
	/// not, the one this node shows.
	fn show(&mut self, element: Element, default_style: bool) {
		self.element = element;
		self.default_style = default_style;
	}
}

/// Staged host mutation metadata recorded in build order so `publish`/`splice`
/// stream mutations linearly without repeated hash-map probes.
struct BuildOp {
	id: i64,
	kind: i32,
	is_new: bool,
	children_changed: bool,
	wire: Option<(u32, u32)>,
}

/// Up to this many bound nodes, a refresh reads every binding. Reading a
/// few closures costs less than following the signals they read: the
/// follower makes every write to those signals queue the node, and every
/// read of them record it, which the interpreter runs as guest code. A
/// starter counter's tap cost half again as much. Past it, a refresh reads
/// only the bindings whose signals changed, so a screen of many labels pays
/// for the ones that changed rather than for all of them.
const READ_EVERY_BINDING_UP_TO: usize = 16;

/// The guest retains handlers and the host retains the corresponding wire tree.
/// The nodes that read application state.
#[derive(Default)]
struct Bound {
	/// Every bound node id, in build order.
	ids: Vec<i64>,
	/// Bound node ids built since the last refresh. Once the bindings follow
	/// their signals, a refresh reads these to subscribe them, and
	/// afterwards visits a node only when a signal its bindings read
	/// changes.
	unread: Vec<i64>,
}

impl Bound {
	fn push(&mut self, id: i64) {
		self.ids.push(id);
		self.unread.push(id);
	}

	/// Forgets every bound node, for an update that lists them afresh.
	fn clear(&mut self) {
		self.ids.clear();
		self.unread.clear();
	}

	fn is_empty(&self) -> bool {
		self.ids.is_empty()
	}

	fn len(&self) -> usize {
		self.ids.len()
	}

	/// Drops the nodes that regions replaced or built again since the list
	/// was `listed` long, keeping where a node was last listed. A refresh
	/// skips an unread node that left the tree, and an id is never used
	/// twice.
	///
	/// Once for all the regions a turn changed: looking through the list for
	/// each of them would cost the square of a screen whose every list
	/// follows one signal.
	fn relist(&mut self, listed: usize, nodes: &HashMap<i64, Node, FastHash>) {
		let mut again = self.ids.split_off(listed);
		let mut last = HashSet::with_capacity_and_hasher(again.len(), FastHash::default());
		let binds = |id: &i64| {
			nodes
				.get(id)
				.is_some_and(|node| !node.element.bindings().is_empty())
		};
		again.reverse();
		again.retain(|id| last.insert(*id) && binds(id));
		again.reverse();
		self.ids.retain(|id| !last.contains(id) && binds(id));
		self.ids.append(&mut again);
	}
}

#[derive(Default)]
pub(super) struct Tree {
	nodes: HashMap<i64, Node, FastHash>,
	/// Node ids evicted during the current [`Self::update`], recorded in
	/// forward build order so [`Self::publish_in_place`] sends `host.delete`
	/// in reverse order (leaves and trailing siblings first).
	removed: Vec<i64>,
	/// Reusable DFS stack for [`Self::evict_subtree`] and
	/// [`Self::evict_slice`].
	evict_stack: Vec<i64>,
	/// Node ids that read application state.
	bound: Bound,
	/// Whether the bound nodes' bindings follow the signals they read, which
	/// pays off once there are more than [`READ_EVERY_BINDING_UP_TO`].
	subscribed: bool,
	/// Whether they ever did, so a follower may be left on a node.
	followed: bool,
	/// Shared staging buffer for serialized wire payloads during one commit.
	wire_arena: Vec<u8>,
	/// Staged build-order operations for the current `update` or `splice`.
	build_ops: Vec<BuildOp>,
	root: Option<i64>,
	next_id: i64,
	/// Regions subscribed on this tree, keyed by the node that owns them.
	regions: HashMap<i64, std::sync::Arc<RegionSlot>, FastHash>,
	/// The [`memo`](Element::memo) elements a render may skip, by hash: each
	/// one's node, holding no region beneath it. A render borrows the map
	/// whole, for [`memo::skip`](crate::memo::skip).
	memos: crate::memo::Memos,
	/// Skipped elements whose node was evicted before the stand-in reached
	/// it, rebuilt from the committed copy, for the stand-in to build.
	rescued: HashMap<u64, Element, FastHash>,
}

/// Whether a node kept in place is now built somewhere else in the source,
/// which the host's `DevTools` agent shows. Always false without the
/// feature.
fn moved(previous: &Element, element: &Element) -> bool {
	#[cfg(feature = "devtools")]
	{
		previous.source_location() != element.source_location()
			|| previous.component_name() != element.component_name()
	}
	#[cfg(not(feature = "devtools"))]
	{
		let _ = (previous, element);
		false
	}
}

/// The style to send: none at all when it is the default.
fn sent_style(style: &leptoskit_yoga::Style, default: bool) -> Option<&leptoskit_yoga::Style> {
	(!default).then_some(style)
}

/// Whether a rebuilt element's style matches its node's, given whether each
/// is the default. Most styles are, since classes carry an element's look:
/// the new one's check against the default, which encoding reuses, then
/// stands in for a field-by-field comparison with the old one.
fn same_style(node: &Node, style: &leptoskit_yoga::Style, default: bool) -> bool {
	if node.default_style || default {
		node.default_style == default
	} else {
		node.element.style == *style
	}
}

fn interactions_changed(previous: &Element, next: &Element) -> bool {
	if previous.observes_layout() != next.observes_layout() {
		return true;
	}

	match (previous.attached_gesture(), next.attached_gesture()) {
		(None, None) => false,
		(Some(a), Some(b)) => a.to_spec() != b.to_spec(),
		_ => true,
	}
}

/// Encodes one node's wire payload into `wire_arena` and returns its byte
/// range.
/// Puts a bound node's values on it and sends them to the host, when they
/// changed. Returns whether they did.
fn send_bound(
	node: &mut Node,
	id: i64,
	values: crate::reactive::BoundValues,
	wire_arena: &mut Vec<u8>,
	host: &mut impl Host,
) -> bool {
	let mut changed = false;

	if let Some(text) = values.text
		&& node.element.props.text.as_deref() != Some(text.as_str())
	{
		node.element.props.text = Some(text);
		changed = true;
	}

	if let Some(background) = values.background
		&& node.element.props.background != Some(background)
	{
		node.element.props.background = Some(background);
		changed = true;
	}

	if let Some(color) = values.color
		&& node.element.props.color != Some(color)
	{
		node.element.props.color = Some(color);
		changed = true;
	}

	if let Some(opacity) = values.opacity
		&& node.element.props.opacity.map(f32::to_bits) != Some(opacity.to_bits())
	{
		node.element.props.opacity = Some(opacity);
		changed = true;
	}

	if let Some(value) = values.value
		&& node.element.props.value.as_deref() != Some(value.as_str())
	{
		node.element.props.rare.get_mut().value = Some(value);
		changed = true;
	}

	if let Some(checked) = values.checked
		&& node.element.props.checked != Some(checked)
	{
		node.element.props.rare.get_mut().checked = Some(checked);
		changed = true;
	}

	if let Some(enabled) = values.enabled
		&& node.element.props.enabled != Some(enabled)
	{
		node.element.props.enabled = Some(enabled);
		changed = true;
	}

	if let Some(hidden) = values.hidden
		&& node.element.props.aria().hidden != Some(hidden)
	{
		node.element.props.aria_mut().hidden = Some(hidden);
		changed = true;
	}

	if changed {
		wire_arena.clear();
		let gesture = node.element.attached_gesture().map(crate::Gesture::to_spec);
		crate::wire::encode_binary_with_interactions(
			wire_arena,
			&node.element.props,
			sent_style(&node.element.style, node.default_style),
			node.element.classes().classes(),
			false,
			None,
			// The host kept the source from the node's first render.
			None,
			None,
			gesture.as_ref(),
			node.element.observes_layout(),
		);
		host.props(id, wire_arena);
	}

	changed
}

fn encode_node_wire(
	wire_arena: &mut Vec<u8>,
	element: &Element,
	default_style: bool,
	prev_rive: Option<&leptoskit_rive::Playback>,
) -> (u32, u32) {
	// Reuse only this node's previously transmitted scene. The host
	// never looks up global asset identifiers or retains a separate
	// file cache.
	let retained = element
		.props
		.rive
		.as_ref()
		.filter(|content| prev_rive.is_some_and(|old| old.same_scene(content)));
	#[cfg(feature = "devtools")]
	let source = element.source_location().map(|location| {
		format!(
			"{}:{}:{}",
			location.file(),
			location.line(),
			location.column()
		)
	});
	#[cfg(not(feature = "devtools"))]
	let source: Option<String> = None;
	#[cfg(feature = "devtools")]
	let component = element.component_name();
	#[cfg(not(feature = "devtools"))]
	let component: Option<&str> = None;

	let start = wire_arena.len() as u32;
	let rive_inputs = retained.map(|content| content.inputs());
	let gesture = element.attached_gesture().map(crate::Gesture::to_spec);
	crate::wire::encode_binary_with_interactions(
		wire_arena,
		&element.props,
		sent_style(&element.style, default_style),
		element.classes().classes(),
		retained.is_some(),
		rive_inputs,
		source.as_deref(),
		component,
		gesture.as_ref(),
		element.observes_layout(),
	);
	let end = wire_arena.len() as u32;
	(start, end)
}

impl Tree {
	/// Whether a refresh or a region can update this tree without rebuilding
	/// it.
	///
	/// The wasm runtime is the caller. Host tests build the tree without it,
	/// so the method looks unused there.
	#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
	pub(super) fn has_dynamic(&self) -> bool {
		!self.bound.is_empty() || !self.regions.is_empty()
	}

	/// The memoized elements a render may skip, lent to
	/// [`memo::begin`](crate::memo::begin) until
	/// [`Self::restore_memos`] takes them back.
	#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
	pub(super) fn take_memos(&mut self) -> crate::memo::Memos {
		std::mem::take(&mut self.memos)
	}

	/// Takes back the memoized elements [`Self::take_memos`] lent a render.
	#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
	pub(super) fn restore_memos(&mut self, memos: crate::memo::Memos) {
		self.memos = memos;
	}

	/// Validates (in debug builds) and prepares the complete tree before
	/// mutating the host. The host validates every assembled tree natively in
	/// `WasmHost::assemble`, so release guests skip the duplicate Wasm-side
	/// walk and keep `Element::validate` out of the guest binary.
	pub(super) fn update(&mut self, element: Element, host: &mut impl Host) {
		#[cfg(debug_assertions)]
		element
			.validate()
			.unwrap_or_else(|error| panic!("invalid leptoskit element tree: {error}"));
		self.removed.clear();
		self.bound.clear();
		self.wire_arena.clear();
		self.build_ops.clear();
		self.regions.clear();
		let prev_root = self.root;
		self.root = Some(self.build_in_place(element, None, prev_root, 1));
		self.rescued.clear();
		self.publish_in_place(host);
		self.wire_arena.clear();
		self.build_ops.clear();
		self.removed.clear();
	}

	/// Applies regions a signal write queued, then the bindings.
	///
	/// A list or a condition rebuilds only its own children. Bindings then
	/// rewrite the nodes whose value differs, in the same turn, so a handler
	/// that changes both pays for both and for nothing around them. The host
	/// hears of all of it in one commit: a screen whose every list follows
	/// one signal costs one commit per turn, not one per list. Returns
	/// whether there was anything to commit.
	pub(super) fn settle(&mut self, host: &mut impl Host) -> bool {
		let mut changed = false;
		let bound = self.bound.len();

		// A region that runs while settling can queue another. A handful of
		// passes covers a list whose items are themselves lists; past that the
		// closure is writing a signal it reads, and stopping beats looping.
		for _ in 0..16 {
			let dirty = drain_dirty();

			if dirty.is_empty() {
				break;
			}

			for id in dirty {
				// A region built again since it was queued is up to date.
				let Some(slot) = self.regions.get(&id).filter(|slot| slot.queued()).cloned() else {
					continue;
				};
				let children = slot.evaluate();
				changed |= self.splice(id, children, host);
			}
		}

		if changed {
			self.bound.relist(bound, &self.nodes);
		}

		changed |= self.refresh_bindings(host);

		if changed {
			host.commit();
		}

		changed
	}

	/// Replaces the children of `parent` with `children`, reusing a child that
	/// keeps its key and its kind.
	///
	/// Only the region's own subtree is moved out and rebuilt; the rest of the
	/// tree stays where it is, so a list that changes costs its own rows
	/// rather than the size of the screen around it. Returns whether `parent`
	/// was there to change; the caller commits.
	fn splice(&mut self, parent: i64, children: Vec<(u64, Element)>, host: &mut impl Host) -> bool {
		let Some(previous_children) = self.nodes.get(&parent).map(|node| node.children.clone())
		else {
			return false;
		};

		// The replaced subtree, parents before children, moved rather than
		// copied into a tree of its own for the rebuild to reuse nodes from.
		let replaced = descendants(self, parent);
		let mut old = Self {
			nodes: HashMap::with_capacity_and_hasher(replaced.len(), FastHash::default()),
			..Self::default()
		};

		for &id in &replaced {
			if let Some(node) = self.nodes.remove(&id) {
				if let Some(memo) = node.element.memo {
					forget_memo(&mut self.memos, id, memo.hash());
				}

				old.nodes.insert(id, node);
			}

			// A reused node subscribes again if it is still a region, and a
			// dropped slot unsubscribes.
			self.regions.remove(&id);
		}

		let old_keys: HashMap<crate::keyed::Key, i64, FastHash> = previous_children
			.iter()
			.filter_map(|id| {
				old.nodes
					.get(id)
					.and_then(|node| node.key.map(|key| (key, *id)))
			})
			.collect();
		let child_depth = depth_of(self, parent) + 1;
		self.build_ops.clear();
		self.wire_arena.clear();
		let mut child_ids = Vec::with_capacity(children.len());

		for child in keyed_children(children) {
			let previous = child
				.keying
				.key()
				.and_then(|key| old_keys.get(&key).copied())
				.filter(|id| {
					old.nodes
						.get(id)
						.is_some_and(|node| node.element.kind == child.kind)
				});
			let id = self.build(child, Some(parent), previous, &old, child_depth);
			child_ids.push(id);
		}

		// Delete leaves and trailing siblings first so the host detaches each
		// removed child from the tail of its parent's list in O(1).
		for id in replaced
			.iter()
			.rev()
			.filter(|id| !self.nodes.contains_key(id))
		{
			host.delete(*id);
		}

		for op in &self.build_ops {
			if op.is_new {
				host.create(op.id, op.kind);
			}

			if let Some((start, end)) = op.wire {
				host.props(op.id, &self.wire_arena[start as usize..end as usize]);
			}
		}

		self.wire_arena.clear();

		if previous_children != child_ids {
			for (index, &child) in child_ids.iter().enumerate() {
				host.insert(parent, child, index as i32);
			}
		}

		if let Some(node) = self.nodes.get_mut(&parent) {
			node.children = child_ids;
		}

		for op in &self.build_ops {
			if !op.children_changed {
				continue;
			}

			let node = &self.nodes[&op.id];

			for (index, &child) in node.children.iter().enumerate() {
				host.insert(op.id, child, index as i32);
			}
		}

		self.build_ops.clear();
		true
	}

	/// Immediately removes an un-reused subtree from `self.nodes` in forward
	/// build order and records its ids in `self.removed` so `self.nodes`
	/// reclaims dead slots before new siblings trigger a table growth.
	fn evict_subtree(&mut self, root: i64) {
		self.evict_stack.clear();
		self.evict_stack.push(root);
		self.drain_evict_stack();
	}

	/// Evicts a slice of trailing sibling subtrees in forward build order,
	/// reusing `self.evict_stack` with zero per-sibling allocations.
	fn evict_slice(&mut self, roots: &[i64]) {
		self.evict_stack.clear();
		self.evict_stack.extend(roots.iter().rev().copied());
		self.drain_evict_stack();
	}

	fn drain_evict_stack(&mut self) {
		while let Some(id) = self.evict_stack.pop() {
			if let Some(node) = self.nodes.remove(&id) {
				if node.element.memo.is_some() {
					self.release_evicted_memo(id, &node);
				}

				self.removed.push(id);
				self.evict_stack.extend(node.children.iter().rev().copied());
			}
		}
	}

	/// Drops the memo entry of an evicted node `id`, first copying what it
	/// showed for a stand-in later in this render that still needs it.
	///
	/// Out of line: inlined, the copy weighs on every evicted node, memo or
	/// not, in the native guest's interpreter.
	#[inline(never)]
	fn release_evicted_memo(&mut self, id: i64, node: &Node) {
		let Some(memo) = node.element.memo else {
			return;
		};

		if forget_memo(&mut self.memos, id, memo.hash())
			.is_some_and(|kept| crate::memo::claimed(&kept))
		{
			let mut element = node.element.clone();
			element.children = node
				.children
				.iter()
				.map(|&child| self.committed_element(child))
				.collect();
			self.rescued.insert(memo.hash(), element);
		}
	}

	/// Drops the memo entry `hash` of a reused node `id` that is about to
	/// show something other than its memo element, first copying what it
	/// showed, with its `children`, for a stand-in still on its way to it.
	///
	/// A recycled row lands here each time it shows another item, so the
	/// usual path probes the memo map alone.
	#[inline(never)]
	fn release_memo(&mut self, id: i64, hash: u64, children: &[i64]) {
		if forget_memo(&mut self.memos, id, hash).is_some_and(|kept| crate::memo::claimed(&kept)) {
			let mut element = self.nodes[&id].element.clone();
			element.children = children
				.iter()
				.map(|&child| self.committed_element(child))
				.collect();
			self.rescued.insert(hash, element);
		}
	}

	/// The committed subtree under `id` as an element, the way it was built.
	fn committed_element(&self, id: i64) -> Element {
		let node = &self.nodes[&id];
		let mut element = node.element.clone();
		element.children = node
			.children
			.iter()
			.map(|&child| self.committed_element(child))
			.collect();
		element
	}

	/// Puts back in `self.bound` the nodes under a kept `id` that bind a
	/// value, since an update starts that list afresh.
	fn enlist_bound(&mut self, id: i64) {
		let mut pending = vec![id];

		while let Some(id) = pending.pop() {
			let node = &self.nodes[&id];

			if !node.element.bindings().is_empty() {
				self.bound.push(id);
			}

			pending.extend(node.children.iter().copied());
		}
	}

	/// Reconciles `element` into the tree; an element that
	/// [`memo`](Element::memo) skipped keeps the committed node it stands
	/// for.
	///
	/// Inlined so the element moves straight from its parent's list into
	/// the build: a separate call would copy every element once more.
	#[expect(
		clippy::inline_always,
		reason = "a call that is not inlined copies every element it builds once more"
	)]
	#[inline(always)]
	fn build_in_place(
		&mut self,
		element: Element,
		parent: Option<i64>,
		previous: Option<i64>,
		depth: usize,
	) -> i64 {
		match element.memo {
			None => self.build_node(element, parent, previous, depth),
			Some(memo) => self.build_memo(memo, element, parent, previous, depth),
		}
	}

	/// Builds a [`memo`](Element::memo) element, or keeps the node a skipped
	/// one stands for, and records it for the next render to skip.
	#[cold]
	#[inline(never)]
	fn build_memo(
		&mut self,
		memo: crate::element::Memo,
		element: Element,
		parent: Option<i64>,
		previous: Option<i64>,
		depth: usize,
	) -> i64 {
		let element = if memo.skipped() {
			if let Some(id) = previous
				&& let Some(&kept) = self.memos.get(&memo.hash())
				&& kept.id == id
				&& let Some(node) = self.nodes.get_mut(&id)
			{
				node.parent = parent;

				if kept.bound {
					self.enlist_bound(id);
				}

				element.release();

				return id;
			}

			// The stand-in landed somewhere other than its node: build what
			// it stood for there.
			self.rescued.remove(&memo.hash()).unwrap_or_else(|| {
				let kept = self
					.memos
					.get(&memo.hash())
					.expect("a skipped element names a committed one");
				self.committed_element(kept.id)
			})
		} else {
			element
		};

		let regions = self.regions.len();
		let bound = self.bound.len();
		let kind = element.kind;
		let keying = element.keying;
		let id = self.build_node(element, parent, previous, depth);

		// Only a subtree without regions can be kept: a region subscribes
		// as it builds.
		if self.regions.len() == regions {
			let kept = crate::memo::Kept {
				id,
				kind,
				keying,
				bound: self.bound.len() > bound,
				claimed: 0,
			};

			// An entry this render claimed stays claimed when its element is
			// built again elsewhere.
			match self.memos.entry(memo.hash()) {
				std::collections::hash_map::Entry::Occupied(mut entry) => {
					let claimed = entry.get().claimed;
					entry.insert(crate::memo::Kept { claimed, ..kept });
				}
				std::collections::hash_map::Entry::Vacant(entry) => {
					entry.insert(kept);
				}
			}
		}

		id
	}

	/// Sends evicted deletes (leaves and trailing siblings first so the host
	/// detaches in O(1)), then staged creates, prop updates, and child
	/// insertions before committing.
	fn publish_in_place(&mut self, host: &mut impl Host) {
		for &id in self.removed.iter().rev() {
			host.delete(id);
		}

		for op in &self.build_ops {
			if op.is_new {
				host.create(op.id, op.kind);
			}

			if let Some((start, end)) = op.wire {
				host.props(op.id, &self.wire_arena[start as usize..end as usize]);
			}
		}

		for op in &self.build_ops {
			if !op.children_changed {
				continue;
			}

			let node = &self.nodes[&op.id];

			for (index, &child) in node.children.iter().enumerate() {
				host.insert(op.id, child, index as i32);
			}
		}

		host.commit();
	}

	/// Sends the nodes whose bound value changed, without rebuilding the tree.
	///
	/// This is the update path for
	/// [`Element::text_from`](crate::Element::text_from)
	/// and [`Element::background_from`](crate::Element::background_from).
	/// A refresh of a few bound nodes reads every binding. Past
	/// [`READ_EVERY_BINDING_UP_TO`], it reads the bindings of the nodes
	/// built since the last one, which subscribes them, and of the nodes
	/// whose bindings read a signal that changed since. A node is encoded
	/// only when its value actually differs. Returns whether any did; the
	/// caller commits.
	fn refresh_bindings(&mut self, host: &mut impl Host) -> bool {
		let subscribe = self.bound.len() > READ_EVERY_BINDING_UP_TO;

		if subscribe != self.subscribed {
			self.follow_bindings(subscribe);
		}

		let changed = if subscribe {
			self.refresh_followed(host)
		} else {
			self.refresh_every_binding(host)
		};

		if changed {
			self.wire_arena.clear();
		}

		changed
	}

	/// Reads every bound node's bindings.
	fn refresh_every_binding(&mut self, host: &mut impl Host) -> bool {
		self.bound.unread.clear();

		if self.followed {
			// A follower left on a node built again without bindings may
			// still queue it.
			super::binding::discard_dirty();
		}

		let mut changed = false;

		for index in 0..self.bound.ids.len() {
			let id = self.bound.ids[index];
			let Some(node) = self.nodes.get_mut(&id) else {
				continue;
			};
			let values = node.element.bindings().read_all();
			changed |= send_bound(node, id, values, &mut self.wire_arena, host);
		}

		changed
	}

	/// Reads the bindings of the nodes built since the last refresh, which
	/// subscribes them, and of the nodes whose signals changed since.
	fn refresh_followed(&mut self, host: &mut impl Host) -> bool {
		let mut changed = false;
		let mut visit = std::mem::take(&mut self.bound.unread);
		super::binding::drain_dirty_into(&mut visit);

		for &id in &visit {
			// A node evicted since it was listed has nothing to send.
			let Some(node) = self.nodes.get_mut(&id) else {
				continue;
			};
			let bindings = node.element.bindings();

			if bindings.is_empty() {
				// Built again without bindings: stop following them.
				node.binding = None;
				continue;
			}

			let values = match &node.binding {
				Some(slot) if slot.reads(bindings) => {
					// Read since its signals last changed, perhaps earlier
					// in this refresh.
					if !slot.queued() {
						continue;
					}

					slot.read()
				}

				// Built again with bindings that may read other signals.
				Some(slot) => {
					slot.rebind(bindings);
					slot.read()
				}
				None => {
					let slot = BindingSlot::new(id, bindings);
					let values = slot.read();
					node.binding = Some(slot);
					values
				}
			};

			changed |= send_bound(node, id, values, &mut self.wire_arena, host);
		}

		// Keep the list's buffer for the next frame's nodes.
		visit.clear();

		if self.bound.unread.is_empty() {
			self.bound.unread = visit;
		}

		changed
	}

	/// Starts following the bound nodes' signals, or stops: a screen that
	/// grew past [`READ_EVERY_BINDING_UP_TO`] subscribes every bound node
	/// at its next refresh, and one that shrank drops their followers.
	fn follow_bindings(&mut self, subscribe: bool) {
		self.subscribed = subscribe;
		self.followed |= subscribe;

		if subscribe {
			self.bound.unread.clone_from(&self.bound.ids);

			return;
		}

		for id in &self.bound.ids {
			if let Some(node) = self.nodes.get_mut(id) {
				node.binding = None;
			}
		}
	}

	/// Updates a verified reusable leaf node in place without allocating a
	/// dummy replacement element or moving `Element` on the non-leaf path.
	fn reuse_leaf(
		&mut self,
		prev_id: i64,
		element: Element,
		parent: Option<i64>,
		kind: i32,
	) -> i64 {
		let node = self.nodes.get_mut(&prev_id).expect("reused leaf exists");
		node.parent = parent;
		node.key = element.keying.key();

		if !element.bindings().is_empty() {
			self.bound.push(prev_id);
		}

		let default_style = element.style.is_default();
		let changed = !node.element.classes().same_classes(element.classes())
			|| node.element.props != element.props
			|| !same_style(node, &element.style, default_style)
			|| moved(&node.element, &element)
			|| interactions_changed(&node.element, &element);

		if changed {
			let prev_rive = node.element.props.rive.as_deref();
			let wire = encode_node_wire(&mut self.wire_arena, &element, default_style, prev_rive);
			self.build_ops.push(BuildOp {
				id: prev_id,
				kind,
				is_new: false,
				children_changed: false,
				wire: Some(wire),
			});
		}

		if node.element.memo != element.memo {
			release_leaf_memo(&mut self.memos, &mut self.rescued, prev_id, &node.element);
		}

		node.show(element, default_style);
		prev_id
	}

	/// Reconciles `element` into `self.nodes` in place, reusing existing
	/// same-kind node slots and child `Vec`s without allocating a replacement
	/// map.
	fn build_node(
		&mut self,
		mut element: Element,
		parent: Option<i64>,
		previous: Option<i64>,
		depth: usize,
	) -> i64 {
		assert!(depth <= 256, "the native guest tree exceeds 256 levels");
		let kind = kind_code(element.kind);

		if element.children.is_empty()
			&& !element.has_region()
			&& let Some(prev_id) = previous
			&& self
				.nodes
				.get(&prev_id)
				.is_some_and(|node| node.element.kind == element.kind && node.children.is_empty())
		{
			return self.reuse_leaf(prev_id, element, parent, kind);
		}

		let reused = previous.filter(|id| {
			self.nodes
				.get(id)
				.is_some_and(|node| node.element.kind == element.kind)
		});
		let is_new = reused.is_none();

		if is_new && let Some(old_id) = previous {
			self.evict_subtree(old_id);
		}

		let id = reused.unwrap_or_else(|| {
			self.next_id = self
				.next_id
				.checked_add(1)
				.expect("guest node ids exhausted");
			self.next_id
		});
		let op_index = self.build_ops.len();
		self.build_ops.push(BuildOp {
			id,
			kind,
			is_new,
			children_changed: false,
			wire: None,
		});

		if !element.bindings().is_empty() {
			self.bound.push(id);
		}

		if let Some(region) = element.region().cloned() {
			let slot = RegionSlot::new(id, region);
			element.children = keyed_children(slot.evaluate());
			self.regions.insert(id, slot);
		}

		let mut children = if is_new {
			Vec::new()
		} else {
			let node = self.nodes.get_mut(&id).expect("reused node exists");
			let children = std::mem::take(&mut node.children);

			if let Some(memo) = node.element.memo
				&& node.element.memo != element.memo
			{
				self.release_memo(id, memo.hash(), &children);
			}

			children
		};

		let raw_children = std::mem::take(&mut element.children);
		let old_len = children.len();
		let new_len = raw_children.len();
		let mut children_changed = is_new || old_len != new_len;

		if self.any_keyed(&children, &raw_children) {
			let recycle = element.keying.recycles();
			let next = self.build_keyed_children(id, &children, raw_children, recycle, depth);
			children_changed |= next != children;
			children = next;
		} else {
			children.reserve(new_len.saturating_sub(old_len));

			for (index, child) in raw_children.into_iter().enumerate() {
				let previous_child = (index < old_len).then(|| children[index]);
				let child_id = self.build_in_place(child, Some(id), previous_child, depth + 1);

				if index < old_len {
					if children[index] != child_id {
						children_changed = true;
						children[index] = child_id;
					}
				} else {
					children.push(child_id);
				}
			}

			if old_len > new_len {
				self.evict_slice(&children[new_len..old_len]);
			}

			children.truncate(new_len);
		}

		if children.is_empty() {
			children_changed = false;
		}

		let default_style = element.style.is_default();

		if is_new {
			let wire = encode_node_wire(&mut self.wire_arena, &element, default_style, None);
			self.build_ops[op_index].children_changed = children_changed;
			self.build_ops[op_index].wire = Some(wire);
			let key = element.keying.key();
			self.nodes.insert(
				id,
				Node {
					element,
					parent,
					children,
					key,
					default_style,
					binding: None,
				},
			);
		} else {
			let node = self.nodes.get_mut(&id).expect("reused node exists");
			let changed = !node.element.classes().same_classes(element.classes())
				|| node.element.props != element.props
				|| !same_style(node, &element.style, default_style)
				|| moved(&node.element, &element)
				|| interactions_changed(&node.element, &element);

			let wire = changed.then(|| {
				let prev_rive = node.element.props.rive.as_deref();
				encode_node_wire(&mut self.wire_arena, &element, default_style, prev_rive)
			});
			self.build_ops[op_index].children_changed = children_changed;
			self.build_ops[op_index].wire = wire;
			node.key = element.keying.key();
			node.show(element, default_style);
			node.parent = parent;
			node.children = children;
		}

		id
	}

	/// Whether any of the `previous` children or the `next` ones has a key,
	/// so the children match by key rather than by position.
	fn any_keyed(&self, previous: &[i64], next: &[Element]) -> bool {
		next.iter().any(|child| child.keying.key().is_some())
			|| previous
				.iter()
				.any(|child| self.nodes.get(child).is_some_and(|node| node.key.is_some()))
	}

	/// Builds the children of `parent`, reusing a previous child that has
	/// the same key, and an unkeyed one that kept its position; with
	/// `recycle`, a previous child nothing claimed goes to a new child of its
	/// kind. A keyed row that moved keeps its node, so the host moves it
	/// rather than rewriting every row between its old and new place.
	fn build_keyed_children(
		&mut self,
		parent: i64,
		previous: &[i64],
		children: Vec<Element>,
		recycle: bool,
		depth: usize,
	) -> Vec<i64> {
		let slots: Vec<crate::keyed::Slot> = previous
			.iter()
			.map(|id| {
				let node = &self.nodes[id];
				crate::keyed::Slot {
					key: node.key,
					kind: node.element.kind,
				}
			})
			.collect();
		let wanted: Vec<crate::keyed::Slot> = children
			.iter()
			.map(|child| crate::keyed::Slot {
				key: child.keying.key(),
				kind: child.kind,
			})
			.collect();
		let plan = crate::keyed::plan(&slots, &wanted, recycle);
		let mut claimed = vec![false; previous.len()];
		let mut next = Vec::with_capacity(children.len());

		for (child, reuse) in children.into_iter().zip(plan) {
			let reused = reuse.map(|index| {
				claimed[index] = true;
				previous[index]
			});
			next.push(self.build_in_place(child, Some(parent), reused, depth + 1));
		}

		let dropped: Vec<i64> = previous
			.iter()
			.zip(claimed)
			.filter_map(|(&id, claimed)| (!claimed).then_some(id))
			.collect();

		if !dropped.is_empty() {
			self.evict_slice(&dropped);
		}

		next
	}

	/// Reuses the host renderer's positional, same-kind identity convention
	/// when splicing a region subtree out of `old`.
	fn build(
		&mut self,
		mut element: Element,
		parent: Option<i64>,
		previous: Option<i64>,
		old: &Self,
		depth: usize,
	) -> i64 {
		assert!(depth <= 256, "the native guest tree exceeds 256 levels");
		// Custom kinds have no code in this ABI; failing here avoids silently
		// rendering an unrelated container on the host.
		let kind = kind_code(element.kind);
		let previous = previous
			.and_then(|id| old.nodes.get(&id).map(|node| (id, node)))
			.filter(|(_, node)| node.element.kind == element.kind);
		let is_new = previous.is_none();
		let id = if let Some((id, _)) = previous {
			id
		} else {
			self.next_id = self
				.next_id
				.checked_add(1)
				.expect("guest node ids exhausted");
			self.next_id
		};

		let op_index = self.build_ops.len();
		self.build_ops.push(BuildOp {
			id,
			kind,
			is_new,
			children_changed: false,
			wire: None,
		});

		if !element.bindings().is_empty() {
			self.bound.push(id);
		}

		// A region subscribes here, so a later write queues this node. The
		// read is its own observer: it must not subscribe the screen that is
		// being built around it.
		if let Some(region) = element.region().cloned() {
			let slot = RegionSlot::new(id, region);
			element.children = keyed_children(slot.evaluate());
			self.regions.insert(id, slot);
		}

		let children: Vec<i64> = std::mem::take(&mut element.children)
			.into_iter()
			.enumerate()
			.map(|(index, child)| {
				let previous_child = previous.and_then(|(_, node)| node.children.get(index));
				self.build(child, Some(id), previous_child.copied(), old, depth + 1)
			})
			.collect();

		let children_changed =
			previous.is_none_or(|(_, node)| node.children != children) && !children.is_empty();

		// Comparing shared drawings avoids serializing unchanged paths.
		let default_style = element.style.is_default();
		let changed = previous.is_none_or(|(_, node)| {
			!node.element.classes().same_classes(element.classes())
				|| node.element.props != element.props
				|| !same_style(node, &element.style, default_style)
				|| moved(&node.element, &element)
				|| interactions_changed(&node.element, &element)
		});
		let wire = changed.then(|| {
			let prev_rive = previous.and_then(|(_, node)| node.element.props.rive.as_deref());
			encode_node_wire(&mut self.wire_arena, &element, default_style, prev_rive)
		});
		self.build_ops[op_index].children_changed = children_changed;
		self.build_ops[op_index].wire = wire;
		let key = element.keying.key();
		self.nodes.insert(
			id,
			Node {
				element,
				parent,
				children,
				key,
				default_style,
				binding: None,
			},
		);
		id
	}

	/// The link a press at `id` is on: the nearest pressable around it that
	/// has one.
	pub(super) fn pressed_link(&self, id: i64) -> Option<String> {
		let mut current = Some(id);

		while let Some(id) = current {
			let node = self.nodes.get(&id)?;

			if node.element.kind == NativeKind::Pressable {
				return node.element.props.href().map(str::to_owned);
			}

			current = node.parent;
		}

		None
	}

	/// Whether `id` is a field text is typed into.
	#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
	pub(super) fn is_text_field(&self, id: i64) -> bool {
		self.nodes
			.get(&id)
			.is_some_and(|node| node.element.kind.is_text_field())
	}

	/// Whether the screen has an open `Modal`.
	#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
	pub(super) fn modal_open(&self) -> bool {
		self.nodes.values().any(|node| {
			node.element.kind == NativeKind::Modal
				&& node
					.element
					.props
					.overlay
					.as_ref()
					.is_some_and(|overlay| overlay.open)
		})
	}

	/// Snapshots callbacks so application handlers may request another render.
	pub(super) fn handlers(
		&self,
		id: i64,
		event: NativeEvent,
	) -> Option<(NativeEvent, Vec<Vec<HandlerEntry>>)> {
		let target = self.nodes.get(&id)?;
		let event = normalize_event(&target.element, event)?;
		let target_only = matches!(
			event,
			NativeEvent::Dismiss
				| NativeEvent::Hover { .. }
				| NativeEvent::Layout(_)
				| NativeEvent::Gesture(_)
		);
		let mut current = Some(id);
		let mut handlers = Vec::new();

		while let Some(node_id) = current {
			let node = &self.nodes[&node_id];

			if node.element.props.hidden == Some(true)
				|| node.element.props.enabled == Some(false)
				|| (node.element.kind == NativeKind::ActivityIndicator
					&& node.element.props.running == Some(false))
			{
				return None;
			}

			if !target_only || node_id == id {
				let mut entries = node.element.handlers().to_vec();

				if node_id == id
					&& matches!(event, NativeEvent::Gesture(_))
					&& let Some(gesture) = node.element.attached_gesture().cloned()
				{
					entries.push(gesture_handler_entry(gesture));
				}
				handlers.push(entries);
			}

			current = node.parent;
		}

		Some((event, handlers))
	}
}

fn gesture_handler_entry(gesture: crate::Gesture) -> HandlerEntry {
	HandlerEntry {
		event: crate::NativeEventSlot::Gesture,
		handler: std::sync::Arc::new(move |ev| match ev {
			NativeEvent::Gesture(cb) if gesture.invoke_by_id(cb.recognizer_id, cb.event) => {
				EventOutcome::Handled
			}

			_ => EventOutcome::Unhandled,
		}),
	}
}

/// Runs every matching handler at a node before deciding whether to bubble.
pub(super) fn invoke(event: &NativeEvent, handlers: &[Vec<HandlerEntry>]) -> EventOutcome {
	for entries in handlers {
		let mut handled = false;

		for entry in entries {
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

/// Interprets only the payload schema belonging to the selected ABI event.
/// The offsets of a scroll payload in the exact shape hosts send,
/// `{"x":<number>,"y":<number>}`, read without a JSON parser: a scroll step
/// sends one, and the general parser costs several times the reading inside
/// the native guest's interpreter. Any other shape returns `None`, for the
/// caller to parse as JSON.
fn scroll_offsets(payload: &[u8]) -> Option<(f32, f32)> {
	let rest = payload.strip_prefix(b"{\"x\":")?;
	let rest = rest.strip_suffix(b"}")?;
	let split = rest.iter().position(|&byte| byte == b',')?;
	let (x, y) = rest.split_at(split);
	let y = y.strip_prefix(b",\"y\":")?;
	let number = |bytes: &[u8]| {
		plain_f32(bytes).or_else(|| std::str::from_utf8(bytes).ok()?.parse::<f32>().ok())
	};
	Some((number(x)?, number(y)?))
}

/// A number written as plain digits with an optional sign and fraction,
/// `-?[0-9]+(\.[0-9]+)?`, when one division converts it exactly: its digits
/// read as an integer fit an `f32`'s mantissa, and its scale is a power of
/// ten an `f32` holds, so the quotient is the correctly rounded value, as
/// the full parser would find it (Clinger's fast path). Scroll offsets are
/// written this way; anything else is `None`, for the full parser.
fn plain_f32(bytes: &[u8]) -> Option<f32> {
	/// The powers of ten an `f32` holds exactly.
	const SCALES: [f32; 11] = [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10];

	let (negative, digits) = match bytes.split_first()? {
		(b'-', rest) => (true, rest),
		_ => (false, bytes),
	};

	let (whole, fraction) = match digits.iter().position(|&byte| byte == b'.') {
		Some(point) => (&digits[..point], &digits[point + 1..]),
		None => (digits, &[][..]),
	};

	if whole.is_empty() || (fraction.is_empty() && whole.len() < digits.len()) {
		return None;
	}

	let mut mantissa = 0u32;

	for &byte in whole.iter().chain(fraction) {
		if !byte.is_ascii_digit() {
			return None;
		}

		mantissa = mantissa * 10 + u32::from(byte - b'0');

		if mantissa > 1 << f32::MANTISSA_DIGITS {
			return None;
		}
	}

	#[expect(clippy::cast_precision_loss, reason = "the mantissa fits in 24 bits")]
	let value = mantissa as f32 / *SCALES.get(fraction.len())?;

	Some(if negative { -value } else { value })
}

pub(super) fn decode_event(kind: i32, payload: &[u8]) -> Option<NativeEvent> {
	match kind {
		0 => Some(NativeEvent::Press),
		3 => Some(NativeEvent::Focus),
		4 => Some(NativeEvent::Blur),
		5 => {
			let (x, y) = scroll_offsets(payload).or_else(|| scroll_json(payload))?;

			(x.is_finite() && y.is_finite()).then_some(NativeEvent::Scroll {
				offset_x: x,
				offset_y: y,
			})
		}
		9 => Some(NativeEvent::Dismiss),
		_ => decode_json_event(kind, payload),
	}
}

/// The events whose payload is JSON: text, toggles, values, keys, pointer,
/// hover, wheel, context menu, layout, and gestures.
///
/// They stay out of [`decode_event`] because the interpreter translates a
/// function whole the first time it runs: a press, the first event most
/// screens see, would otherwise translate a JSON parser it never uses.
#[inline(never)]
fn decode_json_event(kind: i32, payload: &[u8]) -> Option<NativeEvent> {
	#[derive(Deserialize)]
	struct Text {
		value: String,
	}

	#[derive(Deserialize)]
	struct Toggle {
		checked: bool,
	}

	#[derive(Deserialize)]
	struct Value {
		value: f64,
	}

	#[derive(Deserialize)]
	struct Hover {
		entered: bool,
	}

	#[derive(Deserialize)]
	struct Point {
		x: f32,
		y: f32,
	}

	match kind {
		1 | 2 => {
			let Text { value } = serde_json::from_slice(payload).ok()?;

			Some(if kind == 1 {
				NativeEvent::Change { value }
			} else {
				NativeEvent::Submit { value }
			})
		}
		6 => {
			let Toggle { checked } = serde_json::from_slice(payload).ok()?;
			Some(NativeEvent::Toggle { checked })
		}
		7 => {
			let Value { value } = serde_json::from_slice(payload).ok()?;
			value
				.is_finite()
				.then_some(NativeEvent::ValueChange { value })
		}
		8 => crate::props::key_from_host(payload).map(NativeEvent::Key),
		10 => {
			let ev: crate::PointerEvent = serde_json::from_slice(payload).ok()?;
			(ev.x.is_finite()
				&& ev.y.is_finite()
				&& ev.local_x.is_finite()
				&& ev.local_y.is_finite()
				&& ev.pressure.is_finite())
			.then_some(NativeEvent::Pointer(ev))
		}
		11 => {
			let Hover { entered } = serde_json::from_slice(payload).ok()?;
			Some(NativeEvent::Hover { entered })
		}
		12 => {
			let ev: crate::WheelEvent = serde_json::from_slice(payload).ok()?;
			(ev.delta_x.is_finite() && ev.delta_y.is_finite()).then_some(NativeEvent::Wheel(ev))
		}
		13 => {
			let Point { x, y } = serde_json::from_slice(payload).ok()?;
			(x.is_finite() && y.is_finite()).then_some(NativeEvent::ContextMenu { x, y })
		}
		14 => {
			let rect: crate::LayoutRect = serde_json::from_slice(payload).ok()?;
			(rect.x.is_finite()
				&& rect.y.is_finite()
				&& rect.width.is_finite()
				&& rect.height.is_finite())
			.then_some(NativeEvent::Layout(rect))
		}
		15 => serde_json::from_slice(payload)
			.ok()
			.map(NativeEvent::Gesture),
		_ => None,
	}
}

/// A scroll payload [`scroll_offsets`] does not read, through the full JSON
/// parser, kept out of [`decode_event`] for the same reason as
/// [`decode_json_event`].
#[inline(never)]
fn scroll_json(payload: &[u8]) -> Option<(f32, f32)> {
	#[derive(Deserialize)]
	struct Scroll {
		x: f32,
		y: f32,
	}

	let Scroll { x, y } = serde_json::from_slice(payload).ok()?;
	Some((x, y))
}

/// Applies controlled-widget proposal rules before application handlers run.
fn normalize_event(element: &Element, event: NativeEvent) -> Option<NativeEvent> {
	match event {
		NativeEvent::Toggle { checked } => (matches!(
			element.kind,
			NativeKind::Switch | NativeKind::Checkbox | NativeKind::Radio
		) && (element.kind != NativeKind::Radio || checked))
			.then_some(event),
		NativeEvent::ValueChange { value } => {
			if element.kind != NativeKind::Slider {
				return None;
			}

			element
				.props
				.slider
				.unwrap_or_default()
				.proposed_value(value)
				.map(|value| NativeEvent::ValueChange { value })
		}
		_ => Some(event),
	}
}

/// Drops the memo entry of a leaf `id` about to show something other than
/// its memo element `committed`, first copying it for a stand-in still on its
/// way to it.
#[cold]
#[inline(never)]
fn release_leaf_memo(
	memos: &mut crate::memo::Memos,
	rescued: &mut HashMap<u64, Element, FastHash>,
	id: i64,
	committed: &Element,
) {
	if let Some(memo) = committed.memo
		&& forget_memo(memos, id, memo.hash()).is_some_and(|kept| crate::memo::claimed(&kept))
	{
		rescued.insert(memo.hash(), committed.clone());
	}
}

/// Drops the memo entry `hash` when it names the node `id`, which committed
/// that memo element. Returns the entry it dropped.
fn forget_memo(memos: &mut crate::memo::Memos, id: i64, hash: u64) -> Option<crate::memo::Kept> {
	// One probe for the usual case, the entry naming `id`; `entry` would
	// also reserve room for an insert this never makes.
	match memos.remove(&hash) {
		Some(kept) if kept.id == id => Some(kept),
		Some(other) => {
			memos.insert(hash, other);
			None
		}
		None => None,
	}
}

/// A region's children, each carrying the key the region gave it in place of
/// any it had: the region's key is the one its updates reuse a child by.
fn keyed_children(produced: Vec<(u64, Element)>) -> Vec<Element> {
	produced
		.into_iter()
		.map(|(key, mut child)| {
			child.keying = child.keying.with_key(key);
			child
		})
		.collect()
}

/// Every node under `parent`, not including it, in the order a build visits
/// them: each node before its children, siblings first to last. The list is
/// the subtree a region replaces, and the order its nodes are deleted in.
fn descendants(tree: &Tree, parent: i64) -> Vec<i64> {
	let mut out = Vec::new();
	let mut stack: Vec<i64> = tree
		.nodes
		.get(&parent)
		.map(|node| node.children.iter().rev().copied().collect())
		.unwrap_or_default();

	while let Some(id) = stack.pop() {
		if let Some(node) = tree.nodes.get(&id) {
			stack.extend(node.children.iter().rev().copied());
		}

		out.push(id);
	}

	out
}

/// How deep `id` sits, the root being one. The guest refuses a tree past 256.
fn depth_of(tree: &Tree, id: i64) -> usize {
	let mut depth = 1;
	let mut current = tree.nodes.get(&id).and_then(|node| node.parent);

	while let Some(id) = current {
		depth += 1;
		current = tree.nodes.get(&id).and_then(|node| node.parent);
	}

	depth
}

/// The codes of the native UI ABI, independent of enum declaration order.
#[inline]
fn kind_code(kind: NativeKind) -> i32 {
	crate::wire::kind_code(kind)
		.unwrap_or_else(|| panic!("custom widget `{kind}` has no native guest ABI code"))
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod wire_tests;
