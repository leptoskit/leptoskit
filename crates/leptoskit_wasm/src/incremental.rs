//! Incremental commits: rebuild only the wire nodes the guest changed since
//! its last commit.
//!
//! The guest already sends only what changed, but assembling the whole wire
//! tree on every commit made a one-label update cost as much as rendering
//! every node. The host now records which nodes changed (`dirty_props`) and
//! which child lists changed (`dirty_structure`), and a commit hands the
//! surface one [`SourcePatch`] per changed region.
//!
//! A `commit` only names the tree to show. The host plans and applies the
//! patches once, when the guest returns, so a turn that commits for each part
//! it changed costs what one commit of all of them does.
//!
//! The committed wire tree is mirrored in [`Committed`], apart from the
//! guest's mutable forest, so widgets pair with wire ids even while the guest
//! holds uncommitted edits.

use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::hash_map::Entry;

use leptoskit_native::Element;
use leptoskit_native::NativeBackend;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeSurface;
use leptoskit_native::SourcePatch;
use leptoskit_yoga::NodeId;

use super::FastHash;
use super::HostNode;
use super::HostState;
use super::HostTrap;
use super::MAX_TREE_DEPTH;
use super::host_trap;

/// The wire tree the surface last committed.
#[derive(Debug, Default)]
pub(super) struct Committed {
	/// The committed root, or `None` before the first commit and after a
	/// patch is rejected, which forces the next commit to be complete.
	pub root: Option<i64>,
	/// Committed child lists. Leaves have no entry.
	pub children: HashMap<i64, Vec<i64>, FastHash>,
	/// The surface node built from each committed wire node, so its length
	/// is the number of committed nodes.
	pub node_by_wire: HashMap<i64, NodeId, FastHash>,
}

impl Committed {
	/// The committed subtree under `from`, in pre-order.
	pub fn pre_order(&self, from: i64) -> Vec<i64> {
		let mut order = Vec::new();
		let mut stack = vec![from];

		while let Some(id) = stack.pop() {
			order.push(id);

			if let Some(children) = self.children.get(&id) {
				stack.extend(children.iter().rev());
			}
		}

		order
	}

	/// Replaces the committed tree with `structure`, a pre-order list of
	/// every node and its children.
	pub fn reset(&mut self, root: i64, structure: Structure) {
		self.root = Some(root);
		self.children.clear();
		self.children.extend(
			structure
				.into_iter()
				.filter(|(_, children)| !children.is_empty()),
		);
	}
}

/// Every node of an assembled subtree and its children, in pre-order.
pub(super) type Structure = Vec<(i64, Vec<i64>)>;

/// The regions of the wire tree changed since the last commit, assembled
/// when the guest committed.
///
/// Each region's element sits in the surface's patch from the start, so it
/// is not moved again on its way there: elements are large.
#[derive(Debug, Default)]
pub(super) struct WirePatches {
	/// Each region's patch, in the order planned.
	pub sources: Vec<SourcePatch>,
	/// Each region's wire identity and structure, in the same order.
	pub regions: Vec<WireRegion>,
}

/// A changed region of the wire tree.
#[derive(Debug)]
pub(super) struct WireRegion {
	pub wire: i64,
	/// For a subtree patch, every assembled node and its children in
	/// pre-order; `None` for a patch of the node alone.
	pub structure: Option<Structure>,
	/// The committed nodes a subtree patch keeps as they are, each sent as
	/// an [`Element::kept`] stand-in rather than assembled.
	pub kept: Vec<i64>,
}

impl WirePatches {
	/// The number of wire nodes the patches render.
	pub fn nodes(&self) -> usize {
		self.regions
			.iter()
			.map(|region| region.structure.as_ref().map_or(1, Vec::len))
			.sum()
	}
}

/// What a patch plan's walk learned of a node's ancestors: how many levels
/// it is below the root, and whether it or a node above it changed its
/// structure. It answers only for the plan whose `stamp` it carries.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Walk {
	stamp: u32,
	depth: usize,
	rebuilt: bool,
}

impl HostState {
	/// Creates `id` if it is new, as a parentless root until it is inserted.
	pub fn ensure_node(&mut self, id: i64) -> &mut HostNode {
		match self.nodes.entry(id) {
			Entry::Occupied(entry) => entry.into_mut(),
			Entry::Vacant(entry) => {
				self.roots.insert(id);
				entry.insert(HostNode::default())
			}
		}
	}

	pub fn clear_dirty(&mut self) {
		for id in self.dirty_props.drain(..) {
			if let Some(node) = self.nodes.get_mut(&id) {
				node.dirty_props = false;
			}
		}

		for id in self.dirty_structure.drain(..) {
			if let Some(node) = self.nodes.get_mut(&id) {
				node.dirty_structure = false;
			}
		}
	}

	/// Plans the patches for a commit of `root`, or `None` when the commit
	/// must assemble the whole tree: nothing is committed yet, the root
	/// changed, or the tree declares accessibility relationships, which
	/// resolve across every node.
	pub fn plan_patches(&mut self, root: i64) -> Result<Option<WirePatches>, HostTrap> {
		if self.committed.root != Some(root) || self.relationships {
			return Ok(None);
		}

		let stamp = self.next_walk_stamp();
		// Each region to patch, and whether it is a subtree. The list is
		// kept between plans for its capacity: a list as long as a screen's
		// rows is a large allocation, which the system allocator makes
		// expensive.
		let mut regions = std::mem::take(&mut self.planned_regions);
		regions.clear();
		let planned = self.plan_regions(root, stamp, &mut regions);
		let patches = planned.and_then(|()| self.patch_regions(&regions));
		self.planned_regions = regions;
		patches
	}

	/// Lists each changed node that can be patched in place, subtrees first,
	/// leaving out those inside a subtree that is rebuilt.
	fn plan_regions(
		&mut self,
		root: i64,
		stamp: u32,
		regions: &mut Vec<(i64, bool)>,
	) -> Result<(), HostTrap> {
		for index in 0..self.dirty_structure.len() {
			let id = self.dirty_structure[index];

			// A region inside a rebuilt subtree is rebuilt with it.
			if self.patch_walk(id, root, stamp)? == Some(false) {
				regions.push((id, true));
			}
		}

		for index in 0..self.dirty_props.len() {
			let id = self.dirty_props[index];

			if !self.nodes.get(&id).is_some_and(|node| node.dirty_structure)
				&& self.patch_walk(id, root, stamp)? == Some(false)
			{
				regions.push((id, false));
			}
		}

		Ok(())
	}

	/// Assembles the patch of each planned region, or `None` when one cannot
	/// be patched in place.
	fn patch_regions(&mut self, regions: &[(i64, bool)]) -> Result<Option<WirePatches>, HostTrap> {
		let mut patches = std::mem::take(&mut self.patch_lists);
		patches.sources.clear();
		patches.regions.clear();
		patches.sources.reserve(regions.len());
		patches.regions.reserve(regions.len());
		// A changed child list keeps the children that did not change, with
		// nothing changed below them, rather than assembling them again.
		let mut changed_below = std::mem::take(&mut self.changed_below);

		// Subtrees come first.
		if regions.first().is_some_and(|&(_, subtree)| subtree) {
			self.mark_changed_below(&mut changed_below);
		}

		for &(id, subtree) in regions {
			// A patchable node is committed. The surface's node is looked up
			// again when the patches apply.
			let Some(&node) = self.committed.node_by_wire.get(&id) else {
				return Ok(None);
			};

			if subtree {
				let (element, structure, kept) =
					self.assemble_subtree(id, true, Some(&changed_below))?;
				patches.sources.push(SourcePatch::Subtree { node, element });
				patches.regions.push(WireRegion {
					wire: id,
					structure: Some(structure),
					kept,
				});
			} else {
				self.charge_node(id)?;
				let wire_node = self.nodes.get(&id);
				let kind = wire_node.and_then(|node| node.kind);
				patches.sources.push(SourcePatch::Node {
					node,
					element: Element::new(kind.unwrap_or(NativeKind::View)),
				});

				if let Some(wire_node) = wire_node {
					let Some(SourcePatch::Node { element, .. }) = patches.sources.last_mut() else {
						unreachable!("a node patch was just planned");
					};
					Self::fill_element(element, id, wire_node, &self.gesture_events)?;
				}
				patches.regions.push(WireRegion {
					wire: id,
					structure: None,
					kept: Vec::new(),
				});
			}

			let (SourcePatch::Node { element, .. } | SourcePatch::Subtree { element, .. }) =
				patches.sources.last().expect("a patch was just planned");

			if !element.is_self_contained() {
				return Ok(None);
			}

			// An invalid region traps the commit, as an invalid tree does,
			// before any widget changes.
			element
				.validate_within(self.button_ancestor(id))
				.map_err(|error| host_trap(error.to_string()))?;
		}

		changed_below.clear();
		self.changed_below = changed_below;
		Ok(Some(patches))
	}

	/// Starts a patch plan: the ancestors a node's [`Walk`] records are only
	/// known for the plan that wrote it.
	fn next_walk_stamp(&mut self) -> u32 {
		self.walk_stamp = self.walk_stamp.wrapping_add(1);

		// A stamp that wrapped could match one written four billion plans
		// ago, so every node forgets.
		if self.walk_stamp == 0 {
			for node in self.nodes.values_mut() {
				node.walk = Walk::default();
			}

			self.walk_stamp = 1;
		}

		self.walk_stamp
	}

	/// Whether `id` can be patched in place: it is committed and its parent
	/// chain reaches `root` within [`MAX_TREE_DEPTH`] levels. If so, also
	/// whether a node above it changed its structure, which rebuilds it.
	///
	/// Patched nodes are mostly siblings and cousins, so every node a walk
	/// passes keeps what it learned for this plan (`stamp`), and the next
	/// walk stops at the first such ancestor instead of climbing to the root
	/// again.
	fn patch_walk(&mut self, id: i64, root: i64, stamp: u32) -> Result<Option<bool>, HostTrap> {
		if !self.committed.node_by_wire.contains_key(&id) || !self.nodes.contains_key(&id) {
			return Ok(None);
		}

		let mut walked = std::mem::take(&mut self.walked);
		walked.clear();
		let reached = self.climb(id, root, stamp, &mut walked);
		let answer = match reached {
			// Levels from the node to the root, and whether the node or one
			// above it changed its structure.
			Ok(Some(Walk { depth, rebuilt, .. })) => {
				let mut walk = Walk {
					stamp,
					depth,
					rebuilt,
				};
				// Whether a node strictly above the start node changed its
				// structure; the root has none above it.
				let mut above = false;

				for &id in walked.iter().rev() {
					let node = self.nodes.get_mut(&id).expect("the walk passed it");
					above = walk.rebuilt;
					walk = Walk {
						stamp,
						depth: walk.depth + 1,
						rebuilt: walk.rebuilt || node.dirty_structure,
					};
					node.walk = walk;
				}

				Ok((walk.depth <= MAX_TREE_DEPTH).then_some(above))
			}
			Ok(None) => Ok(None),
			Err(error) => Err(error),
		};
		self.walked = walked;
		answer
	}

	/// Climbs from `id` until `root` or a node an earlier walk of this plan
	/// passed, charging each level, and returns what that node knows: its
	/// levels to the root and whether it or a node above changed its
	/// structure. Records the nodes passed below it in `walked`, nearest
	/// first.
	fn climb(
		&mut self,
		id: i64,
		root: i64,
		stamp: u32,
		walked: &mut Vec<i64>,
	) -> Result<Option<Walk>, HostTrap> {
		let mut current = id;

		for _ in 0..=MAX_TREE_DEPTH {
			self.budget.charge(8)?;

			if current == root {
				return Ok(Some(Walk {
					stamp,
					depth: 0,
					rebuilt: self
						.nodes
						.get(&root)
						.is_some_and(|node| node.dirty_structure),
				}));
			}

			let Some(node) = self.nodes.get(&current) else {
				return Ok(None);
			};

			if node.walk.stamp == stamp && current != id {
				return Ok(Some(node.walk));
			}

			walked.push(current);

			match node.parent {
				Some(parent) => current = parent,
				None => return Ok(None),
			}
		}

		Ok(None)
	}

	/// The nearest `Button` or `Pressable` above `id`.
	fn button_ancestor(&self, id: i64) -> Option<NativeKind> {
		let mut current = self.nodes.get(&id).and_then(|node| node.parent);

		while let Some(id) = current {
			let Some(node) = self.nodes.get(&id) else {
				break;
			};

			if let Some(kind @ (NativeKind::Button | NativeKind::Pressable)) = node.kind {
				return Some(kind);
			}

			current = node.parent;
		}

		None
	}

	/// Every committed node with a changed node somewhere below it.
	///
	/// A new node's parent is new too, or gained it as a child and changed,
	/// so the committed changes alone reach every such ancestor.
	fn mark_changed_below(&self, below: &mut HashSet<i64, FastHash>) {
		for &id in self.dirty_props.iter().chain(&self.dirty_structure) {
			if !self.committed.node_by_wire.contains_key(&id) {
				continue;
			}

			let mut current = self.nodes.get(&id).and_then(|node| node.parent);

			while let Some(parent) = current {
				if !below.insert(parent) {
					break;
				}

				current = self.nodes.get(&parent).and_then(|node| node.parent);
			}
		}
	}

	/// Whether a patch can keep the committed node `id` as it is: it, and
	/// everything below it, is unchanged since the last commit.
	fn unchanged(&self, id: i64, changed_below: &HashSet<i64, FastHash>) -> bool {
		self.nodes
			.get(&id)
			.is_some_and(|node| !node.dirty_props && !node.dirty_structure)
			&& !changed_below.contains(&id)
			&& self.committed.node_by_wire.contains_key(&id)
	}

	fn charge_node(&mut self, id: i64) -> Result<(), HostTrap> {
		let bytes = self.nodes.get(&id).map_or(0, |node| node.property_bytes);
		self.budget.charge(256 + bytes)
	}

	/// Fills `element`, new and of the node's kind, from the wire node `id`,
	/// without its children. Elements are large, so each is filled where it
	/// will stay instead of being built and moved there.
	fn fill_element(
		element: &mut Element,
		id: i64,
		node: &HostNode,
		gesture_sink: &std::sync::Arc<
			std::sync::Mutex<Vec<(i64, leptoskit_native::GestureCallbackEvent)>>,
		>,
	) -> Result<(), HostTrap> {
		// The wire id is the guest node's identity: keyed by it, a child the
		// guest moved keeps its widget instead of rebinding its neighbour's.
		element.set_key(id);
		element.props = node.wire.props.clone();
		element.style = node.wire.style.clone();

		if !node.wire.class.is_empty() {
			element
				.try_add_class(&node.wire.class)
				.map_err(|error| host_trap(format!("node {id}: {error}")))?;
		}

		if node.wire.observes_layout {
			element.observe_layout();
		}

		if let Some(spec) = &node.wire.gesture {
			let sink = std::sync::Arc::clone(gesture_sink);
			let emit: std::sync::Arc<dyn Fn(u32, leptoskit_native::GestureEvent) + Send + Sync> =
				std::sync::Arc::new(move |recognizer_id, event| {
					if let Ok(mut pending) = sink.lock() {
						pending.push((
							id,
							leptoskit_native::GestureCallbackEvent {
								recognizer_id,
								event,
							},
						));
					}
				});
			let gesture = leptoskit_native::Gesture::from_spec(spec, &emit).ok_or_else(|| {
				host_trap(format!(
					"node {id}: gesture specification exceeds depth or node limits"
				))
			})?;
			element.set_gesture(gesture);
		}

		Ok(())
	}

	/// Assembles the subtree under `root` with its structure in pre-order,
	/// charging the render budget for each node. The traversal uses heap
	/// storage so an invalid tree is rejected without recursing through its
	/// untrusted depth.
	///
	/// Each element is built when its node is reached and goes into its
	/// parent once its own children are in, so it moves a few times however
	/// large the subtree. Elements are large, and building every one before
	/// assembling any moved each through two growing lists.
	///
	/// With `changed_below`, a child that is [`unchanged`](Self::unchanged)
	/// becomes an [`Element::kept`] stand-in and is listed in the returned
	/// `Vec` instead of being assembled.
	pub fn assemble_subtree(
		&mut self,
		root: i64,
		charge: bool,
		changed_below: Option<&HashSet<i64, FastHash>>,
	) -> Result<(Element, Structure, Vec<i64>), HostTrap> {
		let mut structure: Structure = Vec::new();
		let mut kept = Vec::new();
		// The path from the root to the node being built: each element still
		// taking children, its entry in `structure`, how many it has, and
		// whether it was committed, so that its children may be kept.
		let mut open: Vec<(Element, usize, usize, bool)> = Vec::new();
		let mut next = Some(root);

		loop {
			if let Some(id) = next.take() {
				let committed_parent = open.last().is_some_and(|(.., committed)| *committed);

				if committed_parent
					&& let Some(changed_below) = changed_below
					&& self.unchanged(id, changed_below)
				{
					let kind = self.nodes[&id].kind.unwrap_or(NativeKind::View);
					let (parent, ..) = open.last_mut().expect("a committed parent is open");
					parent.children.push(Element::kept(kind, id));
					kept.push(id);
					continue;
				}

				if open.len() >= MAX_TREE_DEPTH {
					return Err(host_trap(format!(
						"the committed tree is deeper than {MAX_TREE_DEPTH} levels"
					)));
				}

				// Below a new node every node is new too, and nothing is kept.
				let committed = changed_below.is_some()
					&& (open.is_empty() || committed_parent)
					&& self.committed.node_by_wire.contains_key(&id);
				let node = self.nodes.get(&id);
				let kind = node.and_then(|node| node.kind);
				let children = node.map_or_else(Vec::new, |node| node.children.clone());
				let count = children.len();
				structure.push((id, children));
				open.push((
					Element::new(kind.unwrap_or(NativeKind::View)),
					structure.len() - 1,
					0,
					committed,
				));
				let (element, ..) = open.last_mut().expect("the node was just opened");
				element.children.reserve_exact(count);

				if let Some(node) = node {
					Self::fill_element(element, id, node, &self.gesture_events)?;
				}

				if charge {
					let bytes = node.map_or(0, |node| node.property_bytes);
					self.budget.charge(256 + bytes)?;
				}
			}

			let (_, entry, taken, _) = open.last_mut().expect("the root is open until it closes");
			let children = &structure[*entry].1;

			if let Some(&child) = children.get(*taken) {
				*taken += 1;
				next = Some(child);
				continue;
			}

			let (element, ..) = open.pop().expect("the element is open");

			match open.last_mut() {
				Some((parent, ..)) => parent.children.push(element),
				None => return Ok((element, structure, kept)),
			}
		}
	}
}

/// Hands planned patches to the surface. Returns `Ok(false)`, with nothing
/// changed, when the surface asks for a complete commit instead.
pub(super) fn apply<B: NativeBackend>(
	surface: &mut NativeSurface<B>,
	state: &mut HostState,
	patches: WirePatches,
) -> Result<bool, HostTrap> {
	let WirePatches {
		mut sources,
		mut regions,
	} = patches;
	let mut planned = Vec::with_capacity(regions.len());

	for (source, region) in sources.iter_mut().zip(&regions) {
		let Some(&committed) = state.committed.node_by_wire.get(&region.wire) else {
			return Ok(false);
		};
		let (SourcePatch::Node { node, .. } | SourcePatch::Subtree { node, .. }) = source;
		*node = committed;
		planned.push(committed);
	}

	let held = surface.pressed().is_some();
	let Some(replaced) = surface
		.try_patch_from(&mut sources)
		.map_err(|error| host_trap(error.to_string()))?
	else {
		return Ok(false);
	};

	for ((region, before), after) in regions.drain(..).zip(planned).zip(replaced) {
		let WireRegion {
			wire,
			structure,
			kept,
		} = region;

		match structure {
			Some(structure) if !kept.is_empty() => {
				remap_patched(surface, state, wire, after, structure, &kept);
			}
			Some(structure) => {
				for old in state.committed.pre_order(wire) {
					state.committed.children.remove(&old);
					unmap(state, old);
				}

				let order: Vec<i64> = structure.iter().map(|(id, _)| *id).collect();
				state.committed.children.extend(
					structure
						.into_iter()
						.filter(|(_, children)| !children.is_empty()),
				);
				map_subtree(surface, state, after, &order);
			}
			// A node that kept its widget keeps every widget below it.
			None if before == after => {}
			None => {
				let order = state.committed.pre_order(wire);

				for &old in &order {
					unmap(state, old);
				}

				map_subtree(surface, state, after, &order);
			}
		}
	}

	// A held control is resolved by a complete commit, which can rebuild
	// widgets anywhere along its path.
	if held {
		super::resync(surface, state);
	}

	state.patch_lists = WirePatches { sources, regions };
	Ok(true)
}

/// Records a subtree patch that kept some committed subtrees: the nodes it
/// assembled pair with the surface nodes now at their places, the kept
/// subtrees keep their pairs, and the nodes it dropped lose theirs.
fn remap_patched<B: NativeBackend>(
	surface: &NativeSurface<B>,
	state: &mut HostState,
	wire: i64,
	node: NodeId,
	structure: Structure,
	kept: &[i64],
) {
	let kept: HashSet<i64, FastHash> = kept.iter().copied().collect();
	let mut pending = vec![wire];

	while let Some(old) = pending.pop() {
		if kept.contains(&old) {
			continue;
		}

		if let Some(children) = state.committed.children.remove(&old) {
			pending.extend(children);
		}

		unmap(state, old);
	}

	// `structure` lists the assembled nodes in pre-order, which a walk of the
	// surface that steps over the kept subtrees meets in the same order.
	let mut assembled = structure.into_iter();
	let mut pending = vec![(node, wire)];

	while let Some((node, wire)) = pending.pop() {
		if kept.contains(&wire) {
			continue;
		}

		let (id, children) = assembled
			.next()
			.expect("every surface node outside a kept subtree was assembled");
		debug_assert_eq!(id, wire, "surface and wire tree diverged");
		state.set_wire_by_node(node.index(), wire);
		state.committed.node_by_wire.insert(wire, node);

		let nodes = surface.children(node);
		debug_assert_eq!(
			nodes.len(),
			children.len(),
			"surface and wire tree diverged"
		);
		pending.extend(nodes.iter().copied().zip(children.iter().copied()).rev());

		if !children.is_empty() {
			state.committed.children.insert(wire, children);
		}
	}
}

fn unmap(state: &mut HostState, wire: i64) {
	if let Some(node) = state.committed.node_by_wire.remove(&wire) {
		state.clear_wire_by_node(node.index(), wire);
	}
}

/// Pairs the surface subtree under `node` with wire ids in pre-order.
fn map_subtree<B: NativeBackend>(
	surface: &NativeSurface<B>,
	state: &mut HostState,
	node: NodeId,
	order: &[i64],
) {
	let mut wires = order.iter().copied();
	let mut stack = vec![node];

	while let Some(node) = stack.pop() {
		let wire = wires.next().expect("surface and wire tree diverged");
		state.set_wire_by_node(node.index(), wire);
		state.committed.node_by_wire.insert(wire, node);
		stack.extend(surface.children(node).iter().rev());
	}

	debug_assert!(wires.next().is_none(), "surface and wire tree diverged");
}
