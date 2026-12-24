//! Sheets and popovers: the UIKit presentations behind `Modal` and `Popover`.
//!
//! A `Modal` is a form sheet and a `Popover` is a popover hanging from its
//! anchor's view, each in a view controller of its own that UIKit presents
//! over the one holding the rest of the tree. Neither one's view sits in its
//! parent's view: UIKit owns where an overlay goes, and the backend only
//! says when it shows, what it holds and how large that is.
//!
//! UIKit shows one overlay over another and takes them down together. It
//! shows nothing over one that is leaving the screen, and takes nothing down
//! that it has not finished showing. An overlay that has to wait does so in
//! [`Turns`].

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use leptoskit_native::NativeEvent;
use leptoskit_native::Placement;
use leptoskit_yoga::NodeId;
use objc2::DefinedClass;
use objc2::MainThreadMarker;
use objc2::MainThreadOnly;
use objc2::Message;
use objc2::define_class;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::rc::Weak;
use objc2::runtime::AnyObject;
use objc2::runtime::NSObject;
use objc2::runtime::NSObjectProtocol;
use objc2::runtime::ProtocolObject;
use objc2::sel;
use objc2_core_foundation::CGPoint;
use objc2_core_foundation::CGRect;
use objc2_core_foundation::CGSize;
use objc2_foundation::NSArray;
use objc2_foundation::NSObjectNSDelayedPerforming;
use objc2_foundation::NSSet;
use objc2_foundation::NSString;
use objc2_ui_kit::UIAdaptivePresentationControllerDelegate;
use objc2_ui_kit::UIColor;
use objc2_ui_kit::UIEvent;
use objc2_ui_kit::UIGestureRecognizer;
use objc2_ui_kit::UIGestureRecognizerState;
use objc2_ui_kit::UIKeyCommand;
use objc2_ui_kit::UIKeyInputEscape;
use objc2_ui_kit::UIKeyModifierFlags;
use objc2_ui_kit::UIModalPresentationStyle;
use objc2_ui_kit::UIPopoverArrowDirection;
use objc2_ui_kit::UIPopoverPresentationControllerDelegate;
use objc2_ui_kit::UIPresentationController;
use objc2_ui_kit::UIResponder;
use objc2_ui_kit::UITouch;
use objc2_ui_kit::UITraitCollection;
use objc2_ui_kit::UIUserInterfaceStyle;
use objc2_ui_kit::UIView;
use objc2_ui_kit::UIViewController;

use crate::accessibility::change_screen;
use crate::accessibility::cursor;
use crate::accessibility::first_element;
use crate::accessibility::move_cursor;
use crate::accessibility::title;
use crate::events::EventSink;

/// Which node an overlay speaks for, and where its request to close goes.
pub(crate) struct Dismissal {
	node: NodeId,
	sink: Rc<EventSink>,
	/// Whether the overlay is a popover, not a sheet.
	popover: bool,
}

impl Dismissal {
	/// Asks the app to close the overlay. The overlay stays as it is until
	/// the next tree says otherwise.
	fn request(&self) {
		self.sink.emit(self.node, &NativeEvent::Dismiss);
	}
}

/// One overlay's attempt to show, which says whether it is done: shown, shown
/// already, or no longer wanted.
type Turn = Box<dyn Fn() -> bool>;

/// What of one backend waits for an overlay to leave the screen.
#[derive(Default)]
pub(crate) struct Turns {
	/// The overlays to show.
	overlays: RefCell<Vec<Turn>>,
	/// Where `VoiceOver` goes, unless another overlay shows first.
	way_back: RefCell<Option<Weak<UIView>>>,
}

impl Turns {
	/// Tries `turn` now, and again after each overlay that leaves the screen
	/// until it is done.
	pub(crate) fn take(&self, turn: Turn) {
		if !turn() {
			self.overlays.borrow_mut().push(turn);
		}
	}

	/// Forgets every overlay that waits.
	pub(crate) fn clear(&self) {
		drop(self.overlays.take());
	}

	fn next(&self) {
		for turn in self.overlays.take() {
			self.take(turn);
		}
	}

	/// Sends `VoiceOver` to `view` once the overlay that is closing, or that
	/// is opening around it, has settled: it would take `VoiceOver` away again.
	/// Returns whether there is one.
	pub(crate) fn lead(&self, view: &UIView) -> bool {
		if let Some(around) = controller_of(view)
			&& around.isBeingPresented()
			&& let Some(overlay) = around.downcast_ref::<OverlayController>()
		{
			let arrival = Weak::from_retained(&view.retain());
			overlay.ivars().arrival.replace(Some(arrival));

			return true;
		}

		let mut way_back = self.way_back.borrow_mut();

		if way_back.is_some() {
			*way_back = Some(Weak::from_retained(&view.retain()));
		}

		way_back.is_some()
	}

	/// Sends `VoiceOver` back, or it would start at the top of the page.
	fn go_back(&self) {
		let view = self.way_back.take().and_then(|view| view.load());

		if let Some(view) = view.filter(|view| view.window().is_some()) {
			move_cursor(&view);
		}
	}
}

/// What an overlay's controller knows of it.
pub(crate) struct OverlayState {
	dismissal: Dismissal,
	turns: Rc<Turns>,
	/// Whether the app last asked for the overlay open. It can still be on
	/// screen when it is not wanted, until UIKit has finished showing it.
	wanted: Cell<bool>,
	/// Whether it was last asked to leave with an animation.
	animated: Cell<bool>,
	/// The text field to give focus back to when the overlay closes.
	opener: RefCell<Option<Weak<UIView>>>,
	/// Where `VoiceOver` was when the overlay opened.
	origin: RefCell<Option<Weak<UIView>>>,
	/// Whether UIKit is about to have the overlay on screen, and `VoiceOver`
	/// is to go to `arrival` then, or to the first element. Unless it is told
	/// which, it goes to the one it was on the last time the overlay was open.
	arriving: Cell<bool>,
	arrival: RefCell<Option<Weak<UIView>>>,
}

define_class!(
	// SAFETY:
	// - `UIViewController` is initialized through its designated
	//   initializer, which `OverlayController::new` calls.
	// - The class does not implement `Drop`; its ivars are dropped by objc2.
	#[unsafe(super(UIViewController, UIResponder, NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = OverlayState]
	/// The controller UIKit presents for one overlay. It keeps what the
	/// overlay holds inside the safe area, and turns Escape and the
	/// `VoiceOver` escape gesture into a request to close.
	pub(crate) struct OverlayController;

	impl OverlayController {
		#[unsafe(method(viewDidLayoutSubviews))]
		fn layout(&self) {
			// SAFETY: `UIViewController` implements this lifecycle selector.
			unsafe {
				let _: () = msg_send![super(self), viewDidLayoutSubviews];
			}
			let Some(view) = self.view() else {
				return;
			};
			let bounds = view.bounds().size;
			let insets = view.safeAreaInsets();

			for holder in &view.subviews() {
				let size = holder.frame().size;
				// A popover's arrow takes part of the view, which the safe
				// area leaves out. A sheet can be wider than what it holds.
				let x = if self.ivars().dismissal.popover {
					insets.left
				} else {
					let room = bounds.width - insets.left - insets.right;
					insets.left + ((room - size.width) / 2.0).max(0.0)
				};
				holder.setFrame(CGRect::new(CGPoint::new(x, insets.top), size));
			}
		}

		#[unsafe(method(viewDidAppear:))]
		fn appeared(&self, animated: bool) {
			// SAFETY: `UIViewController` implements this lifecycle selector.
			unsafe {
				let _: () = msg_send![super(self), viewDidAppear: animated];
			}
			self.settle_soon();
		}

		#[unsafe(method(viewDidDisappear:))]
		fn disappeared(&self, animated: bool) {
			// SAFETY: `UIViewController` implements this lifecycle selector.
			unsafe {
				let _: () = msg_send![super(self), viewDidDisappear: animated];
			}
			self.settle_soon();
		}

		/// UIKit has finished showing the overlay or taking it down.
		#[unsafe(method(settled:))]
		fn settled(&self, _sender: Option<&AnyObject>) {
			if !self.ivars().wanted.get() {
				self.take_down();
			} else if self.ivars().arriving.take() {
				let arrival = self.ivars().arrival.take().and_then(|view| view.load());
				let start = arrival.or_else(|| self.view().and_then(|view| first_element(&view)));
				change_screen(start.as_deref());
			}

			self.ivars().turns.next();

			if self.presentingViewController().is_none() {
				self.ivars().turns.go_back();
			}
		}

		#[unsafe(method(accessibilityPerformEscape))]
		fn accessibility_escape(&self) -> bool {
			self.ivars().dismissal.request();
			true
		}

		#[unsafe(method_id(keyCommands))]
		fn key_commands(&self) -> Option<Retained<NSArray<UIKeyCommand>>> {
			// SAFETY: `dismissRequested:` is implemented below, and UIKit
			// exports the Escape input string.
			let escape = unsafe {
				UIKeyCommand::keyCommandWithInput_modifierFlags_action(
					UIKeyInputEscape,
					UIKeyModifierFlags::empty(),
					sel!(dismissRequested:),
					self.mtm(),
				)
			};
			Some(NSArray::from_retained_slice(&[escape]))
		}

		#[unsafe(method(dismissRequested:))]
		fn dismiss_requested(&self, _sender: Option<&AnyObject>) {
			self.ivars().dismissal.request();
		}
	}

	unsafe impl NSObjectProtocol for OverlayController {}
);

impl OverlayController {
	fn new(mtm: MainThreadMarker, dismissal: Dismissal, turns: &Rc<Turns>) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(OverlayState {
			dismissal,
			turns: Rc::clone(turns),
			wanted: Cell::new(false),
			animated: Cell::new(false),
			opener: RefCell::new(None),
			origin: RefCell::new(None),
			arriving: Cell::new(false),
			arrival: RefCell::new(None),
		});
		// SAFETY: A nil nib name and bundle initialize a programmatically
		// built `UIViewController` through its designated initializer.
		unsafe {
			msg_send![super(this), initWithNibName: Option::<&NSString>::None, bundle: Option::<&objc2_foundation::NSBundle>::None]
		}
	}

	/// Calls `settled:` in the next turn of the run loop. UIKit still counts
	/// the overlay as coming or going while it says that it is done.
	fn settle_soon(&self) {
		// SAFETY: `settled:` is implemented above and takes any argument.
		unsafe {
			self.performSelector_withObject_afterDelay(sel!(settled:), None, 0.0);
		}
	}

	/// Takes the overlay down, along with anything presented over it.
	fn take_down(&self) {
		// UIKit ignores this while it is still showing the overlay, which can
		// last until a later turn of the run loop even without animation.
		// `settled:` comes back to it then.
		if self.isBeingDismissed() || self.isBeingPresented() {
			return;
		}

		// Asking the presenter, not the controller itself, takes this one
		// down even when it has presented something of its own.
		if let Some(presenter) = self.presentingViewController() {
			presenter.dismissViewControllerAnimated_completion(self.ivars().animated.get(), None);
		}
	}
}

/// What a popover shows, and whether a finger has come down outside it.
pub(crate) struct OutsideState {
	inside: Weak<UIView>,
	happened: Cell<bool>,
}

define_class!(
	// SAFETY:
	// - `UIGestureRecognizer` is initialized through its designated
	//   initializer, which `OutsideTouch::new` calls.
	// - The class does not implement `Drop`; its ivars are dropped by objc2.
	#[unsafe(super(UIGestureRecognizer, NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = OutsideState]
	/// Notes a finger put down outside a popover. It recognizes nothing, so
	/// it delays and cancels no touch.
	pub(crate) struct OutsideTouch;

	impl OutsideTouch {
		#[unsafe(method(touchesBegan:withEvent:))]
		fn began(&self, touches: &NSSet<UITouch>, _event: &UIEvent) {
			if let Some(inside) = self.ivars().inside.load()
				&& touches.iter().any(|touch| {
					!touch
						.view()
						.is_some_and(|view| view.isDescendantOfView(&inside))
				}) {
				self.ivars().happened.set(true);
			}

			self.setState(UIGestureRecognizerState::Failed);
		}
	}

	unsafe impl NSObjectProtocol for OutsideTouch {}
);

impl OutsideTouch {
	fn new(mtm: MainThreadMarker, inside: Weak<UIView>) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(OutsideState {
			inside,
			happened: Cell::new(false),
		});
		// SAFETY: A recognizer without a target is initialized through its
		// designated initializer.
		unsafe {
			msg_send![super(this), initWithTarget: Option::<&AnyObject>::None, action: Option::<objc2::runtime::Sel>::None]
		}
	}
}

/// What answers for an overlay when UIKit wishes to take it down.
pub(crate) struct PresentationState {
	dismissal: Dismissal,
	outside: Retained<OutsideTouch>,
}

define_class!(
	// SAFETY:
	// - `NSObject` has no subclassing requirements.
	// - The class does not implement `Drop`; its ivars are dropped by objc2.
	#[unsafe(super(NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = PresentationState]
	/// Turns UIKit's own wish to take an overlay down (a swipe on a sheet, a
	/// press outside a popover) into a request the app answers.
	pub(crate) struct PresentationDelegate;

	unsafe impl NSObjectProtocol for PresentationDelegate {}

	unsafe impl UIAdaptivePresentationControllerDelegate for PresentationDelegate {
		#[unsafe(method(presentationControllerShouldDismiss:))]
		fn should_dismiss(&self, _presentation: &UIPresentationController) -> bool {
			// A press outside a popover ends here. A sheet's swipe goes on
			// to `presentationControllerDidAttemptToDismiss:`. UIKit also asks
			// whenever assistive technology reads the screen, to know whether
			// to offer a way out, and that is no wish to close.
			let state = self.ivars();

			if state.dismissal.popover && state.outside.ivars().happened.replace(false) {
				state.dismissal.request();
			}

			// The app closes it by building the next tree without it open.
			false
		}

		#[unsafe(method(presentationControllerDidAttemptToDismiss:))]
		fn did_attempt_to_dismiss(&self, _presentation: &UIPresentationController) {
			if !self.ivars().dismissal.popover {
				self.ivars().dismissal.request();
			}
		}

		#[unsafe(method(adaptivePresentationStyleForPresentationController:traitCollection:))]
		fn adaptive_style(
			&self,
			_presentation: &UIPresentationController,
			_traits: &UITraitCollection,
		) -> UIModalPresentationStyle {
			// A popover stays a popover on a phone, and does not turn into a
			// sheet that covers the control it hangs from.
			UIModalPresentationStyle::None
		}
	}

	unsafe impl UIPopoverPresentationControllerDelegate for PresentationDelegate {}
);

impl PresentationDelegate {
	fn new(
		mtm: MainThreadMarker,
		dismissal: Dismissal,
		outside: Retained<OutsideTouch>,
	) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(PresentationState { dismissal, outside });
		// SAFETY: `init` is `NSObject`'s designated initializer.
		unsafe { msg_send![super(this), init] }
	}
}

/// The view controller whose view holds `view`, found along the responder
/// chain.
fn controller_of(view: &UIView) -> Option<Retained<UIViewController>> {
	let mut responder = view.nextResponder();

	while let Some(current) = responder {
		match current.downcast::<UIViewController>() {
			Ok(controller) => return Some(controller),
			Err(other) => responder = other.nextResponder(),
		}
	}

	None
}

/// The controller to present over: the one holding `view`, once it is in a
/// window, or whatever that one has already presented besides `presented`.
fn presenter(view: &UIView, presented: &Presented) -> Option<Retained<UIViewController>> {
	view.window()?;
	let mut controller = controller_of(view)?;

	while let Some(above) = controller.presentedViewController() {
		if std::ptr::eq(&raw const *above, &raw const *presented.controller()) {
			break;
		}

		controller = above;
	}

	Some(controller)
}

/// Whether `top`, or something under it, is on its way off screen. UIKit would
/// take down what is shown over it now as well.
fn is_leaving(top: Retained<UIViewController>) -> bool {
	let mut current = Some(top);

	while let Some(controller) = current {
		if controller.isBeingDismissed()
			|| controller
				.downcast_ref::<OverlayController>()
				.is_some_and(|overlay| !overlay.ivars().wanted.get())
		{
			return true;
		}

		current = controller.presentingViewController();
	}

	false
}

/// The view with the keyboard among `view` and those inside it.
fn first_responder(view: &UIView) -> Option<Retained<UIView>> {
	if view.isFirstResponder() {
		return Some(view.retain());
	}

	view.subviews()
		.iter()
		.find_map(|child| first_responder(&child))
}

/// Which side of its anchor a popover `height` high goes on: the wanted one,
/// unless only the other has room for it, as above a field that the on-screen
/// keyboard has come up to.
fn opens_above(anchor: &UIView, wanted: bool, height: f64, page: &UIView) -> bool {
	/// What UIKit adds to a popover's height: its arrow, and the gap it keeps
	/// to the edge of the screen.
	const ARROW_AND_MARGIN: f64 = 24.0;

	let Some(window) = anchor.window() else {
		return wanted;
	};
	let screen = window.bounds();
	let insets = window.safeAreaInsets();
	let place = anchor.convertRect_toView(anchor.bounds(), Some(&window));
	let keyboard = page.convertRect_toView(page.keyboardLayoutGuide().layoutFrame(), Some(&window));
	// The guide has no place until the page has been laid out with it.
	let bottom = if keyboard.size.width > 0.0 {
		keyboard.origin.y
	} else {
		screen.size.height - insets.bottom
	};
	let above = place.origin.y - insets.top;
	let below = bottom - place.origin.y - place.size.height;
	let needed = height + ARROW_AND_MARGIN;

	if wanted {
		above >= needed || above >= below
	} else {
		below < needed && above > below
	}
}

/// What takes focus once an overlay is shown.
pub(crate) struct FocusTarget {
	pub(crate) view: Retained<UIView>,
	/// Whether it is a text field or a text area, which raises the keyboard.
	/// iOS has no keyboard focus for anything else without a hardware
	/// keyboard.
	pub(crate) text: bool,
}

impl FocusTarget {
	/// Moves the keyboard to a text field, and the `VoiceOver` cursor, which
	/// goes along only when the keyboard comes up for it. The cursor follows
	/// once an overlay that is opening or closing has settled, and to `start`
	/// when there is one.
	pub(crate) fn take(&self, turns: &Turns, start: Option<&UIView>) {
		if self.text {
			self.view.becomeFirstResponder();
		}

		let start = start.unwrap_or(&self.view);

		if !turns.lead(start) {
			move_cursor(start);
		}
	}
}

/// One overlay's presentation: the controller UIKit presents, and the view
/// inside it that holds the overlay's own view.
#[derive(Clone)]
pub(crate) struct Presented {
	controller: Retained<OverlayController>,
	/// The presentation holds its delegate weakly.
	delegate: Retained<PresentationDelegate>,
	/// Sized to what the overlay shows, and placed by the controller.
	holder: Retained<UIView>,
}

impl Presented {
	/// A presentation for `node` that holds `view` and is not yet shown.
	pub(crate) fn new(
		mtm: MainThreadMarker,
		node: NodeId,
		sink: &Rc<EventSink>,
		turns: &Rc<Turns>,
		popover: bool,
		view: &UIView,
	) -> Self {
		let dismissal = || Dismissal {
			node,
			sink: Rc::clone(sink),
			popover,
		};
		let controller = OverlayController::new(mtm, dismissal(), turns);
		let holder = UIView::initWithFrame(UIView::alloc(mtm), CGRect::ZERO);
		holder.addSubview(view);
		controller.setModalPresentationStyle(if popover {
			UIModalPresentationStyle::Popover
		} else {
			UIModalPresentationStyle::FormSheet
		});
		let mut inside = Weak::default();

		if let Some(root) = controller.view() {
			root.addSubview(&holder);
			// Laid out with the view, for a popover opened over this overlay.
			let _guide = root.keyboardLayoutGuide();
			inside = Weak::from_retained(&root);

			if !popover {
				root.setBackgroundColor(Some(&UIColor::systemBackgroundColor()));
			}
		}

		let delegate = PresentationDelegate::new(mtm, dismissal(), OutsideTouch::new(mtm, inside));

		Self {
			controller,
			delegate,
			holder,
		}
	}

	/// The controller UIKit presents.
	pub(crate) fn controller(&self) -> &UIViewController {
		&self.controller
	}

	fn outside(&self) -> &OutsideTouch {
		&self.delegate.ivars().outside
	}

	/// Whether UIKit is presenting the overlay.
	pub(crate) fn is_shown(&self) -> bool {
		self.controller.presentingViewController().is_some() && !self.controller.isBeingDismissed()
	}

	/// Follows the app's explicit colour scheme.
	pub(crate) fn set_appearance(&self, style: UIUserInterfaceStyle) {
		self.controller.setOverrideUserInterfaceStyle(style);
	}

	/// Sizes the presentation to `size`, which is what it shows.
	pub(crate) fn resize(&self, size: CGSize) {
		if self.holder.frame().size != size {
			self.holder
				.setFrame(CGRect::new(self.holder.frame().origin, size));

			if let Some(root) = self.controller.view() {
				root.setNeedsLayout();
			}
		}

		if self.controller.preferredContentSize() != size {
			self.controller.setPreferredContentSize(size);
		}
	}

	/// Sizes a modal's sheet to `content`: the part of the modal's own `view`
	/// that holds something. The modal covers the viewport.
	pub(crate) fn fit_sheet(&self, view: &UIView, content: CGRect) {
		view.setFrame(CGRect::new(
			CGPoint::new(-content.origin.x, -content.origin.y),
			view.frame().size,
		));
		self.resize(content.size);
	}

	/// Shows the overlay over the page that holds `from`, then moves focus to
	/// `focus`. A popover hangs from `from`, on the side `placement` says.
	///
	/// When another overlay is still leaving the screen, this one is shown
	/// once that is gone.
	pub(crate) fn show(
		&self,
		from: &UIView,
		placement: Option<Placement>,
		focus: Option<FocusTarget>,
		animated: bool,
	) {
		self.controller.ivars().wanted.set(true);
		let overlay = self.clone();
		let from = from.retain();

		self.controller.ivars().turns.take(Box::new(move || {
			overlay.attempt(&from, placement, focus.as_ref(), animated)
		}));
	}

	/// Shows the overlay if nothing is in its way. Returns whether there is
	/// nothing more to do.
	fn attempt(
		&self,
		from: &UIView,
		placement: Option<Placement>,
		focus: Option<&FocusTarget>,
		animated: bool,
	) -> bool {
		let state = self.controller.ivars();
		let shown = self.is_shown();
		let below = if shown {
			self.controller.presentingViewController()
		} else {
			presenter(from, self)
		};

		let (true, Some(below)) = (state.wanted.get(), below) else {
			return true;
		};

		if self.controller.isBeingDismissed() || is_leaving(below.clone()) {
			return false;
		}

		if shown {
			return true;
		}

		let origin = cursor().as_ref().map(Weak::from_retained);
		state.arriving.set(true);
		state.arrival.take();
		self.present(from, placement, &below, animated);

		if !self.is_shown() {
			return false;
		}

		// One that opens in the place of another was opened from what is gone.
		state.origin.replace(state.turns.way_back.take().or(origin));

		if let Some(focus) = focus {
			let inside = self
				.controller
				.view()
				.is_some_and(|root| focus.view.isDescendantOfView(&root));

			if inside {
				let first = from.window().and_then(|window| first_responder(&window));
				state
					.opener
					.replace(first.as_ref().map(Weak::from_retained));
			}

			// Someone who types in the field of a list goes on typing.
			if inside || !focus.view.isFirstResponder() {
				let start = (inside && !focus.text).then(|| self.title()).flatten();
				focus.take(&state.turns, start.as_deref());
			}
		}

		true
	}

	/// The view that shows the overlay's name. `VoiceOver` says no more of a
	/// button in a dialog than the button's name, so it starts here, as in the
	/// system's alerts.
	fn title(&self) -> Option<Retained<UIView>> {
		title(&*self.holder.subviews().firstObject()?)
	}

	fn present(
		&self,
		from: &UIView,
		placement: Option<Placement>,
		below: &UIViewController,
		animated: bool,
	) {
		// UIKit makes a new presentation controller for each presentation,
		// so the delegate is set each time.
		if let Some(placement) = placement {
			if let Some(popover) = self.controller.popoverPresentationController() {
				let height = self.holder.frame().size.height;
				let above = below.view().map_or_else(
					|| placement.is_above(),
					|page| opens_above(from, placement.is_above(), height, &page),
				);
				popover.setSourceView(Some(from));
				popover.setSourceRect(from.bounds());
				// The arrow points at the anchor, from the side the popover is
				// on.
				popover.setPermittedArrowDirections(if above {
					UIPopoverArrowDirection::Down
				} else {
					UIPopoverArrowDirection::Up
				});

				// SAFETY: the delegate outlives the presentation: `self`
				// retains it, and `hide` runs before `self` is dropped.
				unsafe {
					popover.setDelegate(Some(ProtocolObject::from_ref(&*self.delegate)));
				}
			}

			self.outside().ivars().happened.set(false);

			if let Some(window) = from.window() {
				window.addGestureRecognizer(self.outside());
			}
		} else if let Some(presentation) = self.controller.presentationController() {
			// SAFETY: as above.
			unsafe {
				presentation.setDelegate(Some(ProtocolObject::from_ref(&*self.delegate)));
			}
		}

		below.presentViewController_animated_completion(&self.controller, animated, None);
	}

	/// Takes the overlay down, along with anything presented over it, and
	/// gives focus back to the text field that had it.
	pub(crate) fn hide(&self, animated: bool) {
		let state = self.controller.ivars();
		state.wanted.set(false);
		state.animated.set(animated);

		if let Some(window) = self.outside().view() {
			window.removeGestureRecognizer(self.outside());
		}

		if let Some(origin) = state.origin.take() {
			// One in another closes after it, and was opened from what is gone
			// too.
			state.turns.way_back.borrow_mut().get_or_insert(origin);
		}

		self.controller.take_down();
		let opener = state.opener.take().and_then(|opener| opener.load());

		if let (Some(opener), Some(root)) = (opener, self.controller.view())
			&& let Some(window) = opener.window()
			&& first_responder(&window).is_none_or(|first| first.isDescendantOfView(&root))
		{
			opener.becomeFirstResponder();
		}
	}

	/// Asks to close as the `VoiceOver` escape gesture and the Escape key do.
	pub(crate) fn cancel(&self) {
		self.controller.ivars().dismissal.request();
	}
}
