//! Reconciles source elements into the existing shadow tree and mutation
//! stream.

use leptoskit_yoga::NodeId;
use leptoskit_yoga::Style;

use super::HitArea;
use super::NativeSurface;
use super::ShadowNode;
use super::measured_content;
use crate::backend::Mutation;
use crate::backend::MutationList;
use crate::backend::NativeBackend;
use crate::element::Element;
use crate::element::InheritedProps;
use crate::element::Pointed;
use crate::element::ResolvedOwn;
use crate::props::NativeKind;
use crate::props::NativeProps;
use crate::tailwind::StyleContext;

impl<B: NativeBackend> NativeSurface<B> {
	pub(super) fn commit_source(&mut self) {
		self.adopt_root_appearance();

		let Some(source) = self.source.take() else {
			return;
		};
		// The held node's path in the committed tree names its element in
		// the new source: children match by position, and a keyed child that
		// moved is followed by its previous position as its parent reconciles.
		let held = self
			.pressed
			.filter(|&id| self.is_committed(id))
			.map(|id| self.path_to(id));
		let context = self.style_context();
		if self.kept.is_empty() {
			self.uses_viewport = false;
			self.uses_safe_area = false;
			self.uses_dark = false;
			self.has_memos = false;
		}

		let mut mutations = if self.root.is_none() {
			let count = count_nodes(&source);
			self.reserve_nodes(count);
			MutationList::with_capacity(count.saturating_mul(2))
		} else {
			MutationList::new()
		};
		let pointed = held.as_deref().map(|path| Pointed {
			path,
			pressed: true,
			hovered: false,
		});
		let new_root = if source.tree_declares_relationships() {
			self.record_tree_context_flags(&source);

			let (element, relationships) = source.resolved_tracking(&context, pointed);
			self.relationships = relationships;

			match self.root {
				None => self.build_subtree_owned(None, element, &mut mutations),
				Some(root) => self.update_node_owned(root, element, &mut mutations),
			}
		} else {
			self.relationships = false;

			match self.root {
				None => self.build_source_subtree(
					None,
					&source,
					&context,
					InheritedProps::default(),
					pointed,
					&mut mutations,
				),
				Some(root) => self.update_source_node(
					root,
					&source,
					&context,
					InheritedProps::default(),
					pointed,
					&mut mutations,
				),
			}
		};

		self.source = Some(source);
		self.root = Some(new_root);
		self.apply_and_lay_out(mutations);

		// A held control that was replaced, removed, disabled, or hidden by
		// this commit is no longer pressed, and no release will arrive for a
		// replacement built in its slot. Render that slot unpressed.
		if let Some(id) = self.pressed
			&& (!self.is_committed(id) || !self.event_path_is_active(id))
		{
			self.pressed = None;
			self.commit_source();
			return;
		}

		self.restyle_hovered();
	}

	/// Records whether `element` depends on viewport, safe area, dark mode, or
	/// carries a memo hash.
	#[inline]
	pub(super) fn record_element_context_flags(&mut self, element: &Element) {
		self.uses_viewport |=
			element.classes().uses_viewport() || element.kind == NativeKind::Modal;
		self.uses_safe_area |= element.classes().uses_safe_area();
		self.uses_dark |= element.classes().uses_dark();
		self.has_memos |= element.memo_hash().is_some();
	}

	/// Records context dependency flags across an entire subtree.
	pub(super) fn record_tree_context_flags(&mut self, element: &Element) {
		self.record_element_context_flags(element);

		for child in &element.children {
			self.record_tree_context_flags(child);
		}
	}

	/// Marks `id` and its ancestors as having layout-independent metadata
	/// changes (structure, inert, clip, or overlay state) so the next
	/// `collect_frames` walk recomputes their hit areas and overlay list.
	#[inline]
	pub(super) fn mark_meta_dirty(&mut self, id: NodeId) {
		let mut current = Some(id);

		while let Some(node) = current {
			let idx = node.index();

			if self.meta_dirty[idx] {
				break;
			}

			self.meta_dirty[idx] = true;
			current = self.shadows[idx].parent;
		}
	}

	/// Hands a reconciled batch to the backend, lays out and pushes the
	/// changed frames, and finally returns torn-down slots to the layout
	/// arena's free list so future commits can reuse them without ever
	/// aliasing a `Delete` and `Create` in the same commit.
	pub(super) fn apply_and_lay_out(&mut self, mutations: MutationList) {
		#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
		let mutations = self.sync_rive(mutations);
		#[cfg(feature = "devtools")]
		let source_start = std::time::Instant::now();
		#[cfg(feature = "devtools")]
		let mutation_count = mutations.len();
		self.backend.apply_owned(mutations);
		#[cfg(feature = "devtools")]
		self.devtools.source(mutation_count, source_start);

		self.commit_layout();
		self.recycle_deleted_nodes();
	}

	fn recycle_deleted_nodes(&mut self) {
		for id in self.pending_free.drain(..) {
			self.yoga.free_node(id);
		}
	}

	fn reserve_nodes(&mut self, additional: usize) {
		self.yoga.reserve(additional);
		let grow = additional.saturating_sub(self.yoga.free_slot_count());
		self.shadows.reserve(grow);
		self.frames.reserve(grow);
		self.hit_areas.reserve(grow);
		self.meta_dirty.reserve(grow);
		self.subtree_has_overlay.reserve(grow);
	}

	pub(super) fn allocate(&mut self, kind: NativeKind) -> NodeId {
		let id = self.yoga.create_node();
		let idx = id.index();
		let fresh = ShadowNode {
			kind,
			props: NativeProps::default(),
			handlers: Vec::new(),
			gesture: None,
			observes_layout: false,
			children: Vec::new(),
			parent: None,
			key: None,
			text_cache: None,
			#[cfg(feature = "devtools")]
			source: None,
			#[cfg(feature = "devtools")]
			component: None,
			#[cfg(feature = "devtools")]
			classes: Vec::new(),
		};

		if idx < self.shadows.len() {
			self.shadows[idx] = fresh;
			self.frames[idx] = None;
			self.hit_areas[idx] = HitArea::DETACHED;
			self.meta_dirty[idx] = true;
			self.subtree_has_overlay[idx] = false;
		} else {
			debug_assert_eq!(idx, self.shadows.len());

			self.shadows.push(fresh);
			self.frames.push(None);
			self.hit_areas.push(HitArea::DETACHED);
			self.meta_dirty.push(true);
			self.subtree_has_overlay.push(false);
		}

		id
	}

	/// Streaming build from an unresolved source element, avoiding the
	/// intermediate resolved `Element` tree allocation.
	fn build_source_subtree(
		&mut self,
		slot: Option<(NodeId, usize)>,
		source: &Element,
		context: &StyleContext,
		parent_inherited: InheritedProps,
		pointed: Option<Pointed<'_>>,
		out: &mut MutationList,
	) -> NodeId {
		if let Some(vars) = source
			.props
			.rare
			.get_if_set()
			.and_then(|rare| rare.theme_vars.as_ref())
		{
			crate::Theme::with_css_vars(vars, || {
				self.build_source_subtree_inner(
					slot,
					source,
					context,
					parent_inherited,
					pointed,
					out,
				)
			})
		} else {
			self.build_source_subtree_inner(slot, source, context, parent_inherited, pointed, out)
		}
	}

	fn build_source_subtree_inner(
		&mut self,
		slot: Option<(NodeId, usize)>,
		source: &Element,
		context: &StyleContext,
		parent_inherited: InheritedProps,
		pointed: Option<Pointed<'_>>,
		out: &mut MutationList,
	) -> NodeId {
		self.record_element_context_flags(source);
		let resolved = source.resolve_own_into(context, parent_inherited, pointed);
		let child_inherited = InheritedProps::from_props(&resolved.props);
		let id = self.create_resolved_node(slot, resolved, source, out);

		for (index, child) in source.children.iter().enumerate() {
			let child_pointed = pointed.and_then(|pointed| pointed.child(index));

			self.build_source_subtree(
				Some((id, index)),
				child,
				context,
				child_inherited,
				child_pointed,
				out,
			);
		}

		id
	}

	/// Streaming update from an unresolved source element, avoiding the
	/// intermediate resolved `Element` tree allocation.
	pub(super) fn update_source_node(
		&mut self,
		id: NodeId,
		source: &Element,
		context: &StyleContext,
		parent_inherited: InheritedProps,
		pointed: Option<Pointed<'_>>,
		out: &mut MutationList,
	) -> NodeId {
		if let Some(vars) = source
			.props
			.rare
			.get_if_set()
			.and_then(|rare| rare.theme_vars.as_ref())
		{
			crate::Theme::with_css_vars(vars, || {
				self.update_source_node_inner(id, source, context, parent_inherited, pointed, out)
			})
		} else {
			self.update_source_node_inner(id, source, context, parent_inherited, pointed, out)
		}
	}

	fn update_source_node_inner(
		&mut self,
		id: NodeId,
		source: &Element,
		context: &StyleContext,
		parent_inherited: InheritedProps,
		pointed: Option<Pointed<'_>>,
		out: &mut MutationList,
	) -> NodeId {
		self.record_element_context_flags(source);
		let resolved = source.resolve_own_into(context, parent_inherited, pointed);

		if !self.keeps_identity_parts(id, resolved.kind, &resolved.props) {
			let slot = self.node_slot(id);
			self.teardown(id, out);
			let child_inherited = InheritedProps::from_props(&resolved.props);
			let new_id = self.create_resolved_node(slot, resolved, source, out);

			for (index, child) in source.children.iter().enumerate() {
				let child_pointed = pointed.and_then(|pointed| pointed.child(index));

				self.build_source_subtree(
					Some((new_id, index)),
					child,
					context,
					child_inherited,
					child_pointed,
					out,
				);
			}

			return new_id;
		}

		let child_inherited = InheritedProps::from_props(&resolved.props);
		// A patch's kept children stay as they are while what they inherit
		// does; otherwise they are resolved again from the committed source.
		let keeps = !self.kept.is_empty()
			&& !Element::inherited_differs(&self.shadows[id.index()].props, &resolved.props);
		self.update_own_resolved(id, resolved, source, out);

		if let Some(plan) = self.keyed_plan(id, &source.children, source.keying.recycles()) {
			let reused = self.arrange_children(id, &plan, out);

			for (index, child) in source.children.iter().enumerate() {
				match reused[index] {
					Some((child_id, _)) if keeps && self.kept.contains(&child_id) => {}
					Some((child_id, previous)) => {
						let child_pointed = pointed.and_then(|pointed| pointed.child(previous));

						self.update_source_node(
							child_id,
							child,
							context,
							child_inherited,
							child_pointed,
							out,
						);
					}
					None => {
						self.build_source_subtree(
							Some((id, index)),
							child,
							context,
							child_inherited,
							None,
							out,
						);
					}
				}
			}

			return id;
		}

		let old_len = self.shadows[id.index()].children.len();
		let new_len = source.children.len();
		let common = old_len.min(new_len);

		for index in 0..common {
			let child_id = self.shadows[id.index()].children[index];

			if keeps && self.kept.contains(&child_id) {
				continue;
			}

			let child_pointed = pointed.and_then(|pointed| pointed.child(index));

			self.update_source_node(
				child_id,
				&source.children[index],
				context,
				child_inherited,
				child_pointed,
				out,
			);
		}

		for (offset, child) in source.children[common..new_len].iter().enumerate() {
			let index = common + offset;

			let child_pointed = pointed.and_then(|pointed| pointed.child(index));

			self.build_source_subtree(
				Some((id, index)),
				child,
				context,
				child_inherited,
				child_pointed,
				out,
			);
		}

		for index in (new_len..old_len).rev() {
			let child_id = self.shadows[id.index()].children[index];
			self.teardown(child_id, out);
		}

		id
	}

	/// Creates one committed node from its resolved kind/style/props and source
	/// metadata (handlers, gesture, devtools).
	fn create_resolved_node(
		&mut self,
		slot: Option<(NodeId, usize)>,
		resolved: ResolvedOwn,
		meta: &Element,
		out: &mut MutationList,
	) -> NodeId {
		let id = self.allocate(resolved.kind);
		let kind = resolved.kind;

		if kind == NativeKind::ScrollView && self.backend.scroll_bar_width() > 0.0 {
			self.scroll_bar_rooms.insert(id, 0.0);
		}

		self.yoga.set_style(id, resolved.style);

		if measured_content(kind, &resolved.props).is_some() {
			self.attach_text_measure(id, kind, &resolved.props);
		}

		let send_props = self.props_to_send(id, &resolved.props);
		let shadow = &mut self.shadows[id.index()];
		shadow.props = resolved.props;
		shadow.key = meta.keying.key();

		if !meta.handlers().is_empty() {
			shadow.handlers = meta.handlers().to_vec();
		}

		shadow.gesture = meta.attached_gesture().cloned();
		shadow.observes_layout = meta.observes_layout();
		#[cfg(feature = "devtools")]
		{
			shadow.source = meta.source_location();
			shadow.component = meta.component_name();
			let classes = if meta.applied_classes().classes().is_empty() {
				meta.classes().classes()
			} else {
				meta.applied_classes().classes()
			};

			shadow.classes = classes.split_whitespace().map(str::to_owned).collect();
		}

		// A backend with no overlays of its own shows one as a container.
		let overlay = matches!(kind, NativeKind::Modal | NativeKind::Popover);
		let backend_kind = if overlay && !self.backend.presents_overlays() {
			NativeKind::View
		} else {
			kind
		};

		out.push(Mutation::Create {
			id,
			kind: backend_kind,
			props: Box::new(send_props),
		});

		if let Some((parent, index)) = slot {
			self.attach_child(parent, id, index, out);
		}

		id
	}

	/// Builds a fresh subtree from an already-resolved owned `Element` (used
	/// when tree-wide ARIA resolution ran or when reconciling a patch subtree).
	pub(super) fn build_subtree_owned(
		&mut self,
		slot: Option<(NodeId, usize)>,
		mut element: Element,
		out: &mut MutationList,
	) -> NodeId {
		let children = std::mem::take(&mut element.children);
		let resolved = ResolvedOwn {
			kind: element.kind,
			style: std::mem::take(&mut element.style).into_style(),
			props: std::mem::take(&mut element.props),
		};
		let id = self.create_resolved_node(slot, resolved, &element, out);

		for (index, child) in children.into_iter().enumerate() {
			self.build_subtree_owned(Some((id, index)), child, out);
		}

		id
	}

	/// Inserts a detached node into `parent` at `index` (clamped to the
	/// current child count) and records the `InsertChild` mutation.
	pub(super) fn attach_child(
		&mut self,
		parent: NodeId,
		child: NodeId,
		index: usize,
		out: &mut MutationList,
	) {
		debug_assert!(self.shadows[child.index()].parent.is_none());
		let children = &mut self.shadows[parent.index()].children;
		let index = index.min(children.len());
		children.insert(index, child);
		self.shadows[child.index()].parent = Some(parent);
		self.yoga.insert_child(parent, child, index);
		self.mark_meta_dirty(parent);
		out.push(Mutation::InsertChild {
			parent,
			child,
			index,
		});
	}

	fn node_slot(&self, id: NodeId) -> Option<(NodeId, usize)> {
		self.shadows[id.index()].parent.map(|parent| {
			let index = self.shadows[parent.index()]
				.children
				.iter()
				.position(|&child| child == id)
				.expect("a child is listed under its parent");
			(parent, index)
		})
	}

	pub(super) fn update_node_owned(
		&mut self,
		id: NodeId,
		mut element: Element,
		out: &mut MutationList,
	) -> NodeId {
		// A different widget kind is a different widget, and so is a different
		// accessibility role: platforms fix the role when the widget is
		// created (GTK's accessible role is construct-only), so a role change
		// tears the old subtree down and builds the replacement in the same
		// slot.
		if !self.keeps_identity_parts(id, element.kind, &element.props) {
			let slot = self.node_slot(id);
			self.teardown(id, out);

			return self.build_subtree_owned(slot, element, out);
		}

		let children = std::mem::take(&mut element.children);
		let resolved = ResolvedOwn {
			kind: element.kind,
			style: std::mem::take(&mut element.style).into_style(),
			props: std::mem::take(&mut element.props),
		};
		self.update_own_resolved(id, resolved, &element, out);

		if let Some(plan) = self.keyed_plan(id, &children, element.keying.recycles()) {
			let reused = self.arrange_children(id, &plan, out);

			for (index, (child_el, reuse)) in children.into_iter().zip(reused).enumerate() {
				match reuse {
					Some((child_id, _)) => {
						self.update_node_owned(child_id, child_el, out);
					}
					None => {
						self.build_subtree_owned(Some((id, index)), child_el, out);
					}
				}
			}

			return id;
		}

		let old_len = self.shadows[id.index()].children.len();
		let new_len = children.len();
		let common = old_len.min(new_len);
		let mut new_iter = children.into_iter();

		for index in 0..common {
			let child_id = self.shadows[id.index()].children[index];
			let child_el = new_iter.next().expect("index < new_len");
			self.update_node_owned(child_id, child_el, out);
		}

		for (offset, child_el) in new_iter.enumerate() {
			self.build_subtree_owned(Some((id, common + offset)), child_el, out);
		}

		for index in (new_len..old_len).rev() {
			let child_id = self.shadows[id.index()].children[index];
			self.teardown(child_id, out);
		}

		id
	}

	/// Whether `kind` and `props` keep the identity of committed node `id`: the
	/// same widget kind and accessibility role.
	#[inline]
	pub(super) fn keeps_identity_parts(
		&self,
		id: NodeId,
		kind: NativeKind,
		props: &NativeProps,
	) -> bool {
		let shadow = &self.shadows[id.index()];
		shadow.kind == kind && shadow.props.aria().role == props.aria().role
	}

	/// The props a backend receives. A focus request travels once, with the
	/// commit that makes it: every later update leaves it out, and so does a
	/// widget created while it still holds a request already carried out.
	/// Backends then move focus once and the person can move on.
	///
	/// A reveal request never travels. The surface answers it once layout
	/// knows where the widget is, by scrolling the scroll view that holds it.
	fn props_to_send(&mut self, id: NodeId, props: &NativeProps) -> NativeProps {
		let mut props = props.clone();
		self.text_scale.apply(&mut props);
		let Some(rare) = props.rare.get_mut_if_set() else {
			return props;
		};

		match rare.focus_request {
			Some(serial) if serial > self.focus_answered => self.focus_answered = serial,
			_ => rare.focus_request = None,
		}

		if let Some(reveal) = rare.reveal.take()
			&& reveal.serial > self.reveal_answered
		{
			self.reveals.push((id, reveal));
		}

		// The app counts a right-to-left view's offset from the right. A view
		// not laid out yet gets its offset once it is.
		if let Some(offset) = &mut rare.scroll_offset
			&& let Some(scroll) = self.rtl_scrolls.get(&id)
		{
			offset.x = scroll.left_offset(offset.x);
		}

		props
	}

	/// Updates a node that keeps its identity, leaving its children alone.
	pub(super) fn update_own_resolved(
		&mut self,
		id: NodeId,
		resolved: ResolvedOwn,
		meta: &Element,
		out: &mut MutationList,
	) {
		let idx = id.index();
		self.shadows[idx].key = meta.keying.key();

		if self.shadows[idx].props != resolved.props {
			let prev_inert = self.shadows[idx].is_inert();
			let prev_clip = self.shadows[idx].props.clip == Some(true);
			let prev_overlay = self.shadows[idx].is_open_overlay();
			let content_changed = measured_content(resolved.kind, &self.shadows[idx].props)
				!= measured_content(resolved.kind, &resolved.props);
			let send_props = self.props_to_send(id, &resolved.props);
			self.shadows[idx].props = resolved.props;

			let new_inert = self.shadows[idx].is_inert();
			let new_clip = self.shadows[idx].props.clip == Some(true);
			let new_overlay = self.shadows[idx].is_open_overlay();

			if prev_inert != new_inert || prev_clip != new_clip || prev_overlay != new_overlay {
				self.mark_meta_dirty(id);
			}

			self.update_text_measure(id, resolved.kind, content_changed);
			out.push(Mutation::UpdateProps {
				id,
				props: Box::new(send_props),
			});
		}

		let handlers = meta.handlers();
		let shadow_handlers = &mut self.shadows[idx].handlers;

		if handlers.is_empty() {
			shadow_handlers.clear();
		} else {
			shadow_handlers.clear();
			shadow_handlers.extend_from_slice(handlers);
		}

		let gesture_removed =
			self.shadows[idx].gesture.is_some() && meta.attached_gesture().is_none();
		self.shadows[idx].gesture = meta.attached_gesture().cloned();
		self.shadows[idx].observes_layout = meta.observes_layout();

		if gesture_removed {
			let effects = {
				let mut session = self.gestures.borrow_mut();
				session.cancel_node(id, 0);
				session.take_effects()
			};
			self.fire_gestures(effects);
		}

		#[cfg(feature = "devtools")]
		{
			self.shadows[idx].source = meta.source_location();
			self.shadows[idx].component = meta.component_name();
			let classes = if meta.applied_classes().classes().is_empty() {
				meta.classes().classes()
			} else {
				meta.applied_classes().classes()
			};

			self.shadows[idx].classes = classes.split_whitespace().map(str::to_owned).collect();
		}
		let mut style = resolved.style;

		if let Some(room) = self.scroll_bar_rooms.get(&id) {
			style.border.right += room;
		}

		self.yoga.set_style(id, style);
	}

	/// How `id`'s children map onto `children` when any of them is keyed:
	/// for each new child, the index of the committed child it reuses.
	/// `None` when nothing is keyed, so children match by position.
	fn keyed_plan(
		&self,
		id: NodeId,
		children: &[Element],
		recycle: bool,
	) -> Option<Vec<Option<usize>>> {
		let committed = &self.shadows[id.index()].children;

		// Children that kept their keys and kinds in place match the same
		// way by position, which needs no plan.
		let in_place = committed.len() == children.len()
			&& committed.iter().zip(children).all(|(old, child)| {
				let shadow = &self.shadows[old.index()];
				shadow.key == child.keying.key() && shadow.kind == child.kind
			});

		if in_place
			|| (!children.iter().any(|child| child.keying.key().is_some())
				&& !committed
					.iter()
					.any(|child| self.shadows[child.index()].key.is_some()))
		{
			return None;
		}

		let previous: Vec<crate::keyed::Slot> = committed
			.iter()
			.map(|child| {
				let shadow = &self.shadows[child.index()];
				crate::keyed::Slot {
					key: shadow.key,
					kind: shadow.kind,
				}
			})
			.collect();
		let next: Vec<crate::keyed::Slot> = children
			.iter()
			.map(|child| crate::keyed::Slot {
				key: child.keying.key(),
				kind: child.kind,
			})
			.collect();
		Some(crate::keyed::plan(&previous, &next, recycle))
	}

	/// Tears down the committed children of `parent` that `plan` does not
	/// reuse, and moves the ones it does into their new order, leaving gaps
	/// for the children to build. Returns, for each new child, the reused
	/// node and its previous index.
	///
	/// The longest run of reused children already in order stays put, so a
	/// window that scrolled by one row moves at most the one row recycled
	/// from one edge to the other.
	fn arrange_children(
		&mut self,
		parent: NodeId,
		plan: &[Option<usize>],
		out: &mut MutationList,
	) -> Vec<Option<(NodeId, usize)>> {
		let previous = self.shadows[parent.index()].children.clone();
		let mut kept = vec![false; previous.len()];

		for &index in plan.iter().flatten() {
			kept[index] = true;
		}

		for (index, &child) in previous.iter().enumerate().rev() {
			if !kept[index] {
				self.teardown(child, out);
			}
		}

		let reused: Vec<Option<(NodeId, usize)>> = plan
			.iter()
			.map(|reuse| reuse.map(|index| (previous[index], index)))
			.collect();
		let order: Vec<usize> = reused.iter().flatten().map(|&(_, index)| index).collect();
		let stays = crate::keyed::stable(&order);

		// The children that stay are already in their new order; the rest
		// come out, then go back in at their new places.
		for (&(child, _), &stays) in reused.iter().flatten().zip(&stays) {
			if !stays {
				self.detach_child(parent, child, out);
			}
		}

		for (position, (&(child, _), &stays)) in reused.iter().flatten().zip(&stays).enumerate() {
			if !stays {
				self.attach_child(parent, child, position, out);
			}
		}

		reused
	}

	/// Takes a committed child out of `parent` without tearing it down, so
	/// it can go back in elsewhere.
	fn detach_child(&mut self, parent: NodeId, child: NodeId, out: &mut MutationList) {
		let siblings = &mut self.shadows[parent.index()].children;
		let Some(from) = siblings.iter().position(|&sibling| sibling == child) else {
			return;
		};
		siblings.remove(from);
		self.shadows[child.index()].parent = None;
		self.yoga.detach(child);
		self.mark_meta_dirty(parent);
		out.push(Mutation::RemoveChild { parent, child });
	}

	/// Removes a subtree, post-order: every node is detached from its parent
	/// (`RemoveChild`) and then deleted (`Delete`), so a widget never outlives
	/// its children and is always parentless when deleted.
	///
	/// The shadow slot is immediately cleared (no handlers, no parent, no
	/// children, no retained props or measure function) and queued in
	/// `pending_free` so its arena slot is recycled with an incremented
	/// generation after the commit finishes applying to the backend.
	///
	/// Children go last to first, as reconciliation removes them, so each
	/// removal finds its child at the end of the parent's list and clearing a
	/// long list costs its length rather than its square.
	pub(super) fn teardown(&mut self, id: NodeId, out: &mut MutationList) {
		let children = std::mem::take(&mut self.shadows[id.index()].children);

		for &child in children.iter().rev() {
			self.teardown(child, out);
		}

		if let Some(parent) = self.shadows[id.index()].parent.take() {
			let siblings = &mut self.shadows[parent.index()].children;

			if let Some(index) = siblings.iter().rposition(|&child| child == id) {
				siblings.remove(index);
			}

			self.yoga.detach(id);
			self.mark_meta_dirty(parent);
			out.push(Mutation::RemoveChild { parent, child: id });
		}

		let effects = {
			let mut session = self.gestures.borrow_mut();
			session.cancel_node(id, 0);
			session.take_effects()
		};
		self.fire_gestures(effects);
		let shadow = &mut self.shadows[id.index()];
		shadow.handlers.clear();
		shadow.gesture = None;
		shadow.observes_layout = false;
		// Retired arena slots must not retain removed assets or other owned
		// props.
		shadow.props = NativeProps::default();
		self.yoga.set_style(id, Style::default());

		if shadow.text_cache.take().is_some() {
			self.yoga.set_measured(id, false);
		}

		self.frames[id.index()] = None;
		self.hit_areas[id.index()] = HitArea::DETACHED;
		self.meta_dirty[id.index()] = true;
		self.subtree_has_overlay[id.index()] = false;
		self.scrolled.borrow_mut().remove(&id);
		self.rtl_scrolls.remove(&id);
		self.scroll_bar_rooms.remove(&id);
		out.push(Mutation::Delete { id });
		self.pending_free.push(id);
	}
}

fn count_nodes(element: &Element) -> usize {
	let mut count = 1usize;

	for child in &element.children {
		count += count_nodes(child);
	}

	count
}
