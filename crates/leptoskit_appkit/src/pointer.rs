//! Tooltips, hovering, and secondary clicks on the views that ask for them.

use std::rc::Rc;

use leptoskit_native::NativeEvent;
use leptoskit_native::NativeProps;
use leptoskit_yoga::NodeId;
use objc2::AnyThread;
use objc2::DefinedClass;
use objc2::MainThreadMarker;
use objc2::MainThreadOnly;
use objc2::Message;
use objc2::define_class;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::runtime::NSObjectProtocol;
use objc2::runtime::ProtocolObject;
use objc2::sel;
use objc2_app_kit::NSClickGestureRecognizer;
use objc2_app_kit::NSEvent;
use objc2_app_kit::NSEventModifierFlags;
use objc2_app_kit::NSGestureRecognizer;
use objc2_app_kit::NSGestureRecognizerDelegate;
use objc2_app_kit::NSTrackingArea;
use objc2_app_kit::NSTrackingAreaOptions;
use objc2_app_kit::NSView;
use objc2_app_kit::NSWindow;
use objc2_foundation::NSPoint;
use objc2_foundation::NSRect;
use objc2_foundation::NSString;

use crate::views::EventSink;

/// The bits of `buttonMask` that stand for the primary and secondary buttons.
const PRIMARY_BUTTON: usize = 1 << 0;
const SECONDARY_BUTTON: usize = 1 << 1;

/// The node a [`PointerTarget`] speaks for and where its events go.
struct PointerTargetIvars {
	node: NodeId,
	sink: Rc<EventSink>,
}

define_class!(
	// SAFETY:
	// - `NSObject` has no subclassing requirements.
	// - The class does not implement `Drop`; its ivars are dropped by objc2.
	#[unsafe(super(NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = PointerTargetIvars]
	/// Owns a view's tracking area and answers its secondary clicks.
	struct PointerTarget;

	impl PointerTarget {
		#[unsafe(method(mouseEntered:))]
		fn mouse_entered(&self, _event: &NSEvent) {
			self.emit(&NativeEvent::Hover { entered: true });
		}

		#[unsafe(method(mouseExited:))]
		fn mouse_exited(&self, _event: &NSEvent) {
			self.emit(&NativeEvent::Hover { entered: false });
		}

		#[unsafe(method(secondaryClick:))]
		fn secondary_click(&self, click: &NSClickGestureRecognizer) {
			if let Some(window) = click.view().and_then(|view| view.window()) {
				self.ask_for_menu(&window, click.locationInView(None));
			}
		}
	}

	unsafe impl NSObjectProtocol for PointerTarget {}

	// SAFETY: the method has the selector and types the protocol declares.
	unsafe impl NSGestureRecognizerDelegate for PointerTarget {
		/// Leaves the primary button to the view, except with Control held,
		/// and the secondary one to [`open_menu`] in a window without the
		/// keyboard.
		#[unsafe(method(gestureRecognizer:shouldAttemptToRecognizeWithEvent:))]
		fn should_attempt(&self, recognizer: &NSGestureRecognizer, event: &NSEvent) -> bool {
			if is_secondary(recognizer) {
				recognizer
					.view()
					.and_then(|view| view.window())
					.is_some_and(|window| window.isKeyWindow())
			} else {
				event.modifierFlags().contains(NSEventModifierFlags::Control)
			}
		}
	}
);

impl PointerTarget {
	fn new(mtm: MainThreadMarker, node: NodeId, sink: Rc<EventSink>) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(PointerTargetIvars { node, sink });
		// SAFETY: `init` is `NSObject`'s designated initializer.
		unsafe { msg_send![super(this), init] }
	}

	/// Reports a secondary click at `place`, in the window's coordinates.
	fn ask_for_menu(&self, window: &NSWindow, place: NSPoint) {
		let Some(content) = window.contentView() else {
			return;
		};
		// The surface counts from the top left corner of the window's content,
		// which is flipped as every view here is.
		let point = content.convertPoint_fromView(place, None);
		let y = if content.isFlipped() {
			point.y
		} else {
			content.bounds().size.height - point.y
		};
		self.emit(&NativeEvent::ContextMenu {
			x: point.x as f32,
			y: y as f32,
		});
	}

	fn emit(&self, event: &NativeEvent) {
		// A listener may replace the view that owns this target.
		let _keep_alive = self.retain();
		self.ivars().sink.emit(self.ivars().node, event);
	}
}

/// Whether a recognizer listens to the secondary button.
fn is_secondary(recognizer: &NSGestureRecognizer) -> bool {
	recognizer
		.downcast_ref::<NSClickGestureRecognizer>()
		.is_some_and(|click| click.buttonMask() == SECONDARY_BUTTON)
}

/// Opens the menu under the pointer in a window that doesn't have the
/// keyboard, and returns whether there is one. Up to macOS 26, no recognizer
/// hears of the secondary button there, and the click goes to the views.
pub(crate) fn open_menu(event: &NSEvent, window: &NSWindow) -> bool {
	if window.isKeyWindow() {
		return false;
	}

	let place = event.locationInWindow();
	let mut next = window.contentView().and_then(|content| {
		// SAFETY: the superview of a window's content is its frame, which
		// lives as long as the window.
		let frame = unsafe { content.superview() };
		content.hitTest(frame.map_or(place, |frame| frame.convertPoint_fromView(place, None)))
	});

	while let Some(view) = next {
		let target = view
			.gestureRecognizers()
			.iter()
			.find(|click| is_secondary(click))
			.and_then(|click| click.target())
			.and_then(|target| target.downcast::<PointerTarget>().ok());

		if let Some(target) = target {
			target.ask_for_menu(window, place);

			return true;
		}

		// SAFETY: the view was just found in the window, which keeps it.
		next = unsafe { view.superview() };
	}

	false
}

/// What one view has in place for the pointer now.
#[derive(Default)]
pub(crate) struct Pointer {
	tooltip: Option<String>,
	hover: Option<(Retained<NSTrackingArea>, Retained<PointerTarget>)>,
	menu: Option<(
		[Retained<NSClickGestureRecognizer>; 2],
		Retained<PointerTarget>,
	)>,
}

impl Pointer {
	/// Matches the tooltip, tracking area, and recognizer of `view` to
	/// `props`.
	pub(crate) fn sync(
		&mut self,
		mtm: MainThreadMarker,
		view: &NSView,
		node: NodeId,
		sink: &Rc<EventSink>,
		props: &NativeProps,
	) {
		if self.tooltip != props.tooltip {
			view.setToolTip(props.tooltip.as_deref().map(NSString::from_str).as_deref());
			self.tooltip.clone_from(&props.tooltip);
		}

		if props.tracks_hover.is_none() {
			self.stop_hovering(view);
		} else if self.hover.is_none() {
			let target = PointerTarget::new(mtm, node, Rc::clone(sink));
			// `InVisibleRect` follows the view's size and scrolling, so the
			// rectangle given here is never used.
			let options = NSTrackingAreaOptions::MouseEnteredAndExited
				| NSTrackingAreaOptions::ActiveInActiveApp
				| NSTrackingAreaOptions::InVisibleRect;
			// SAFETY: The owner implements both mouse methods, and `hover`
			// keeps it for as long as the view has the area.
			let area = unsafe {
				NSTrackingArea::initWithRect_options_owner_userInfo(
					NSTrackingArea::alloc(),
					NSRect::ZERO,
					options,
					Some(&target),
					None,
				)
			};
			view.addTrackingArea(&area);
			self.hover = Some((area, target));
		}

		if props.tracks_context_menu != Some(true) {
			self.stop_menu(view);
		} else if self.menu.is_none() {
			let target = PointerTarget::new(mtm, node, Rc::clone(sink));
			// AppKit reports a Control-click as a click of the primary button,
			// so it needs its own recognizer.
			let clicks = [SECONDARY_BUTTON, PRIMARY_BUTTON].map(|button| {
				// SAFETY: `secondaryClick:` takes the recognizer that sends
				// it, and `menu` keeps the target for as long as the view has
				// it.
				let click = unsafe {
					NSClickGestureRecognizer::initWithTarget_action(
						NSClickGestureRecognizer::alloc(mtm),
						Some(&target),
						Some(sel!(secondaryClick:)),
					)
				};
				click.setButtonMask(button);
				click.setDelegate(Some(ProtocolObject::from_ref(&*target)));
				view.addGestureRecognizer(&click);
				click
			});
			self.menu = Some((clicks, target));
		}
	}

	/// Takes everything off a view whose node is gone, so a view someone
	/// still retains reports nothing.
	pub(crate) fn stop(&mut self, view: &NSView) {
		self.stop_hovering(view);
		self.stop_menu(view);
	}

	fn stop_hovering(&mut self, view: &NSView) {
		if let Some((area, _)) = self.hover.take() {
			view.removeTrackingArea(&area);
		}
	}

	fn stop_menu(&mut self, view: &NSView) {
		if let Some((clicks, _)) = self.menu.take() {
			for click in clicks {
				view.removeGestureRecognizer(&click);
			}
		}
	}
}
