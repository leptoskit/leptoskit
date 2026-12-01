//! The browser's side of what a guest asks its host for, under the same names
//! as `guest`.

use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;

use crate::Error;
use crate::lifecycle::AppState;

fn document() -> Result<web_sys::Document, Error> {
	web_sys::window()
		.and_then(|window| window.document())
		.ok_or(Error::Unavailable)
}

fn state(document: &web_sys::Document) -> AppState {
	match document.visibility_state() {
		web_sys::VisibilityState::Hidden => AppState::Background,
		_ => AppState::Active,
	}
}

/// Whether the person can see the page now, from `document.visibilityState`:
/// [`AppState::Active`] or [`AppState::Background`].
///
/// # Errors
///
/// [`Error::Unavailable`] without a document, such as in a worker.
#[allow(
	clippy::unused_async,
	reason = "the guest's app_state waits for its host; shared code awaits either"
)]
pub async fn app_state() -> Result<AppState, Error> {
	Ok(state(&document()?))
}

/// Waits for the page to be in a state other than `from`, and returns it: at
/// once when it already is. Dropping the future stops waiting.
///
/// # Errors
///
/// As [`app_state`].
pub async fn app_state_change(from: AppState) -> Result<AppState, Error> {
	let document = document()?;
	let (sender, receiver) = oneshot::channel();
	let sender = RefCell::new(Some(sender));
	let changed = Rc::new({
		let document = document.clone();

		move || {
			let now = state(&document);

			if now != from
				&& let Some(sender) = sender.borrow_mut().take()
			{
				// A dispatched callback can outlive a cancelled receiver.
				let _ = sender.send(now);
			}
		}
	});
	// Listen before sampling so a change between the two is not missed.
	let listener = {
		let changed = Rc::clone(&changed);
		gloo_events::EventListener::new(&document, "visibilitychange", move |_| changed())
	};
	changed();
	let result = receiver.await.map_err(|_| Error::Cancelled);
	drop(listener);
	result
}
