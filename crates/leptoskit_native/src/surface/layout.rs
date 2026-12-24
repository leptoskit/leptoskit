//! Commits changed frames and rebuilds the existing hit-area cache.

use leptoskit_yoga::AvailableSpace;
use leptoskit_yoga::NodeId;
use leptoskit_yoga::Size;

use super::ChildOrder;
use super::Frame;
use super::HitArea;
use super::HitBounds;
use super::NativeSurface;
use super::SidewaysScroll;
use super::TEXT_FIELD_CHROME_HEIGHT;
use super::measured_content;
use super::text_sizes::Request;
use crate::backend::Mutation;
use crate::backend::MutationList;
use crate::backend::NativeBackend;
use crate::props::NativeKind;

impl<B: NativeBackend> NativeSurface<B> {
	pub(super) fn commit_layout(&mut self) {
		let Some(root) = self.root else {
			return;
		};
		#[cfg(feature = "devtools")]
		let layout_start = std::time::Instant::now();
		let pass = self.yoga.current_pass() + 1;
		self.calculate_layout(root);

		for round in 0..3 {
			if !self.make_room_for_scroll_bars(round > 0) {
				break;
			}

			self.calculate_layout(root);
		}

		let mut frames = if self.frames.get(root.index()).copied().flatten().is_none() {
			MutationList::with_capacity(self.shadows.len())
		} else {
			MutationList::new()
		};

		self.overlays.clear();
		self.layout_changes.clear();
		self.collect_frames(root, 0.0, 0.0, 0.0, pass, &mut frames);

		self.place_popovers(pass, &mut frames);
		self.keep_rtl_scrolls(&mut frames);
		self.scroll_to_reveals(&mut frames);
		#[cfg(feature = "devtools")]
		let frames_len = frames.len();
		self.backend.apply_owned(frames);
		#[cfg(feature = "devtools")]
		{
			let commit = self.devtools.finish(frames_len, layout_start);

			if let Some(observer) = &mut self.devtools.observer {
				observer(&commit);
			}
		}

		for idx in 0..self.layout_changes.len() {
			let (id, rect) = self.layout_changes[idx];

			if self.is_alive(id) {
				let _ = self.dispatch_event(id, &crate::NativeEvent::Layout(rect));
			}
		}
	}

	/// Lays the whole tree out in the viewport.
	fn calculate_layout(&mut self, root: NodeId) {
		let available = Size::new(
			AvailableSpace::Definite(self.viewport.width.max(0.0)),
			AvailableSpace::Definite(self.viewport.height.max(0.0)),
		);
		let root_fills_width = matches!(self.kind(root), NativeKind::View | NativeKind::ScrollView);
		let shadows = &mut self.shadows;
		let measurer = &self.measurer;

		let text_sizes = &mut self.text_sizes;
		let mut measure = |id: NodeId, mut available: Size<AvailableSpace>| {
			let shadow = &mut shadows[id.index()];
			let kind = shadow.kind;
			let cache = shadow
				.text_cache
				.as_mut()
				.expect("measured shadow node has a text cache");

			if matches!(kind, NativeKind::TextInput | NativeKind::PasswordInput) {
				available.width = AvailableSpace::MaxContent;
			}

			// A button's native chrome is laid out with its title, so only
			// plain text reuses a wider measurement.
			if let Some(size) = cache.size(available.width, kind != NativeKind::Button) {
				return size;
			}

			let content = measured_content(kind, &shadow.props).unwrap_or_default();
			let request = Request {
				style: cache.style,
				width: available.width,
				button: kind == NativeKind::Button,
				native_chrome: cache.native_chrome,
			};

			let slot = match text_sizes.get(content, request) {
				Ok(size) => {
					cache.remember(available.width, size);
					return size;
				}
				Err(slot) => slot,
			};

			let size = if request.button {
				measurer.measure_button(content, cache.style, available, cache.native_chrome)
			} else {
				let mut size = measurer.measure(content, cache.style, available);

				if cache.native_chrome {
					size.height += TEXT_FIELD_CHROME_HEIGHT;
				}

				size
			};

			cache.remember(available.width, size);
			text_sizes.insert(slot, content, request, size);
			size
		};

		// A container root fills the viewport's width, as its `<div>` does on
		// the web, so a screen that centres its content centres it on the
		// screen. Text and controls keep their intrinsic width there too.
		if root_fills_width {
			self.yoga
				.calculate_layout_filling_width_with_measure(root, available, &mut measure);
		} else {
			self.yoga
				.calculate_layout_with_measure(root, available, &mut measure);
		}
	}

	/// Gives a scroll view whose content is higher than itself room for the
	/// bar the backend puts beside it, and takes the room back once the
	/// content fits. Returns whether that made any content narrower or wider,
	/// so that it has to be laid out again.
	///
	/// The room is between the border and the padding, where CSS has it. Less
	/// of it can make content higher, in a scroll view inside this one too, so
	/// this is asked again after that layout. Then it takes no room back
	/// (`only_more`), or content that fits only without a bar would never
	/// settle.
	fn make_room_for_scroll_bars(&mut self, only_more: bool) -> bool {
		if self.scroll_bar_rooms.is_empty() {
			return false;
		}

		let bar = self.backend.scroll_bar_width();
		let mut changed = false;

		for (&id, room) in &mut self.scroll_bar_rooms {
			let bottom = self.shadows[id.index()]
				.children
				.iter()
				.filter(|child| !self.shadows[child.index()].is_open_overlay())
				.map(|&child| self.yoga.layout(child))
				.fold(0.0_f32, |bottom, child| bottom.max(child.y + child.height));
			let view = self.yoga.layout(id).height - self.yoga.style(id).border.bottom;
			let wanted = if bottom > view { bar } else { 0.0 };

			if wanted.to_bits() == room.to_bits() || (only_more && wanted < *room) {
				continue;
			}

			let mut style = self.yoga.style(id).clone();
			style.border.right += wanted - *room;
			self.yoga.set_style(id, style);
			*room = wanted;
			changed = true;
		}

		changed
	}

	/// Answers the reveals this commit asked for, now that every frame is
	/// known: the nearest scroll view around each revealed node is given
	/// the offset that brings the node into view.
	///
	/// A backend scrolls when a scroll view's offset changes. Asking twice
	/// for the same place, with the person scrolling away in between, is
	/// still two reveals, so the offset is cleared first.
	fn scroll_to_reveals(&mut self, out: &mut MutationList) {
		for (id, reveal) in std::mem::take(&mut self.reveals) {
			// Every request made since the last commit is new, whatever
			// order the tree holds them in.
			self.reveal_answered = self.reveal_answered.max(reveal.serial);
			let align = reveal.align;

			if !self.is_committed(id) {
				continue;
			}

			let mut view = self.shadows[id.index()].parent;

			while let Some(candidate) = view
				&& self.shadows[candidate.index()].kind != NativeKind::ScrollView
			{
				view = self.shadows[candidate.index()].parent;
			}

			let Some(view) = view else {
				continue;
			};
			let target = self.hit_areas[id.index()];
			let frame = self.hit_areas[view.index()];
			let known = self.scrolled.borrow().get(&view).copied();
			let (current_x, current_y) = known.unwrap_or_else(|| {
				self.shadows[view.index()]
					.props
					.scroll_offset
					.map_or((0.0, 0.0), |offset| (offset.x, offset.y))
			});
			// Across the way the view scrolls, the least movement is right
			// whatever was asked for along it.
			let rtl_start = self
				.rtl_scrolls
				.get(&view)
				.map_or(0.0, |scroll| scroll.most());
			let x = crate::ScrollAlign::Nearest.offset(
				target.left - frame.left + rtl_start,
				target.width,
				frame.width,
				current_x,
			);
			let y = align.offset(
				target.top - frame.top,
				target.height,
				frame.height,
				current_y,
			);

			if (x, y) == (current_x, current_y) {
				continue;
			}

			self.scroll_view_to(view, crate::ScrollOffset::new(x, y).animated(), out);
			self.scrolled.borrow_mut().insert(view, (x, y));
		}
	}

	/// Tells the backend to scroll a view, also when it was given the same
	/// offset before: it forgets that one first.
	fn scroll_view_to(&self, view: NodeId, offset: crate::ScrollOffset, out: &mut MutationList) {
		let mut props = self.shadows[view.index()].props.clone();
		self.text_scale.apply(&mut props);

		if let Some(rare) = props.rare.get_mut_if_set() {
			rare.focus_request = None;
			rare.reveal = None;
			rare.scroll_offset = None;
		}

		out.push(Mutation::UpdateProps {
			id: view,
			props: Box::new(props.clone()),
		});
		props.scroll_offset = Some(offset);
		out.push(Mutation::UpdateProps {
			id: view,
			props: Box::new(props),
		});
	}

	/// Keeps each right-to-left scroll view as far from its right end as it
	/// was, now that its content or the view has another width. A new one
	/// starts at that end.
	fn keep_rtl_scrolls(&mut self, out: &mut MutationList) {
		for (id, scroll) in std::mem::take(&mut self.rtl_scroll_changes) {
			let before = self.rtl_scrolls.insert(id, scroll);

			if before.map_or(0.0_f32, SidewaysScroll::most).to_bits() == scroll.most().to_bits() {
				continue;
			}

			let known = self.scrolled.borrow().get(&id).copied();
			let mut offset = match (before, known) {
				(Some(before), Some((x, y))) => crate::ScrollOffset::new(before.most() - x, y),
				_ => self.shadows[id.index()]
					.props
					.scroll_offset
					.unwrap_or_default(),
			};
			let left = (scroll.most() - offset.x).max(0.0);
			offset.x = scroll.left_offset(offset.x);
			offset.animated = false;

			self.scroll_view_to(id, offset, out);
			self.scrolled.borrow_mut().insert(id, (left, offset.y));
		}
	}

	/// How far a right-to-left scroll view's children move to the right, so
	/// that all of them have a place to scroll to: what overflows the view
	/// overflows to its left, and backends scroll from zero up.
	fn rtl_scroll_shift(&mut self, id: NodeId) -> f32 {
		let view = self.yoga.layout(id).width;
		let (mut least, mut most) = (0.0_f32, 0.0_f32);

		for &child in &self.shadows[id.index()].children {
			if !self.shadows[child.index()].is_open_overlay() {
				let child = self.yoga.layout(child);
				least = least.min(child.x);
				most = most.max(child.x + child.width);
			}
		}

		let scroll = SidewaysScroll {
			content: (most - least).max(view),
			view,
		};

		if self.rtl_scrolls.get(&id) != Some(&scroll) {
			self.rtl_scroll_changes.push((id, scroll));
		}

		-least
	}

	/// Pushes changed frames for a subtree and rebuilds its hit areas.
	/// `origin_x` and `origin_y` are the parent's viewport position, `shift`
	/// is how far to the right the backend is told its children are (see
	/// [`Self::rtl_scroll_shift`]), and the returned tuple is
	/// `(subtree_bounds, subtree_has_open_overlay)`. Bounds are those of a
	/// screen nobody has scrolled yet, so the shift is not in them.
	///
	/// An open overlay is not part of its parent's subtree here: it is
	/// placed in the viewport (see [`Self::overlay_frame`] for the frame
	/// the backend is given), and [`Self::hit_test`] asks the open overlays
	/// before the rest of the tree. A modal covers the viewport. A
	/// popover waits for [`Self::place_popovers`], since its anchor may come
	/// later in the tree.
	pub(super) fn collect_frames(
		&mut self,
		id: NodeId,
		origin_x: f32,
		origin_y: f32,
		shift: f32,
		pass: u64,
		out: &mut MutationList,
	) -> (HitBounds, bool) {
		if self.shadows[id.index()].is_open_overlay() {
			self.overlays.push(id);

			if self.shadows[id.index()].kind == NativeKind::Modal {
				let frame = self.overlay_frame((0.0, 0.0), (origin_x, origin_y));
				self.place(id, frame, (0.0, 0.0), pass, out);
			}

			return (HitBounds::EMPTY, true);
		}

		let layout = *self.yoga.layout(id);

		self.place(
			id,
			(layout.x + shift, layout.y),
			(origin_x + layout.x, origin_y + layout.y),
			pass,
			out,
		)
	}

	/// Commits one node at `frame`, its position as the backend sees it,
	/// and `position`, the same corner in viewport coordinates, then its
	/// children.
	fn place(
		&mut self,
		id: NodeId,
		frame: (f32, f32),
		position: (f32, f32),
		pass: u64,
		out: &mut MutationList,
	) -> (HitBounds, bool) {
		let idx = id.index();
		let layout = *self.yoga.layout(id);
		let frame = Frame {
			x: frame.0,
			y: frame.1,
			width: layout.width,
			height: layout.height,
		};
		let had_frame = self.frames.get(idx).copied().flatten().is_some();

		self.push_changed_frame(id, frame, out);

		let (left, top) = position;
		let prev_area = self.hit_areas[idx];

		// If neither layout nor structural/hit metadata changed anywhere in
		// this subtree, its viewport origin and size stayed identical, and it
		// contains no open overlays, every descendant's frame and hit area is
		// guaranteed unchanged.
		if had_frame
			&& !self.meta_dirty[idx]
			&& !self.subtree_has_overlay[idx]
			&& !self.yoga.subtree_changed_in(id, pass)
			&& prev_area.left.to_bits() == left.to_bits()
			&& prev_area.top.to_bits() == top.to_bits()
			&& prev_area.width.to_bits() == layout.width.to_bits()
			&& prev_area.height.to_bits() == layout.height.to_bits()
		{
			return (prev_area.subtree, false);
		}

		let mut subtree = HitBounds {
			left,
			top,
			right: left + layout.width,
			bottom: top + layout.height,
		};
		let shadow = &self.shadows[idx];
		let inert = shadow.is_inert();
		// Clipped overflow is only hit inside the node's own frame, and a
		// pressable's children are decorative, so neither widens the bounds.
		let overflows = shadow.props.clip != Some(true) && shadow.kind != NativeKind::Pressable;
		let child_count = shadow.children.len();
		let mut has_overlay = false;
		let mut mono_y = child_count >= 8;
		let mut mono_x = child_count >= 8;

		let shift = if shadow.kind != NativeKind::ScrollView {
			0.0
		} else if shadow.props.is_rtl() {
			self.rtl_scroll_shift(id)
		} else {
			self.rtl_scrolls.remove(&id);
			0.0
		};

		let mut prev_bottom = f32::NEG_INFINITY;
		let mut prev_right = f32::NEG_INFINITY;

		for index in 0..child_count {
			let child = self.shadows[idx].children[index];
			let (child_bounds, child_overlay) =
				self.collect_frames(child, left, top, shift, pass, out);
			has_overlay |= child_overlay;

			if overflows {
				subtree = subtree.union(child_bounds);
			}

			if mono_y || mono_x {
				if child_bounds.left <= child_bounds.right
					&& child_bounds.top <= child_bounds.bottom
				{
					if child_bounds.top < prev_bottom {
						mono_y = false;
					}

					if child_bounds.left < prev_right {
						mono_x = false;
					}

					prev_bottom = child_bounds.bottom;
					prev_right = child_bounds.right;
				} else {
					mono_y = false;
					mono_x = false;
				}
			}
		}

		if inert {
			subtree = HitBounds::EMPTY;
		}

		let child_order = if mono_y {
			ChildOrder::MonotonicY
		} else if mono_x {
			ChildOrder::MonotonicX
		} else {
			ChildOrder::Unordered
		};

		self.hit_areas[idx] = HitArea {
			left,
			top,
			width: layout.width,
			height: layout.height,
			subtree,
			child_order,
		};
		self.subtree_has_overlay[idx] = has_overlay;
		self.meta_dirty[idx] = false;
		(subtree, has_overlay)
	}

	/// Places each open popover beside its anchor, once every node outside
	/// the popovers has a position. A popover inside a popover is found
	/// while its parent is placed, and placed after it.
	fn place_popovers(&mut self, pass: u64, out: &mut MutationList) {
		let mut next = 0;

		while let Some(&id) = self.overlays.get(next) {
			next += 1;

			let shadow = &self.shadows[id.index()];

			if shadow.kind != NativeKind::Popover {
				continue;
			}

			let layout = *self.yoga.layout(id);
			let anchor = shadow
				.props
				.overlay
				.as_ref()
				.and_then(|overlay| overlay.anchor.as_deref())
				.and_then(|anchor| self.node_with_id(anchor))
				.map(|anchor| {
					let area = self.hit_areas[anchor.index()];
					let (x, y) = self.scrolled_away(anchor);

					(area.left - x, area.top - y, area.width, area.height)
				});
			let placement = shadow
				.props
				.overlay
				.as_ref()
				.map(|overlay| overlay.placement)
				.unwrap_or_default();
			let placement = if shadow.props.direction == Some(leptoskit_yoga::Direction::Rtl) {
				placement.mirrored()
			} else {
				placement
			};

			// Without an anchor on screen the popover opens at the
			// viewport's top start corner.
			let position = anchor.map_or((0.0, 0.0), |anchor| {
				placement.position(
					anchor,
					(layout.width, layout.height),
					(self.viewport.width, self.viewport.height),
				)
			});

			let parent = self.shadows[id.index()]
				.parent
				.map_or((0.0, 0.0), |parent| {
					let area = self.hit_areas[parent.index()];

					(area.left, area.top)
				});
			let frame = self.overlay_frame(position, parent);
			self.place(id, frame, position, pass, out);
		}
	}

	/// Moves open popovers along with their anchors, once the platform has
	/// scrolled `view` and [`Self::note_scroll`] knows how far. Returns
	/// whether any popover hangs in it.
	///
	/// A host calls it after each scroll. It does nothing for a backend whose
	/// platform moves a popover with its anchor.
	pub fn follow_scroll(&mut self, view: NodeId) -> bool {
		if !self.backend.popovers_stay_put()
			|| !self.overlays.iter().any(|&id| self.hangs_in(id, view))
		{
			return false;
		}

		self.commit_layout();

		true
	}

	/// Whether an open popover's anchor is inside `view`, which moves it.
	fn hangs_in(&self, popover: NodeId, view: NodeId) -> bool {
		let mut next = self.shadows[popover.index()]
			.props
			.overlay
			.as_ref()
			.and_then(|overlay| overlay.anchor.as_deref())
			.and_then(|anchor| self.node_with_id(anchor));

		while let Some(id) = next {
			if id == view {
				return true;
			}

			let shadow = &self.shadows[id.index()];
			next = shadow.parent.filter(|_| !shadow.is_open_overlay());
		}

		false
	}

	/// How far the scroll views around a node have moved it from where layout
	/// put it. A backend that shows overlays as containers moves those along
	/// with the node.
	fn scrolled_away(&self, id: NodeId) -> (f32, f32) {
		let mut away = (0.0, 0.0);

		if !self.backend.presents_overlays() {
			return away;
		}

		let mut next = Some(id);

		while let Some(id) = next {
			let shadow = &self.shadows[id.index()];

			// Its place is in the viewport, whatever is scrolled around it.
			if shadow.is_open_overlay() {
				break;
			}

			next = shadow.parent;

			if shadow.kind != NativeKind::ScrollView {
				continue;
			}

			// Right to left, the content starts at the end of the way there
			// is to scroll.
			let start = self
				.rtl_scrolls
				.get(&id)
				.map_or(0.0, |scroll| scroll.most());

			if let Some((x, y)) = self.scrolled.borrow().get(&id) {
				away.0 += x - start;
				away.1 += y;
			} else if let Some(offset) = shadow.props.scroll_offset {
				away.0 += if start > 0.0 { -offset.x } else { offset.x };
				away.1 += offset.y;
			}
		}

		away
	}

	/// The frame origin the backend is given for an overlay at `position`
	/// in the viewport, whose parent is at `parent`: the viewport position
	/// itself for a backend that presents overlays, and the offset from the
	/// parent for one that shows them as containers.
	fn overlay_frame(&self, position: (f32, f32), parent: (f32, f32)) -> (f32, f32) {
		if self.backend.presents_overlays() {
			position
		} else {
			(position.0 - parent.0, position.1 - parent.1)
		}
	}

	/// The committed node whose element has this `id`, in document order.
	fn node_with_id(&self, wanted: &str) -> Option<NodeId> {
		let mut pending = vec![self.root?];

		while let Some(id) = pending.pop() {
			let shadow = &self.shadows[id.index()];

			if shadow.props.id.as_deref() == Some(wanted) {
				return Some(id);
			}

			pending.extend(shadow.children.iter().rev());
		}

		None
	}

	/// Emits each changed frame once, preserving the existing allocated node
	/// slots.
	fn push_changed_frame(&mut self, id: NodeId, frame: Frame, out: &mut MutationList) {
		if self.frames.get(id.index()).copied().flatten() != Some(frame) {
			if self.frames.len() <= id.index() {
				self.frames.resize(id.index() + 1, None);
			}

			self.frames[id.index()] = Some(frame);

			if self.shadows[id.index()].observes_layout {
				self.layout_changes.push((
					id,
					crate::LayoutRect {
						x: frame.x,
						y: frame.y,
						width: frame.width,
						height: frame.height,
					},
				));
			}

			out.push(Mutation::UpdateLayout {
				id,
				x: frame.x,
				y: frame.y,
				width: frame.width,
				height: frame.height,
			});
		}
	}
}
