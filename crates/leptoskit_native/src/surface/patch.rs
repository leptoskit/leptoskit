//! Incremental commits: replace parts of the source tree and reconcile only
//! those parts, instead of resolving and diffing the whole tree.
//!
//! A host that knows which nodes changed since its last commit, such as the
//! wasm runtime, hands the surface one patch per changed node. Each patch is
//! resolved under its parent's committed props and reconciled in place, so a
//! commit that changes one label in a thousand rows costs one label.

use leptoskit_yoga::NodeId;

use super::NativeSurface;
use super::ShadowNode;
use crate::backend::MutationList;
use crate::backend::NativeBackend;
use crate::controls::ControlTreeError;
use crate::element::Element;
use crate::element::InheritedProps;
use crate::element::Pointed;
use crate::props::NativeKind;
use crate::tailwind::StyleContext;

/// One change to a committed tree, for [`NativeSurface::try_patch`].
#[derive(Debug)]
pub enum SourcePatch {
	/// Replaces a node's kind, style, props, classes, and handlers, keeping
	/// its children. The element's own children are ignored.
	Node {
		/// The committed node.
		node: NodeId,
		/// Its replacement.
		element: Element,
	},
	/// Replaces a node and everything below it, but for the children given
	/// as [`Element::kept`] stand-ins: those keep their committed subtrees,
	/// widgets included, wherever the new child list puts them.
	Subtree {
		/// The committed node.
		node: NodeId,
		/// Its replacement, children included.
		element: Element,
	},
}

impl SourcePatch {
	fn node(&self) -> NodeId {
		match self {
			Self::Node { node, .. } | Self::Subtree { node, .. } => *node,
		}
	}

	fn is_subtree(&self) -> bool {
		matches!(self, Self::Subtree { .. })
	}

	fn element_mut(&mut self) -> &mut Element {
		match self {
			Self::Node { element, .. } | Self::Subtree { element, .. } => element,
		}
	}
}

impl<B: NativeBackend> NativeSurface<B> {
	/// Commits changes to parts of the committed tree, resolving and diffing
	/// only those parts.
	///
	/// Returns the committed node at each patch's position afterwards, in the
	/// order given: a patch that changes a node's widget kind or role rebuilds
	/// it under a new id. Returns `Ok(None)`, leaving everything untouched,
	/// when the change cannot be applied in place and the caller should
	/// commit the whole tree with [`Self::try_set_owned_root`] instead: no
	/// tree is committed, a patched node is not committed, one patch lies
	/// inside another's subtree, or the tree declares accessibility
	/// relationships (ids, id references, radio groups, live regions), which
	/// resolve across the whole tree.
	///
	/// An invalid patch is rejected before anything changes, as
	/// [`Self::try_set_root`] rejects an invalid tree.
	pub fn try_patch(
		&mut self,
		mut patches: Vec<SourcePatch>,
	) -> Result<Option<Vec<NodeId>>, ControlTreeError> {
		self.try_patch_from(&mut patches)
	}

	/// Commits `patches` as [`Self::try_patch`] does, then empties the list
	/// and keeps its capacity, so a host that patches every frame reuses one
	/// list of large elements rather than allocating it each time.
	pub fn try_patch_from(
		&mut self,
		patches: &mut Vec<SourcePatch>,
	) -> Result<Option<Vec<NodeId>>, ControlTreeError> {
		let answer = self.patch_in_place(patches);
		patches.clear();
		answer
	}

	fn patch_in_place(
		&mut self,
		patches: &mut [SourcePatch],
	) -> Result<Option<Vec<NodeId>>, ControlTreeError> {
		if self.source.is_none() || self.root.is_none() || self.relationships {
			return Ok(None);
		}

		let mut paths = Vec::with_capacity(patches.len());

		for patch in patches.iter() {
			let node = patch.node();

			if !self.is_committed(node) {
				return Ok(None);
			}

			paths.push(self.path_to(node));
		}

		// Patches apply in tree order, ancestors first, so a parent's
		// resolved props are settled before a patch below it resolves
		// against them; they answer in the order given, since a caller pairs
		// each answer with the patch it sent. Elements are large, so the
		// patches stay where they are and only their indices sort.
		let mut order: Vec<usize> = (0..patches.len()).collect();
		order.sort_by(|&left, &right| paths[left].cmp(&paths[right]));

		if order.windows(2).any(|pair| {
			patches[pair[0]].is_subtree() && paths[pair[1]].starts_with(&paths[pair[0]])
		}) {
			return Ok(None);
		}

		let source = self.source.as_ref().expect("checked above");
		// Whether each patch, in tree order, replaces its node's children.
		let mut replaces = Vec::with_capacity(order.len());
		// Each subtree patch that holds kept children, by its place in
		// `order`, and the committed node it replaces.
		let mut splices: Vec<(usize, NodeId)> = Vec::new();

		for (at, &index) in order.iter().enumerate() {
			let path = &paths[index];
			let current = source_at(source, path);

			// A stand-in must name a child its committed parent holds.
			if let SourcePatch::Subtree { element, .. } = &patches[index]
				&& holds_kept(element)
			{
				if !keeps_committed(current, element) {
					return Ok(None);
				}

				splices.push((at, self.node_at(path)));
			}

			let (subtree, element) = match &mut patches[index] {
				// A different kind changes what its children may be, so the
				// node is replaced along with them.
				SourcePatch::Node { element, .. } if element.kind != current.kind => {
					element.children.clone_from(&current.children);
					(true, element)
				}

				SourcePatch::Node { element, .. } => {
					element.children = Vec::new();
					(false, element)
				}
				SourcePatch::Subtree { element, .. } => (true, element),
			};

			if !element.is_self_contained() {
				return Ok(None);
			}

			element.validate_within(button_ancestor(source, path))?;
			replaces.push(subtree);
		}

		let source = self.source.as_mut().expect("checked above");

		for (at, &index) in order.iter().enumerate() {
			let target = source_at_mut(source, &paths[index]);
			let element = patches[index].element_mut();

			if replaces[at] {
				// The patch keeps what it replaced.
				std::mem::swap(target, element);

				if let Some(&(_, node)) = splices.iter().find(|(spliced, _)| *spliced == at) {
					splice_kept(element, target, node, &self.shadows, &mut self.kept);
				}
			} else {
				target.replace_own(element);
			}
		}

		// A held control resolves along its path through the whole tree; a
		// full commit of the patched source keeps that one rule in one place.
		// A new appearance on the root changes `dark:` everywhere.
		if self.pressed.is_some() || self.adopt_root_appearance() {
			self.kept.clear();
			self.commit_source();
		} else {
			self.reconcile_patches(
				order
					.iter()
					.zip(&replaces)
					.map(|(&index, &subtree)| (&paths[index], subtree)),
			);
			self.kept.clear();
		}

		Ok(Some(paths.iter().map(|path| self.node_at(path)).collect()))
	}

	/// Resolves and reconciles each patched position of the updated source.
	fn reconcile_patches<'a>(&mut self, patches: impl Iterator<Item = (&'a Vec<usize>, bool)>) {
		let Some(root_source) = self.source.take() else {
			return;
		};
		let context = StyleContext {
			viewport: self.viewport,
			dark: self.dark,
			safe_area: self.safe_area,
			active: false,
			hover: false,
		};
		let mut mutations = MutationList::new();
		let mut resolved_subtrees: Vec<&Vec<usize>> = Vec::new();

		for (path, subtree) in patches {
			if resolved_subtrees
				.iter()
				.any(|resolved| path.starts_with(resolved))
			{
				continue;
			}

			let id = self.node_at(path);
			let parent = self.shadows[id.index()]
				.parent
				.map(|parent| InheritedProps::from_props(&self.shadows[parent.index()].props))
				.unwrap_or_default();
			let source = source_at(&root_source, path);

			if !subtree {
				self.record_element_context_flags(source);
				let own = source.resolve_own_into(&context, parent, None);

				if self.keeps_identity_parts(id, own.kind, &own.props)
					&& !Element::inherited_differs(&self.shadows[id.index()].props, &own.props)
				{
					self.update_own_resolved(id, own, source, &mut mutations);
					continue;
				}
			}

			let replaced =
				self.update_source_node(id, source, &context, parent, None, &mut mutations);

			if self.root == Some(id) {
				self.root = Some(replaced);
			}

			resolved_subtrees.push(path);
		}

		self.source = Some(root_source);
		self.apply_and_lay_out(mutations);
		self.restyle_hovered();
	}

	/// Resolves one element again with what the pointer does to it now.
	/// Hovering changes only colors, opacity, and the cursor, so its subtree
	/// is all that can look different.
	pub(super) fn restyle_pointed(&mut self, id: NodeId) {
		let mut mutations = MutationList::new();
		self.resolve_pointed(id, &mut mutations);

		// Elements inside it resolved as if nothing pointed at them, because
		// a color they inherit may have changed.
		for inner in self.hovered.clone() {
			if inner != id && self.path_to(inner).starts_with(&self.path_to(id)) {
				self.resolve_pointed(inner, &mut mutations);
			}
		}

		if !mutations.is_empty() {
			self.apply_and_lay_out(mutations);
		}
	}

	/// Puts `hover:` utilities back after a commit, which resolves every
	/// element it touches as if no pointer were over it. Elements that left
	/// the tree, or were disabled or hidden, stop being hovered: a backend
	/// reports no leave for a widget that is gone.
	pub(super) fn restyle_hovered(&mut self) {
		if self.hovered.is_empty() {
			return;
		}

		let mut hovered = std::mem::take(&mut self.hovered);
		hovered.retain(|&id| self.is_committed(id) && self.event_path_is_active(id));
		hovered.sort_by_key(|&id| self.path_to(id).len());
		self.hovered = hovered;
		let mut mutations = MutationList::new();

		for id in self.hovered.clone() {
			self.resolve_pointed(id, &mut mutations);
		}

		if !mutations.is_empty() {
			self.apply_and_lay_out(mutations);
		}
	}

	/// Resolves `id` as [`Self::hovered`] and [`Self::pressed`] say, and its
	/// subtree too when that changes something its children inherit.
	fn resolve_pointed(&mut self, id: NodeId, out: &mut MutationList) {
		let path = self.path_to(id);
		let Some(root_source) = self.source.take() else {
			return;
		};
		let source = source_at(&root_source, &path);
		let context = StyleContext {
			viewport: self.viewport,
			dark: self.dark,
			safe_area: self.safe_area,
			active: false,
			hover: false,
		};
		let parent = self.shadows[id.index()]
			.parent
			.map(|parent| InheritedProps::from_props(&self.shadows[parent.index()].props))
			.unwrap_or_default();
		let pointed = Some(Pointed {
			path: &[],
			pressed: self.pressed == Some(id),
			hovered: self.hovered.contains(&id),
		});
		let own = source.resolve_own_into(&context, parent, pointed);

		if Element::inherited_differs(&self.shadows[id.index()].props, &own.props) {
			self.update_source_node(id, source, &context, parent, pointed, out);
		} else {
			self.update_own_resolved(id, own, source, out);
		}

		self.source = Some(root_source);
	}

	/// The committed node at a child-index path from the root.
	fn node_at(&self, path: &[usize]) -> NodeId {
		path.iter().fold(
			self.root.expect("a committed tree has a root"),
			|node, &index| self.shadows[node.index()].children[index],
		)
	}

	/// Whether a direct-native render can open [`crate::memo::begin`] against
	/// the committed tree and skip rebuilding unchanged memoized subtrees.
	pub(crate) fn can_keep_memos(&self) -> bool {
		self.has_memos
			&& self.root.is_some()
			&& self.source.is_some()
			&& !self.relationships
			&& self.pressed.is_none()
	}

	/// Collects the memoized elements currently committed in this surface for
	/// [`crate::memo::begin`].
	pub(crate) fn collect_memos(&self) -> crate::memo::Memos {
		let mut memos = crate::memo::Memos::with_hasher(crate::hash::FastHash::new());
		let Some(source) = self.source.as_ref() else {
			return memos;
		};
		let mut stack = vec![source];

		while let Some(element) = stack.pop() {
			if let Some(shown) = element.shown_memo() {
				memos.insert(
					shown.hash,
					crate::memo::Kept {
						id: 0,
						kind: shown.kind,
						keying: shown.keying,
						bound: false,
						claimed: 0,
					},
				);
			}

			stack.extend(element.children.iter());
		}

		memos
	}

	/// Commits a tree that may hold [`Element::is_kept`] stand-ins produced
	/// under [`crate::memo::begin`], splicing their committed subtrees back in
	/// and skipping reconciliation for unchanged nodes.
	///
	/// Returns `Ok(false)`, leaving the surface untouched, when a stand-in
	/// cannot be matched in the committed tree so the caller should rebuild
	/// once without memo skipping.
	pub(crate) fn try_set_owned_root_with_memos(
		&mut self,
		mut element: Element,
	) -> Result<bool, ControlTreeError> {
		if !self.can_keep_memos() {
			if element.is_kept() || holds_kept(&element) {
				return Ok(false);
			}

			self.try_set_owned_root(element)?;
			return Ok(true);
		}

		let previous = self.source.as_ref().expect("checked in can_keep_memos");

		if !can_splice_memos(previous, &element) {
			return Ok(false);
		}

		element.validate()?;
		let mut previous = self.source.take().expect("checked in can_keep_memos");
		let root = self.root.expect("checked in can_keep_memos");
		self.kept.clear();
		splice_memos(
			&mut previous,
			&mut element,
			root,
			&self.shadows,
			&mut self.kept,
		);
		self.source = Some(element);

		if self.adopt_root_appearance() {
			self.kept.clear();
			self.commit_source();
			return Ok(true);
		}

		if self.kept.contains(&root) {
			self.kept.clear();
			return Ok(true);
		}

		self.commit_source();
		self.kept.clear();
		Ok(true)
	}
}

/// Read-only check that every [`Element::is_kept`] stand-in in `next` matches
/// a committed element of the same kind and memo hash in `previous`.
fn can_splice_memos(previous: &Element, next: &Element) -> bool {
	let mut pending = vec![(Some(previous), next)];

	while let Some((previous, next)) = pending.pop() {
		if next.is_kept() {
			let Some(previous) = previous else {
				return false;
			};

			if previous.is_kept()
				|| previous.kind != next.kind
				|| previous.memo_hash().is_none()
				|| previous.memo_hash() != next.memo_hash()
			{
				return false;
			}

			continue;
		}

		if next.children.is_empty() {
			continue;
		}

		let Some(previous) = previous.filter(|previous| previous.kind == next.kind) else {
			pending.extend(next.children.iter().map(|child| (None, child)));
			continue;
		};

		let keyed = next
			.children
			.iter()
			.any(|child| child.keying.key().is_some())
			|| previous
				.children
				.iter()
				.any(|child| child.keying.key().is_some());

		if keyed {
			let committed: std::collections::HashMap<
				std::num::NonZeroU64,
				&Element,
				crate::hash::FastHash,
			> = previous
				.children
				.iter()
				.filter_map(|child| child.keying.key().map(|key| (key, child)))
				.collect();

			for child in &next.children {
				let before = child
					.keying
					.key()
					.and_then(|key| committed.get(&key).copied());
				pending.push((before, child));
			}
		} else {
			for (index, child) in next.children.iter().enumerate() {
				pending.push((previous.children.get(index), child));
			}
		}
	}

	true
}

/// Swaps committed elements from `previous` into every [`Element::is_kept`]
/// stand-in in `next` and records their committed [`NodeId`]s in `kept`.
fn splice_memos(
	previous: &mut Element,
	next: &mut Element,
	root: NodeId,
	shadows: &[ShadowNode],
	kept: &mut std::collections::HashSet<NodeId, crate::hash::FastHash>,
) {
	let mut pending = vec![(previous, next, root)];

	while let Some((previous, next, node)) = pending.pop() {
		if next.is_kept() {
			std::mem::swap(next, previous);
			kept.insert(node);
			continue;
		}

		if next.kind != prev_kind(previous)
			|| next.children.is_empty()
			|| previous.children.is_empty()
		{
			continue;
		}

		let keyed = next
			.children
			.iter()
			.any(|child| child.keying.key().is_some())
			|| previous
				.children
				.iter()
				.any(|child| child.keying.key().is_some());

		if keyed {
			let mut committed: std::collections::HashMap<
				std::num::NonZeroU64,
				(&mut Element, NodeId),
				crate::hash::FastHash,
			> = previous
				.children
				.iter_mut()
				.zip(&shadows[node.index()].children)
				.filter_map(|(child, &id)| child.keying.key().map(|key| (key, (child, id))))
				.collect();

			for child in &mut next.children {
				let Some(key) = child.keying.key() else {
					continue;
				};
				let Some((before, id)) = committed.remove(&key) else {
					continue;
				};
				pending.push((before, child, id));
			}
		} else {
			for ((before, &id), child) in previous
				.children
				.iter_mut()
				.zip(&shadows[node.index()].children)
				.zip(&mut next.children)
			{
				pending.push((before, child, id));
			}
		}
	}
}

#[inline]
const fn prev_kind(element: &Element) -> NativeKind {
	element.kind
}

/// Whether `element` holds an [`Element::kept`] stand-in anywhere below it.
///
/// It recurses as deep as the tree, as reconciling the tree does.
fn holds_kept(element: &Element) -> bool {
	element
		.children
		.iter()
		.any(|child| child.is_kept() || holds_kept(child))
}

/// Whether each [`Element::kept`] stand-in in `next` names a child of the
/// same kind that its parent held in `previous`, the committed source `next`
/// replaces: a parent is matched to its committed self by key.
fn keeps_committed(previous: &Element, next: &Element) -> bool {
	let mut pending = vec![(Some(previous), next)];

	while let Some((previous, next)) = pending.pop() {
		let Some(previous) = previous else {
			// A new element can only hold new children.
			if next.children.iter().any(Element::is_kept) {
				return false;
			}

			pending.extend(next.children.iter().map(|child| (None, child)));
			continue;
		};

		if next.children.is_empty() {
			continue;
		}

		let committed: std::collections::HashMap<
			std::num::NonZeroU64,
			&Element,
			crate::hash::FastHash,
		> = previous
			.children
			.iter()
			.filter_map(|child| child.keying.key().map(|key| (key, child)))
			.collect();

		for child in &next.children {
			let before = child
				.keying
				.key()
				.and_then(|key| committed.get(&key).copied());

			if child.is_kept() {
				if before.is_none_or(|before| before.kind != child.kind || before.is_kept()) {
					return false;
				}
			} else {
				// A child of another kind is built anew, below it too.
				pending.push((before.filter(|before| before.kind == child.kind), child));
			}
		}
	}

	true
}

/// Puts back in `next`, in place of each [`Element::kept`] stand-in, the
/// committed child it names from `previous`, the committed source at `node`,
/// and records the committed nodes of those children in `kept`.
/// [`keeps_committed`] checked that each stand-in names a child.
fn splice_kept(
	previous: &mut Element,
	next: &mut Element,
	node: NodeId,
	shadows: &[ShadowNode],
	kept: &mut std::collections::HashSet<NodeId, crate::hash::FastHash>,
) {
	let mut pending = vec![(previous, next, node)];

	while let Some((previous, next, node)) = pending.pop() {
		if next.children.is_empty() || previous.children.is_empty() {
			continue;
		}

		// The committed source and its nodes hold their children in the same
		// order. Elements are large, so they swap in place rather than move
		// through a map.
		let mut committed: std::collections::HashMap<
			std::num::NonZeroU64,
			(&mut Element, NodeId),
			crate::hash::FastHash,
		> = previous
			.children
			.iter_mut()
			.zip(&shadows[node.index()].children)
			.filter_map(|(child, &id)| child.keying.key().map(|key| (key, (child, id))))
			.collect();

		for child in &mut next.children {
			let Some(key) = child.keying.key() else {
				continue;
			};
			let Some((before, id)) = committed.remove(&key) else {
				continue;
			};

			if child.is_kept() {
				std::mem::swap(child, before);
				kept.insert(id);
			} else if before.kind == child.kind {
				pending.push((before, child, id));
			}
		}
	}
}

fn source_at<'a>(root: &'a Element, path: &[usize]) -> &'a Element {
	path.iter()
		.fold(root, |element, &index| &element.children[index])
}

fn source_at_mut<'a>(root: &'a mut Element, path: &[usize]) -> &'a mut Element {
	path.iter()
		.fold(root, |element, &index| &mut element.children[index])
}

/// The nearest `Button` or `Pressable` above the element at `path`.
fn button_ancestor(root: &Element, path: &[usize]) -> Option<NativeKind> {
	let mut element = root;
	let mut found = None;

	for &index in path {
		if matches!(element.kind, NativeKind::Button | NativeKind::Pressable) {
			found = Some(element.kind);
		}

		element = &element.children[index];
	}

	found
}
