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
	let route = navigation.current();
	// A frame on someone else's page has no room for the app's chrome.
	if matches!(route, Route::OverlayClipper | Route::OverlayHighlights) {
		return ScrollView().class(ui::PAGE).children(children);
	}

	let body = match session {
		Session::Checking => ui::Loading::builder().what("your library").build(),
		Session::SignedOut => crate::sign_in::Form::builder().store(&store).build(),
		Session::SignedIn => View().class("gap-4").children(children),
	};

	let width = match session {
		Session::Checking | Session::SignedOut => "max-w-lg",

		Session::SignedIn => match route {
			Route::Library | Route::Reading | Route::Project(_) => "max-w-5xl",
			_ => "max-w-3xl",
		},
	};

	let header = View()
		.class(width)
		.class(
			"w-full self-center flex-row flex-wrap items-center justify-between gap-2 px-4 sm:px-6 py-3",
		)
		.child(
			navigation
				.link(Library, "Commonplace, your library")
				.class("min-h-11 justify-center")
				.child(Text("Commonplace").class(
					"font-serif text-2xl font-bold tracking-tight text-amber-800 dark:text-amber-300",
				)),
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
		.child(
			View()
				.class("border-b border-stone-200 dark:border-stone-800")
				.child(header),
		)
		.child(
			View()
				.class(width)
				.class("w-full self-center gap-4 p-4 sm:p-6 sm:py-8")
				.children(
					store
						.with(|state| state.notice.clone())
						.map(|notice| ui::Problem::builder().message(&notice).build().into_view()),
				)
				.child(body),
		)
}
