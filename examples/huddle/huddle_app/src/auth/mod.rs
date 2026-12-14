//! Signing in, in front of everything else.
//!
//! `sign_in.rs` is the screen `leptoskit generate auth` writes: an email
//! address, then the code emailed to it. In development the code is at
//! `/_leptoskit/mail` on the server. A debug build in the browser adds
//! buttons that sign in as one of three teammates at once, through the
//! server's dev sign-in route, so two browser windows can be two people in
//! seconds.

mod sign_in;

use leptoskit::prelude::*;
pub use sign_in::SignIn;

/// The sign-in screen, centred, with the development shortcuts under it.
#[component]
pub fn Screen(sign_in: SignIn) -> Element {
	ScrollView()
		.class("min-h-screen bg-slate-950 text-white")
		.child(
			View()
				.class("items-center gap-5 px-4 py-6 sm:gap-6 sm:py-12")
				.child(
					View()
						.class("w-full max-w-[420px] items-center gap-2")
						.child(
							Text("Huddle").class(
								"text-3xl sm:text-4xl font-bold tracking-tight text-indigo-300",
							),
						)
						.child(
							Text("A team chat and task board, live on every device.")
								.class("text-center text-base leading-normal text-slate-300"),
						),
				)
				// The generated form normally occupies the whole viewport.
				.child(sign_in.screen().class("w-full max-w-[420px] min-h-0! p-0!"))
				.children(dev_sign_in()),
		)
}

/// Buttons that sign in as a teammate without a code: debug builds, in the
/// browser, where the server's dev sign-in sets the session cookie.
#[cfg(all(feature = "web", debug_assertions))]
#[allow(
	clippy::unnecessary_wraps,
	reason = "the same signature as the build without the buttons"
)]
fn dev_sign_in() -> Option<Element> {
	let shortcut = "min-h-11 rounded-lg bg-slate-800 hover:bg-slate-700 px-4 py-2 font-semibold";
	let client = leptoskit::query::use_query_client();
	let as_teammate = move |email: &'static str| {
		let client = client.clone();
		move || {
			let body = serde_json::json!({ "email": email }).to_string();
			let client = client.clone();
			leptoskit::reactive::spawn_local(async move {
				let signed_in = leptoskit::auth::client::send(
					leptoskit::auth::client::Method::Post,
					"/auth/dev/sign-in",
					Some(body),
				)
				.await;

				if signed_in.is_ok() {
					// The route set a new session cookie: the live connection
					// reconnects with it, and the session query reads it.
					leptoskit_rpc::client::reauthenticate();
					client
						.invalidate_scope(&leptoskit::auth::client::session())
						.await;
				}
			});
		}
	};

	Some(
		View()
			.class("items-center gap-3 pt-4 border-t border-slate-700 w-full max-w-[420px]")
			.child(Text("Development").class("text-sm font-semibold"))
			.child(
				Text(
					"Sign in as a teammate without a code. Open a second window to be two people.",
				)
				.class("text-sm leading-normal text-slate-300 text-center"),
			)
			.child(
				View()
					.class("flex-row flex-wrap gap-2 justify-center")
					.child(
						Button("Ada")
							.class(shortcut)
							.test_id("dev-ada")
							.on_press(as_teammate("ada@huddle.dev")),
					)
					.child(
						Button("Grace")
							.class(shortcut)
							.test_id("dev-grace")
							.on_press(as_teammate("grace.hopper@huddle.dev")),
					)
					.child(
						Button("Lin")
							.class(shortcut)
							.test_id("dev-lin")
							.on_press(as_teammate("lin@huddle.dev")),
					),
			),
	)
}

/// Native apps sign in with the emailed code: dev sign-in sets a browser
/// cookie, which a native app doesn't keep.
#[cfg(not(all(feature = "web", debug_assertions)))]
const fn dev_sign_in() -> Option<Element> {
	None
}
