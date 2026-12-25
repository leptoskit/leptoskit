//! Moving keyboard focus once.
//!
//! [`Element::focused`](crate::Element::focused) holds focus on a widget for
//! as long as it is true: after every commit, focus goes back there. That
//! suits a chat prompt. It does not suit focus that should move once, such
//! as landing in the code field after a code is sent, or going back to the
//! button that opened a menu: the next unrelated commit would pull focus
//! back after the person has moved on.
//!
//! A [`FocusRequest`] moves focus once per call to
//! [`request`](FocusRequest::request):
//!
//! ```
//! use leptoskit_native::Element;
//! use leptoskit_native::FocusRequest;
//! use leptoskit_native::components::Button;
//! use leptoskit_native::components::TextInput;
//! use leptoskit_native::components::View;
//!
//! fn sign_in() -> Element {
//! 	let to_code = FocusRequest::new();
//!
//! 	View()
//! 		.child(Button("Send code").on_press(move || to_code.request()))
//! 		.child(TextInput().aria_label("Code").focus_on(&to_code))
//! }
//! # leptoskit_native::reactive::Owner::new().with(sign_in);
//! ```

use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use leptoskit_reactive::Get;
use leptoskit_reactive::Owner;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::use_context;

use crate::Element;
use crate::remember::remember;

/// A handle that moves keyboard focus to one widget, once per request.
///
/// Create it in the screen or component that owns the widget, give it to the
/// widget with [`Element::focus_on`](crate::Element::focus_on), and call
/// [`request`](Self::request) from any handler. It is `Copy`, so handlers can
/// capture it freely.
///
/// The handle is [remembered](crate::remember), so the same one comes back
/// each time the screen builds, and the screen builds again when focus is
/// requested.
///
/// A screen built outside a running app, as a test that builds one tree and
/// inspects it does, has nowhere to keep the request. The handle is inert
/// there: [`request`](Self::request) does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusRequest {
	/// The serial of the latest request, or zero before the first. `None`
	/// outside a reactive owner, where no signal can live.
	latest: Option<RwSignal<u64>>,
}

/// The serial the next request takes. Serials are unique across every
/// handle, so a renderer can tell a request it has already carried out from
/// a new one without knowing which handle made it.
static NEXT: AtomicU64 = AtomicU64::new(1);

impl FocusRequest {
	/// A request nobody has made yet.
	#[must_use]
	#[track_caller]
	pub fn new() -> Self {
		// `remember` is called here, not in a closure, so it sees the caller's
		// location: each call site keeps its own handle whatever order the
		// screen builds them in.
		let latest = if Owner::current().is_some() {
			Some(remember(|| 0))
		} else {
			None
		};

		Self { latest }
	}

	/// Moves focus to the widget this request was given to, once, after the
	/// next commit.
	pub fn request(&self) {
		if let Some(latest) = self.latest {
			latest.set(NEXT.fetch_add(1, Ordering::Relaxed));
		}
	}

	/// The serial of the latest request, or `None` before the first. Reading
	/// it subscribes the build, so a request rebuilds the screen.
	pub(crate) fn serial(&self) -> Option<u64> {
		let serial = self.latest?.get();

		(serial > 0).then_some(serial)
	}
}

/// The screen someone has just come to.
///
/// A router provides it as reactive context when it goes to another route, and
/// the new screen's level 1 heading asks for focus once. That moves the cursor
/// of a phone's screen reader there, and has a computer's say the heading, so
/// someone who doesn't see the screen knows where they are. A heading that has
/// to wait for its data asks when it shows. After going back the router leads
/// to the link that was followed instead, with [`lead_to`](Self::lead_to).
///
/// On the web the router leaves this alone and says the page's title.
///
/// ```
/// use leptoskit_native::Arrival;
/// use leptoskit_native::components::Heading;
/// use leptoskit_native::reactive::provide_context;
///
/// # leptoskit_native::reactive::Owner::new().with(|| {
/// provide_context(Arrival::now());
///
/// assert!(Heading(1, "Bill").props.focus_request.is_some());
/// assert_eq!(Heading(2, "Rooms").props.focus_request, None);
/// # });
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Arrival {
	serial: u64,
}

impl Arrival {
	/// Someone comes to a screen now. The default is a screen nobody has come
	/// to, such as the first one of an app.
	#[must_use]
	pub fn now() -> Self {
		Self {
			serial: NEXT.fetch_add(1, Ordering::Relaxed),
		}
	}

	/// Leads to the first element of `screen` that is `wanted`, instead of to
	/// its heading, and returns whether there is one. A router uses it for the
	/// link someone comes back to.
	pub fn lead_to(self, screen: &mut Element, wanted: impl Fn(&Element) -> bool) -> bool {
		fn find<'a>(
			element: &'a mut Element,
			wanted: &impl Fn(&Element) -> bool,
		) -> Option<&'a mut Element> {
			if wanted(element) {
				return Some(element);
			}

			element
				.children
				.iter_mut()
				.find_map(|child| find(child, wanted))
		}

		fn leave(element: &mut Element, request: Option<u64>) {
			if element.props.focus_request == request {
				element.props.focus_request = None;
			}

			for child in &mut element.children {
				leave(child, request);
			}
		}

		if self.serial == 0 || find(screen, &wanted).is_none() {
			return false;
		}
		let request = Some(self.serial);
		leave(screen, request);

		if let Some(element) = find(screen, &wanted) {
			element.props.focus_request = request;
		}

		true
	}

	/// The focus request for the heading of the screen being built.
	pub(crate) fn request() -> Option<u64> {
		use_context::<Self>()
			.map(|arrival| arrival.serial)
			.filter(|&serial| serial > 0)
	}
}

impl Default for FocusRequest {
	#[track_caller]
	fn default() -> Self {
		Self::new()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::remember::ScreenState;

	#[test]
	fn a_request_survives_a_rebuild_and_each_one_is_new() {
		Owner::new().with(|| {
			let state = ScreenState::new();
			state.provide();
			let first = state.build(FocusRequest::new);
			assert_eq!(first.serial(), None);

			first.request();
			let again = state.build(FocusRequest::new);
			assert_eq!(again, first);
			let requested = again.serial().expect("a request was made");

			again.request();
			assert!(first.serial().expect("a second request") > requested);
		});
	}

	#[test]
	fn a_request_outside_a_running_app_does_nothing() {
		let request = FocusRequest::new();

		request.request();
		assert_eq!(request.serial(), None);
	}

	#[test]
	fn two_requests_in_one_build_are_separate() {
		Owner::new().with(|| {
			let state = ScreenState::new();
			state.provide();
			let (menu, code) = state.build(|| (FocusRequest::new(), FocusRequest::new()));

			menu.request();
			assert!(menu.serial().is_some());
			assert_eq!(code.serial(), None);
		});
	}

	#[test]
	fn a_handle_follows_its_call_site_when_the_build_order_changes() {
		fn menu() -> FocusRequest {
			FocusRequest::new()
		}
		fn code() -> FocusRequest {
			FocusRequest::new()
		}

		Owner::new().with(|| {
			let state = ScreenState::new();
			state.provide();
			let (first_menu, _) = state.build(|| (menu(), code()));
			first_menu.request();

			// The next build makes the code handle first, as a screen does
			// when a branch above the menu appears.
			let (second_code, second_menu) = state.build(|| (code(), menu()));
			assert_eq!(second_menu, first_menu);
			assert_eq!(second_code.serial(), None);
		});
	}
}
