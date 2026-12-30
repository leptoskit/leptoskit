//! Event bubbling and viewport-space hit testing over committed nodes.

use std::borrow::Cow;

use leptoskit_yoga::NodeId;

use super::ChildOrder;
use super::HitArea;
use super::NativeSurface;
use crate::backend::NativeBackend;
use crate::props::EventOutcome;
use crate::props::NativeEvent;
use crate::props::NativeKind;

impl<B: NativeBackend> NativeSurface<B> {
	/// Dispatches an event at a target, bubbling to ancestors until handled.
	pub fn dispatch_event(&self, target: NodeId, event: &NativeEvent) -> EventOutcome {
		if !self.is_alive(target) {
			return EventOutcome::Unhandled;
		}

		let Some(mut event) = self.normalized_event(target, event) else {
			return EventOutcome::Unhandled;
		};

		if !self.event_path_is_active(target) {
			return EventOutcome::Unhandled;
		}

		if let NativeEvent::Scroll { offset_x, offset_y } = *event {
			let (offset_x, offset_y) = self.note_scroll(target, offset_x, offset_y);
			event = Cow::Owned(NativeEvent::Scroll { offset_x, offset_y });
		}

		// A dismissal, hover transition, layout measurement, or serialized
		// gesture callback belongs to the target node alone and never bubbles.
		if matches!(
			*event,
			NativeEvent::Dismiss
				| NativeEvent::Hover { .. }
				| NativeEvent::Layout(_)
				| NativeEvent::Gesture(_)
		) {
			if let NativeEvent::Gesture(ref gesture_event) = *event
				&& let Some(gesture) = self.shadows[target.index()].gesture.clone()
				&& gesture.invoke_by_id(gesture_event.recognizer_id, gesture_event.event)
			{
				return EventOutcome::Handled;
			}

			return self.dispatch_handlers(target, &event);
		}

		let mut current = Some(target);

		while let Some(id) = current {
			if self.dispatch_handlers(id, &event) == EventOutcome::Handled {
				return EventOutcome::Handled;
			}

			current = self.shadows[id.index()].parent;
		}

		// A press nothing took follows the link it landed on, as a browser
		// would.
		if matches!(*event, NativeEvent::Press)
			&& self.pressed_link(target).is_some_and(crate::links::open)
		{
			return EventOutcome::Handled;
		}

		// A submit button press submits its nearest enclosing Form on native
		// hosts, matching browser `<button type="submit">` inside `<form>`.
		if matches!(*event, NativeEvent::Press)
			&& self.is_submit_button(target)
			&& let Some(form_id) = self.enclosing_form(target)
		{
			return self.dispatch_handlers(
				form_id,
				&NativeEvent::Submit {
					value: String::new(),
				},
			);
		}

		// A key no element took may be one of the app's shortcuts.
		if let NativeEvent::Key(press) = &*event
			&& crate::shortcut::dispatch_unless(
				press,
				self.shadows[target.index()].kind.is_text_field(),
				|| self.modal_open(),
			) {
			return EventOutcome::Handled;
		}

		EventOutcome::Unhandled
	}

	/// Whether a `Modal` covers the screen, so the keys are its own.
	fn modal_open(&self) -> bool {
		self.overlays
			.iter()
			.any(|overlay| self.shadows[overlay.index()].kind == NativeKind::Modal)
	}

	/// Whether `target` (or its nearest `Button` ancestor) is a submit button.
	fn is_submit_button(&self, target: NodeId) -> bool {
		let mut current = Some(target);

		while let Some(id) = current {
			let shadow = &self.shadows[id.index()];

			if shadow.kind == NativeKind::Button {
				return shadow.props.button_type() == crate::ButtonType::Submit;
			}

			current = shadow.parent;
		}

		false
	}

	/// The nearest enclosing `Form` around `target`, if any.
	fn enclosing_form(&self, target: NodeId) -> Option<NodeId> {
		let mut current = self.shadows[target.index()].parent;

		while let Some(id) = current {
			let shadow = &self.shadows[id.index()];

			if shadow.kind == NativeKind::Form {
				return Some(id);
			}

			current = shadow.parent;
		}

		None
	}

	/// The link a press at `target` is on: the nearest pressable around it
	/// that has one.
	fn pressed_link(&self, target: NodeId) -> Option<&str> {
		let mut current = Some(target);

		while let Some(id) = current {
			let shadow = &self.shadows[id.index()];

			if shadow.kind == NativeKind::Pressable {
				return shadow.props.href();
			}

			current = shadow.parent;
		}

		None
	}

	/// Notes how far the platform has scrolled a view, and returns the same
	/// as the app counts it: from where the content starts, which is at the
	/// right end for a right-to-left view.
	///
	/// It tells a later reveal whether its element is already in view, and a
	/// popover where its anchor is. [`Self::dispatch_event`] does it for the
	/// events it passes on. [`Self::follow_scroll`] then moves the popovers
	/// that are open.
	pub fn note_scroll(&self, view: NodeId, offset_x: f32, offset_y: f32) -> (f32, f32) {
		if !self.is_alive(view) {
			return (offset_x, offset_y);
		}

		self.scrolled
			.borrow_mut()
			.insert(view, (offset_x, offset_y));
		let from_start = self
			.rtl_scrolls
			.get(&view)
			.map_or(offset_x, |scroll| scroll.most() - offset_x);

		(from_start, offset_y)
	}

	fn normalized_event<'a>(
		&self,
		target: NodeId,
		event: &'a NativeEvent,
	) -> Option<Cow<'a, NativeEvent>> {
		let node = &self.shadows[target.index()];

		match event {
			NativeEvent::Toggle { checked } => {
				Self::accepts_toggle(node.kind, *checked).then_some(Cow::Borrowed(event))
			}

			NativeEvent::ValueChange { value } if node.kind == NativeKind::Slider => {
				let state = node.props.slider.unwrap_or_default();
				let value = state.proposed_value(*value)?;

				Some(Cow::Owned(NativeEvent::ValueChange { value }))
			}

			NativeEvent::ValueChange { .. } => None,
			_ => Some(Cow::Borrowed(event)),
		}
	}

	fn accepts_toggle(kind: NativeKind, checked: bool) -> bool {
		matches!(
			kind,
			NativeKind::Switch | NativeKind::Checkbox | NativeKind::Radio
		) && (kind != NativeKind::Radio || checked)
	}

	pub(super) fn event_path_is_active(&self, target: NodeId) -> bool {
		let mut ancestor = Some(target);

		while let Some(id) = ancestor {
			let node = &self.shadows[id.index()];

			if node.is_inert() || node.props.enabled == Some(false) {
				return false;
			}

			ancestor = node.parent;
		}

		true
	}

	/// Every matching handler on one node runs before bubbling is stopped.
	fn dispatch_handlers(&self, id: NodeId, event: &NativeEvent) -> EventOutcome {
		let mut outcome = EventOutcome::Unhandled;

		for entry in &self.shadows[id.index()].handlers {
			if entry.event.matches(event) && (entry.handler)(event) == EventOutcome::Handled {
				outcome = EventOutcome::Handled;
			}
		}

		outcome
	}

	/// Finds the deepest node whose frame contains the viewport-space point.
	///
	/// Open overlays are above everything else, the last one on top. An open
	/// modal covers the viewport, so nothing behind it is hit.
	pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeId> {
		let root = self.root?;
		let mut best = None;

		for &overlay in self.overlays.iter().rev() {
			if self.hit_areas[overlay.index()].subtree.contains(x, y) {
				self.hit_test_walk(overlay, x, y, &mut best);
			}

			if best.is_some() {
				return best;
			}
		}

		if self.hit_areas[root.index()].subtree.contains(x, y) {
			self.hit_test_walk(root, x, y, &mut best);
		}

		best
	}

	/// Visits a node whose subtree bounds contain the point.
	fn hit_test_walk(&self, id: NodeId, x: f32, y: f32, best: &mut Option<NodeId>) {
		let shadow = &self.shadows[id.index()];
		let contains = self.hit_frame_contains(id, x, y);

		if contains {
			*best = Some(id);
		}

		if shadow.kind == NativeKind::Pressable || (!contains && shadow.props.clip == Some(true)) {
			return;
		}

		let children = &shadow.children;

		match self.hit_areas[id.index()].child_order {
			ChildOrder::MonotonicY => {
				let start = children
					.partition_point(|&child| self.hit_areas[child.index()].subtree.bottom < y);

				for &child in &children[start..] {
					let bounds = self.hit_areas[child.index()].subtree;

					if bounds.top > y {
						break;
					}

					if bounds.contains(x, y) {
						self.hit_test_walk(child, x, y, best);
					}
				}
			}
			ChildOrder::MonotonicX => {
				let start = children
					.partition_point(|&child| self.hit_areas[child.index()].subtree.right < x);

				for &child in &children[start..] {
					let bounds = self.hit_areas[child.index()].subtree;

					if bounds.left > x {
						break;
					}

					if bounds.contains(x, y) {
						self.hit_test_walk(child, x, y, best);
					}
				}
			}
			ChildOrder::Unordered => {
				for &child in children {
					if self.hit_areas[child.index()].subtree.contains(x, y) {
						self.hit_test_walk(child, x, y, best);
					}
				}
			}
		}
	}

	fn hit_frame_contains(&self, id: NodeId, x: f32, y: f32) -> bool {
		let props = &self.shadows[id.index()].props;
		let HitArea {
			left,
			top,
			width,
			height,
			..
		} = self.hit_areas[id.index()];
		let contains = x >= left && x <= left + width && y >= top && y <= top + height;

		if !contains || props.clip != Some(true) {
			return contains;
		}

		let radius = props
			.corner_radius
			.unwrap_or_default()
			.max(0.0)
			.min(width.min(height) * 0.5);
		// `max` then `min` rather than `clamp`: for a fully rounded corner the
		// two bounds meet in the middle, and rounding can leave the lower one
		// an ulp above the upper, which `clamp` panics on.
		let dx = x - x.max(left + radius).min(left + width - radius);
		let dy = y - y.max(top + radius).min(top + height - radius);

		dx * dx + dy * dy <= radius * radius
	}
}
