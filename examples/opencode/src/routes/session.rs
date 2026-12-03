//! `/session`: the conversation, its prompt, and the context sidebar on wide
//! screens.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::Action;
use crate::Store;
use crate::ui::Prompt;
use crate::ui::session;

/// The open session.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Session;

/// A tab, the conversation pinned to its newest message, the prompt, and the
/// sidebar once the terminal is wider than 120 cells.
#[component]
pub fn Page() -> Element {
	let store = Store::current();
	let reply = {
		let store = store.clone();
		move || store.apply(Action::Reply)
	};

	store.with(|state| {
		View()
			.class("flex-1")
			.child(session::Tabs::builder().state(state).build())
			.child(
				View()
					.class("flex-1 flex-row")
					.child(
						View()
							.class("flex-1 px-4 pb-4")
							.child(session::Conversation::builder().state(state).build())
							.child(
								Prompt::builder()
									.store(&store)
									.placeholder("")
									.submit(reply)
									.build(),
							)
							.child(session::Footer::builder().state(state).build()),
					)
					.child(session::Sidebar::builder().state(state).build()),
			)
	})
}
