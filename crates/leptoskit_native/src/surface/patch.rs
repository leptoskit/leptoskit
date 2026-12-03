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
	}

	/// The committed node at a child-index path from the root.
	fn node_at(&self, path: &[usize]) -> NodeId {
		path.iter().fold(
			self.root.expect("a committed tree has a root"),
			|node, &index| self.shadows[node.index()].children[index],
		)
	}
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
