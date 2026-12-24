//! The Objective-C classes the backend defines: a flipped container view and
//! the target that turns control actions into leptoskit events.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use leptoskit_native::NativeEvent;
use leptoskit_native::NativeProps;
use leptoskit_native::RadioGroup;
use leptoskit_native::SliderState;
use leptoskit_yoga::NodeId;
use objc2::ClassType;
use objc2::DefinedClass;
use objc2::MainThreadMarker;
use objc2::MainThreadOnly;
use objc2::Message;
use objc2::define_class;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::rc::Weak;
use objc2::runtime::AnyClass;
use objc2::runtime::AnyObject;
use objc2::runtime::NSObject;
use objc2::runtime::NSObjectProtocol;
use objc2_app_kit::NSAccessibility;
use objc2_app_kit::NSActionCell;
use objc2_app_kit::NSButton;
use objc2_app_kit::NSCell;
use objc2_app_kit::NSClipView;
use objc2_app_kit::NSControl;
use objc2_app_kit::NSControlStateValue;
use objc2_app_kit::NSControlStateValueMixed;
use objc2_app_kit::NSControlTextEditingDelegate;
use objc2_app_kit::NSEvent;
use objc2_app_kit::NSResponder;
use objc2_app_kit::NSSlider;
use objc2_app_kit::NSSliderCell;
use objc2_app_kit::NSSwitch;
use objc2_app_kit::NSText;
use objc2_app_kit::NSTextDelegate;
use objc2_app_kit::NSTextField;
use objc2_app_kit::NSTextFieldDelegate;
use objc2_app_kit::NSTextView;
use objc2_app_kit::NSTextViewDelegate;
use objc2_app_kit::NSView;
use objc2_foundation::NSArray;
use objc2_foundation::NSNotification;
use objc2_foundation::NSPoint;
use objc2_foundation::NSRect;

use crate::pointer::open_menu;
use crate::text_box::write_area;
use crate::text_box::write_field;

define_class!(
	// SAFETY:
	// - `NSView` has no subclassing requirements beyond being initialized
	//   through its designated initializer, which `FlippedView::new` does.
	// - The class does not implement `Drop`.
	#[unsafe(super(NSView, NSResponder, NSObject))]
	#[thread_kind = MainThreadOnly]
	/// A container view whose origin is the top-left corner, matching the
	/// layout engine's coordinate system.
	pub(crate) struct FlippedView;

	impl FlippedView {
		#[unsafe(method(isFlipped))]
		fn is_flipped(&self) -> bool {
			true
		}

		/// A secondary click that no view inside took.
		#[unsafe(method(rightMouseDown:))]
		fn right_mouse_down(&self, event: &NSEvent) {
			if !self
				.window()
				.is_some_and(|window| open_menu(event, &window))
			{
				// SAFETY: `NSView` implements `rightMouseDown:` with this
				// exact signature.
				unsafe { msg_send![super(self), rightMouseDown: event] }
			}
		}
	}
);

impl FlippedView {
	/// A layer-backed flipped view with an empty frame.
	pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(());
		// SAFETY: `initWithFrame:` is `NSView`'s designated initializer and
		// returns an initialized instance of the receiver's class.
		let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
		view.setWantsLayer(true);
		view
	}
}

define_class!(
	// SAFETY: NSTextField is initialized through its designated initializer.
	// The class does not implement `Drop`.
	#[unsafe(super(NSTextField, NSControl, NSView, NSResponder, NSObject))]
	#[thread_kind = MainThreadOnly]
	/// The placeholder a `TextArea` draws over its empty text view, which has
	/// none of its own. Clicks pass through it to the text view beneath.
	pub(crate) struct PlaceholderLabel;

	impl PlaceholderLabel {
		#[unsafe(method(hitTest:))]
		fn hit_test(&self, _point: NSPoint) -> *mut NSView {
			std::ptr::null_mut()
		}
	}
);

impl PlaceholderLabel {
	/// A borderless, uneditable label with no text yet.
	pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(());
		// SAFETY: `initWithFrame:` is NSTextField's designated initializer.
		let label: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
		label.setBezeled(false);
		label.setDrawsBackground(false);
		label.setEditable(false);
		label.setSelectable(false);
		label
	}
}

/// Shows the placeholder over a `TextArea`'s text view while it is empty.
pub(crate) fn show_placeholder(text: &NSText) {
	let hidden = text.string().length() > 0;

	for view in text.subviews() {
		if let Some(placeholder) = view.downcast_ref::<PlaceholderLabel>() {
			placeholder.setHidden(hidden);
		}
	}
}

define_class!(
	// SAFETY: NSButton is initialized through its designated initializer and
	// every non-arrow key is passed to the platform button implementation.
	#[unsafe(super(NSButton, NSControl, NSView, NSResponder, NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = Weak<ActionTarget>]
	/// A native radio button whose arrows follow the explicit shared group.
	pub(crate) struct RadioButton;

	impl RadioButton {
		#[unsafe(method(keyDown:))]
		fn key_down(&self, event: &NSEvent) {
			let _keep_alive = self.retain();
			let character = event
				.charactersIgnoringModifiers()
				.map(|value| value.to_string());
			let forward = match character.as_deref() {
				Some("\u{f700}" | "\u{f702}") => Some(false),
				Some("\u{f701}" | "\u{f703}") => Some(true),
				_ => None,
			};

			if let (Some(forward), Some(target)) = (forward, self.ivars().load()) {
				target.move_radio(forward);
			} else {
				// SAFETY: NSButton implements keyDown: with this exact signature.
				unsafe {
					let _: () = msg_send![super(self), keyDown: event];
				}
			}
		}
	}
);

impl RadioButton {
	pub(crate) fn new(mtm: MainThreadMarker, target: &ActionTarget) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(Weak::new(target));
		// SAFETY: initWithFrame: is NSButton's designated initializer.
		unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
	}
}

define_class!(
	// SAFETY: NSButton is initialized through its designated initializer, and
	// mouse tracking still runs through NSButton's own mouseDown:.
	#[unsafe(super(NSButton, NSControl, NSView, NSResponder, NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = Weak<ActionTarget>]
	/// A push button that reports when the pointer holds it down.
	pub(crate) struct PressButton;

	impl PressButton {
		#[unsafe(method(mouseDown:))]
		fn mouse_down(&self, event: &NSEvent) {
			track_press(self, self.ivars().load(), || {
				// SAFETY: NSButton implements mouseDown: with this exact
				// signature.
				unsafe {
					let _: () = msg_send![super(self), mouseDown: event];
				}
			});
		}
	}
);

impl PressButton {
	pub(crate) fn new(mtm: MainThreadMarker, target: &ActionTarget) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(Weak::new(target));
		// SAFETY: initWithFrame: is NSButton's designated initializer.
		unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
	}
}

/// Brackets a button's mouse tracking with press phases.
///
/// `NSButton`'s `mouseDown:` runs its tracking loop and returns only once
/// the button is released, so the control shows its pressed style for the
/// whole hold, as CSS `:active` does, even while the pointer strays outside
/// it. The action, and so any [`NativeEvent::Press`], fires inside `track`.
/// A target invalidated by that press's re-render reports nothing more.
pub(crate) fn track_press(
	button: &NSButton,
	target: Option<Retained<ActionTarget>>,
	track: impl FnOnce(),
) {
	let _keep_alive = button.retain();
	let target = target.filter(|_| button.isEnabled());

	if let Some(target) = &target {
		target.emit(&NativeEvent::PressIn);
	}

	track();

	if let Some(target) = &target {
		target.emit(&NativeEvent::PressOut);
	}
}

define_class!(
	// SAFETY:
	// - `NSSliderCell` has no subclassing requirements beyond being initialized
	//   as AppKit does it when a slider makes its cell.
	// - The class has no ivars and does not implement `Drop`.
	#[unsafe(super(NSSliderCell, NSActionCell, NSCell, NSObject))]
	#[thread_kind = MainThreadOnly]
	/// A slider's cell, whose knob `VoiceOver` would find in the place of a
	/// slider that the app hides from it.
	struct SliderCell;

	impl SliderCell {
		#[unsafe(method_id(accessibilityChildren))]
		fn accessibility_children(&self) -> Option<Retained<NSArray>> {
			if self.isAccessibilityElement() {
				// SAFETY: every cell answers this method of the
				// `NSAccessibility` protocol with an array or nil.
				unsafe { msg_send![super(self), accessibilityChildren] }
			} else {
				None
			}
		}
	}
);

define_class!(
	// SAFETY: NSSlider is initialized through its designated initializer;
	// non-arrow keys retain the native slider's keyboard implementation.
	#[unsafe(super(NSSlider, NSControl, NSView, NSResponder, NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = Weak<ActionTarget>]
	/// A slider whose keyboard increments honor the shared step grid.
	pub(crate) struct ControlledSlider;

	impl ControlledSlider {
		#[unsafe(method(cellClass))]
		fn cell_class() -> &'static AnyClass {
			SliderCell::class()
		}

		#[unsafe(method(keyDown:))]
		fn key_down(&self, event: &NSEvent) {
			let _keep_alive = self.retain();
			let character = event
				.charactersIgnoringModifiers()
				.map(|value| value.to_string());
			let forward = match character.as_deref() {
				Some("\u{f700}" | "\u{f703}") => Some(true),
				Some("\u{f701}" | "\u{f702}") => Some(false),
				_ => None,
			};

			if let (Some(forward), Some(target)) = (forward, self.ivars().load()) {
				let state = target.ivars().slider.get();
				let increment = state.step().unwrap_or((state.max() - state.min()) / 100.0);
				let value = if forward {
					state.value() + increment.min(state.max() - state.value())
				} else {
					state.value() - increment.min(state.value() - state.min())
				};

				target.propose_slider(self, value);
			} else {
				// SAFETY: NSSlider implements keyDown: with this exact signature.
				unsafe {
					let _: () = msg_send![super(self), keyDown: event];
				}
			}
		}
	}
);

impl ControlledSlider {
	pub(crate) fn new(mtm: MainThreadMarker, target: &ActionTarget) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(Weak::new(target));
		// SAFETY: initWithFrame: is NSSlider's designated initializer.
		unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
	}
}

/// Receives the events native widgets emit, as `(node, event)` pairs.
pub type EventListener = Rc<dyn Fn(NodeId, &NativeEvent)>;

/// Where widget actions deliver their events: the listener the app
/// installed, if any.
#[derive(Default)]
pub(crate) struct EventSink {
	listener: RefCell<Option<EventListener>>,
	radios: RefCell<Vec<RadioMember>>,
	suppressed: Cell<bool>,
}

/// Keeps synchronous AppKit focus/submit notifications inside a mutation
/// batch from reentering the application while its surface is borrowed.
pub(crate) struct EventSuppression {
	sink: Rc<EventSink>,
	previous: bool,
}

impl Drop for EventSuppression {
	fn drop(&mut self) {
		self.sink.suppressed.set(self.previous);
	}
}

/// Weak references avoid a sink → widget → target → sink ownership cycle.
pub(crate) struct RadioMember {
	pub(crate) button: Weak<NSButton>,
	pub(crate) target: Weak<ActionTarget>,
}

impl EventSink {
	pub(crate) fn suppress(self: &Rc<Self>) -> EventSuppression {
		EventSuppression {
			sink: Rc::clone(self),
			previous: self.suppressed.replace(true),
		}
	}

	pub(crate) fn set_listener(&self, listener: Option<EventListener>) {
		*self.listener.borrow_mut() = listener;
	}

	pub(crate) fn set_radios(&self, radios: Vec<RadioMember>) {
		*self.radios.borrow_mut() = radios;
	}

	fn restore_radios(&self) {
		let radios: Vec<_> = self
			.radios
			.borrow()
			.iter()
			.filter_map(|member| Some((member.button.load()?, member.target.load()?)))
			.collect();

		for (button, target) in radios {
			if target.ivars().active.get() {
				button.setState(isize::from(target.ivars().checked.get()));
			}
		}
	}

	fn move_radio(&self, node: NodeId, group: &RadioGroup, forward: bool) {
		let radios: Vec<_> = self
			.radios
			.borrow()
			.iter()
			.filter_map(|member| {
				let button = member.button.load()?;
				let target = member.target.load()?;

				if !target.ivars().active.get()
					|| !button.isEnabled()
					|| button.isHiddenOrHasHiddenAncestor()
					|| target.ivars().radio_group.borrow().as_ref() != Some(group)
				{
					return None;
				}

				Some((button, target))
			})
			.collect();
		let Some(index) = radios
			.iter()
			.position(|(_, target)| target.ivars().node == node)
		else {
			return;
		};
		let next = if forward {
			(index + 1) % radios.len()
		} else {
			(index + radios.len() - 1) % radios.len()
		};

		let (button, target) = &radios[next];

		if let Some(window) = button.window() {
			window.makeFirstResponder(Some(button));
		}

		target.propose_checked(button, true);
	}

	/// Delivers an event to the listener.
	///
	/// The listener is cloned out before it runs, so it may replace itself or
	/// rebuild the whole interface — deleting the very widget that fired —
	/// without a `RefCell` conflict.
	pub(crate) fn emit(&self, node: NodeId, event: &NativeEvent) {
		if self.suppressed.get() {
			return;
		}

		let listener = self.listener.borrow().clone();

		if let Some(listener) = listener {
			listener(node, event);
		}
	}
}

/// The state of an [`ActionTarget`]: which node it speaks for and where its
/// events go.
pub(crate) struct ActionTargetIvars {
	node: NodeId,
	sink: Rc<EventSink>,
	active: Cell<bool>,
	checked: Cell<bool>,
	/// A checkbox shown half ticked, which hides `checked` until the app
	/// answers a press.
	mixed: Cell<bool>,
	radio_group: RefCell<Option<RadioGroup>>,
	slider: Cell<SliderState>,
	/// The text the app gives the field, which it goes back to after each
	/// change. A field without one belongs to the person typing in it.
	value: RefCell<Option<String>>,
	/// The longest value the field accepts, set by `max_length`; the field's
	/// edits are truncated to it.
	max_length: Cell<Option<usize>>,
	/// Whether the field corrects spelling while typing, from `autocorrect`;
	/// the field editor is set when editing begins.
	autocorrect: Cell<bool>,
}

define_class!(
	// SAFETY:
	// - `NSObject` has no subclassing requirements.
	// - The class does not implement `Drop`; its ivars are dropped by objc2.
	#[unsafe(super(NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = ActionTargetIvars]
	/// The target and delegate of one control, translating Objective-C
	/// actions into [`NativeEvent`]s for its node.
	pub(crate) struct ActionTarget;

	impl ActionTarget {
		/// AppKit proposes a new boolean value before application state commits it.
		#[unsafe(method(toggle:))]
		fn toggle(&self, sender: Option<&AnyObject>) {
			let _keep_alive = self.retain();

			if let Some(button) = sender.and_then(|sender| sender.downcast_ref::<NSButton>()) {
				let button = button.retain();
				// AppKit goes from mixed to a state of its own choosing.
				let checked =
					self.ivars().radio_group.borrow().is_some() || !self.ivars().checked.get();
				self.propose_checked(&button, checked);
			} else if let Some(switch) = sender.and_then(|sender| sender.downcast_ref::<NSSwitch>()) {
				let switch = switch.retain();

				if switch.isEnabled() && !switch.isHiddenOrHasHiddenAncestor() {
					self.emit(&NativeEvent::Toggle { checked: switch.state() != 0 });
				}

				if self.ivars().active.get() {
					switch.setState(isize::from(self.ivars().checked.get()));
				}
			}
		}

		/// A slider reports a finite value on the shared step grid.
		#[unsafe(method(slide:))]
		fn slide(&self, sender: Option<&AnyObject>) {
			let _keep_alive = self.retain();
			let Some(slider) = sender
				.and_then(|sender| sender.downcast_ref::<NSSlider>())
				.map(Message::retain)
			else {
				return;
			};

			self.propose_slider(&slider, slider.doubleValue());
		}

		/// A button was clicked.
		#[unsafe(method(press:))]
		fn press(&self, _sender: Option<&AnyObject>) {
			let _keep_alive = self.retain();
			self.emit(&NativeEvent::Press);
		}

		/// A scroll view's clip view moved its bounds: the user or the
		/// system scrolled. The document view is flipped, so the bounds
		/// origin is the content offset from the top-left corner.
		#[unsafe(method(boundsDidChange:))]
		fn bounds_did_change(&self, notification: &NSNotification) {
			let _keep_alive = self.retain();
			let Some(clip) = notification
				.object()
				.and_then(|object| object.downcast::<NSClipView>().ok())
			else {
				return;
			};
			let origin = clip.bounds().origin;
			self.emit(&NativeEvent::Scroll {
				offset_x: origin.x as f32,
				offset_y: origin.y as f32,
			});
		}

		/// A text field's action fired: the user pressed return.
		#[unsafe(method(submit:))]
		fn submit(&self, sender: Option<&AnyObject>) {
			let value = sender
				.and_then(|sender| sender.downcast_ref::<NSTextField>())
				.map(|field| field.stringValue().to_string())
				.unwrap_or_default();
			self.emit(&NativeEvent::Submit { value });
		}
	}

	unsafe impl NSObjectProtocol for ActionTarget {}

	unsafe impl NSControlTextEditingDelegate for ActionTarget {
		#[unsafe(method(controlTextDidChange:))]
		fn control_text_did_change(&self, notification: &NSNotification) {
			let _keep_alive = self.retain();
			let Some(field) = notification
				.object()
				.and_then(|object| object.downcast::<NSTextField>().ok())
			else {
				return;
			};
			let mut value = field.stringValue().to_string();

			// The field accepts more characters than the app allows, so
			// truncate to `max_length` before the proposal leaves. Platforms
			// that can refuse the insertion instead report the same value as
			// this one.
			if let Some(max_length) = self.ivars().max_length.get() {
				let truncated: String = value.chars().take(max_length).collect();

				if truncated != value {
					value = truncated;
					write_field(&field, &value);
				}
			}

			if field.isEnabled() && !field.isHiddenOrHasHiddenAncestor() {
				self.emit(&NativeEvent::Change { value });
			}

			if self.ivars().active.get()
				&& let Some(value) = self.ivars().value.borrow().as_deref()
			{
				write_field(&field, value);
			}
		}

		#[unsafe(method(controlTextDidBeginEditing:))]
		fn control_text_did_begin_editing(&self, notification: &NSNotification) {
			let _keep_alive = self.retain();
			// The field editor is a text view, and it exists from here
			// through end editing: this is where its correction and
			// continuous spell checking follow `autocorrect`.
			if !self.ivars().autocorrect.get()
				&& let Some(editor) = notification
					.object()
					.and_then(|object| object.downcast::<NSTextField>().ok())
					.and_then(|field| field.currentEditor())
					.and_then(|editor| editor.downcast::<NSTextView>().ok())
			{
				editor.setAutomaticSpellingCorrectionEnabled(false);
				editor.setContinuousSpellCheckingEnabled(false);
			}

			self.emit(&NativeEvent::Focus);
		}

		#[unsafe(method(controlTextDidEndEditing:))]
		fn control_text_did_end_editing(&self, _notification: &NSNotification) {
			self.emit(&NativeEvent::Blur);
		}
	}

	unsafe impl NSTextFieldDelegate for ActionTarget {}

	// A `TextArea`'s text view reports its edits and focus here.
	unsafe impl NSTextDelegate for ActionTarget {
		#[unsafe(method(textDidChange:))]
		fn text_did_change(&self, notification: &NSNotification) {
			let _keep_alive = self.retain();
			let Some(text) = notification
				.object()
				.and_then(|object| object.downcast::<NSText>().ok())
			else {
				return;
			};
			let mut value = text.string().to_string();

			// The view accepts more characters than the app allows, so
			// truncate to `max_length` before the proposal leaves.
			if let Some(max_length) = self.ivars().max_length.get() {
				let truncated: String = value.chars().take(max_length).collect();

				if truncated != value {
					value = truncated;
					write_area(&text, &value);
				}
			}

			if text.isEditable() && !text.isHiddenOrHasHiddenAncestor() {
				self.emit(&NativeEvent::Change { value });
			}

			if self.ivars().active.get()
				&& let Some(value) = self.ivars().value.borrow().as_deref()
			{
				write_area(&text, value);
			}

			show_placeholder(&text);
		}

		#[unsafe(method(textDidBeginEditing:))]
		fn text_did_begin_editing(&self, _notification: &NSNotification) {
			self.emit(&NativeEvent::Focus);
		}

		#[unsafe(method(textDidEndEditing:))]
		fn text_did_end_editing(&self, _notification: &NSNotification) {
			self.emit(&NativeEvent::Blur);
		}
	}

	unsafe impl NSTextViewDelegate for ActionTarget {}
);

impl ActionTarget {
	pub(crate) fn new(mtm: MainThreadMarker, node: NodeId, sink: Rc<EventSink>) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(ActionTargetIvars {
			node,
			sink,
			active: Cell::new(true),
			checked: Cell::new(false),
			mixed: Cell::new(false),
			radio_group: RefCell::new(None),
			slider: Cell::new(SliderState::default()),
			value: RefCell::new(None),
			max_length: Cell::new(None),
			autocorrect: Cell::new(true),
		});
		// SAFETY: `init` is `NSObject`'s designated initializer.
		unsafe { msg_send![super(this), init] }
	}

	pub(crate) fn emit(&self, event: &NativeEvent) {
		let _keep_alive = self.retain();
		let ivars = self.ivars();

		if ivars.active.get() {
			ivars.sink.emit(ivars.node, event);
		}
	}

	/// Remembers what the control's events need, and returns the text to
	/// write into a field, if any: nothing leaves what the person typed.
	pub(crate) fn sync_props(&self, props: &NativeProps) -> Option<String> {
		self.ivars().checked.set(props.checked.unwrap_or(false));
		self.ivars().mixed.set(props.indeterminate());
		self.ivars().radio_group.replace(props.radio_group.clone());
		self.ivars().slider.set(props.slider.unwrap_or_default());
		let value = props.field_text().map(str::to_owned);
		let before = self.ivars().value.replace(value.clone());
		self.ivars().max_length.set(props.max_length);
		self.ivars()
			.autocorrect
			.set(props.autocorrect.unwrap_or(true));

		// The app took its text away, so the field starts empty.
		value.or_else(|| before.map(|_| String::new()))
	}

	pub(crate) fn invalidate(&self) {
		self.ivars().active.set(false);
	}

	pub(crate) fn move_radio(&self, forward: bool) {
		let _keep_alive = self.retain();
		let group = self.ivars().radio_group.borrow().clone();

		if let Some(group) = group {
			self.ivars()
				.sink
				.move_radio(self.ivars().node, &group, forward);
		}
	}

	/// The state a checkbox or radio button shows for the app's own.
	pub(crate) fn choice(&self) -> NSControlStateValue {
		if self.ivars().mixed.get() {
			NSControlStateValueMixed
		} else {
			isize::from(self.ivars().checked.get())
		}
	}

	fn propose_checked(&self, button: &NSButton, checked: bool) {
		let _keep_alive = self.retain();
		let button = button.retain();

		if button.isEnabled()
			&& !button.isHiddenOrHasHiddenAncestor()
			&& checked != self.ivars().checked.get()
		{
			self.emit(&NativeEvent::Toggle { checked });
		}

		if self.ivars().active.get() {
			button.setState(self.choice());
		}

		self.ivars().sink.restore_radios();
	}

	fn propose_slider(&self, slider: &NSSlider, value: f64) {
		let _keep_alive = self.retain();
		let slider = slider.retain();

		if slider.isEnabled()
			&& !slider.isHiddenOrHasHiddenAncestor()
			&& let Some(value) = self.ivars().slider.get().proposed_value(value)
		{
			self.emit(&NativeEvent::ValueChange { value });
		}

		if self.ivars().active.get() {
			slider.setDoubleValue(self.ivars().slider.get().value());
		}
	}
}
