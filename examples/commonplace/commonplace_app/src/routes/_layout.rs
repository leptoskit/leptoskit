//! The frame around every screen, and the gate in front of it: someone who
//! isn't signed in sees the sign-in form instead.

use leptoskit::prelude::*;

use crate::routes::Library;
use crate::routes::Navigation;
use crate::routes::Route;
use crate::store::Session;
use crate::store::Store;
use crate::ui;

#[component]
pub fn Layout(children: Children, navigation: &Navigation) -> Element {
	let store = Store::current();
	let session = store.with(|state| state.session);
	// A frame on someone else's page has no room for the app's chrome.
	if matches!(
		navigation.current(),
		Route::OverlayClipper | Route::OverlayHighlights
	) {
		return View().class(ui::PAGE).children(children);
	}

	let body = match session {
		Session::Checking => ui::Loading::builder().what("your library").build(),
		Session::SignedOut => crate::sign_in::Form::builder().store(&store).build(),
		Session::SignedIn => View().class("gap-4").children(children),
	};

	let header = View()
		.class(
			"flex-row items-center justify-between border-b border-stone-200 px-6 py-3 \
				 dark:border-stone-800",
		)
		.child(
			navigation
				.link(Library, "Commonplace, your library")
				.child(Text("Commonplace").class("text-xl font-semibold text-amber-700")),
		);
	let header = if session == Session::SignedIn {
		header.child(
			ui::Secondary::builder()
				.label("Sign out")
				.on_press(move || Store::current().sign_out())
				.build(),
		)
	} else {
		header
	};

	ScrollView()
		.class(ui::PAGE)
		.children(Fragment::new().with(header))
		.child(
			View()
				.class("w-full max-w-3xl self-center gap-4 p-6")
				.children(
					Fragment::new()
						.with(match store.with(|state| state.notice.clone()) {
							Some(notice) => ui::Problem::builder().message(&notice).build(),
							None => View(),
						})
						.with(body),
				),
		)
}
