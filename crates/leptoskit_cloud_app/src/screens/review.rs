//! `/review`: get in at a review someone shared with `lk review --share`.
//!
//! The review's address is on a pull request that anyone may read, and lets
//! nobody in by itself. It sends them here, where they are signed in, and
//! this page sends them back with an entry for that one review. It asks
//! first, since the review runs on someone's computer and learns who came.

use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit::rpc::FnError;
use leptoskit_cloud::release::is_dns_label;
use leptoskit_cloud::reviews::OpenReview;
use leptoskit_cloud::reviews::ReviewEntry;
use leptoskit_cloud::reviews::is_review_label;
use leptoskit_router::Routable as _;

use super::account::leave;
use super::masthead;
use super::redirect;
use crate::components::Kind;
use crate::components::block_button;
use crate::components::focus_ring;
use crate::components::plain_button;
use crate::components::problem;
use crate::components::prose;
use crate::components::sheet;
use crate::components::sheet_rule;
use crate::console::Console;
use crate::console::Load;
use crate::console::Who;
use crate::console::rpc_message;
use crate::routes::Navigation;
use crate::routes::Review;
use crate::routes::Route;
use crate::style;

/// Everything the review sheet shows.
#[derive(Clone)]
pub struct ReviewSheet {
	/// What to ask for.
	pub open: OpenReview,
	/// Who they are signed in as, when known.
	pub email: Option<String>,
	/// The entry is on its way, or the browser is.
	pub opening: bool,
	/// Why there is no entry.
	pub problem: Option<String>,
}

/// What to say when there is no entry.
#[must_use]
pub fn review_problem(error: &FnError) -> String {
	match error {
		FnError::Network(_) => crate::console::UNREACHABLE.to_owned(),
		other => {
			let message = rpc_message(other);

			if message.starts_with("reviews_unavailable:") {
				"This cloud doesn't share reviews.".to_owned()
			} else {
				let sentence = message
					.split_once(": ")
					.map_or(message.as_str(), |(_, sentence)| sentence);
				super::sign_in::sentence(sentence)
			}
		}
	}
}

impl ReviewSheet {
	/// The sheet for `route`, or `None` when it names no review.
	#[must_use]
	pub fn read(console: &Console, route: &Review) -> Option<Self> {
		let review = route.at.clone().filter(|review| is_review_label(review))?;
		let flow = console.review;
		// The address can say anything, and the page repeats these.
		let slug = |slug: &Option<String>| slug.clone().filter(|slug| is_dns_label(slug));
		Some(Self {
			open: OpenReview {
				review,
				organization: slug(&route.organization),
				project: slug(&route.project),
				version: route.version.clone(),
			},
			email: match console.me() {
				Load::Ready(me) => me.email,
				Load::Loading | Load::Failed(_) => None,
			},
			opening: flow.is_pending() || flow.is_success(),
			problem: flow.error().map(|error| review_problem(&error)),
		})
	}
}

/// `/review`.
pub fn page(route: &Review, navigation: &Navigation) -> Element {
	let console = Console::get();
	let here = Route::Review(route.clone()).href().to_string();

	match console.who() {
		Who::SignedOut => {
			redirect(navigation, &super::sign_in_href(&here));
			return super::signed_out(&here);
		}
		Who::Checking => return super::loading("Loading your session", &["h-80 w-full max-w-md"]),
		Who::Unknown(error) => return super::session_failed(console, &error),
		Who::SignedIn(_) => {}
	}

	match ReviewSheet::read(&console, route) {
		Some(state) => view(&console, navigation, &state),
		None => super::desk_message(
			"There's no review here.",
			"Open the link on the pull request again, or scan its code.",
			None,
		),
	}
}

/// The review sheet in `state`.
pub fn view(console: &Console, navigation: &Navigation, state: &ReviewSheet) -> Element {
	let flow = console.review;
	let open = {
		let input = state.open.clone();
		move || {
			if flow.is_pending() {
				return;
			}

			flow.mutate_with(
				input.clone(),
				MutateCallbacks::new().on_success(
					|args: leptoskit::query::SuccessArgs<ReviewEntry, OpenReview, ()>| {
						go(&args.data.url);
					},
				),
			);
		}
	};
	let sign_out = {
		let sign_out = console.account.sign_out;
		let navigation = navigation.clone();
		move || {
			let navigation = navigation.clone();
			sign_out.mutate_with(
				(),
				MutateCallbacks::new().on_success(move |_| leave(&navigation)),
			);
		}
	};
	let about = state
		.open
		.organization
		.as_ref()
		.zip(state.open.project.as_ref())
		.map_or_else(
			|| "It opens for the person who shares it.".to_owned(),
			|(organization, project)| {
				format!(
					"It opens for the person who shares it, and for everyone who may deploy \
					 `{project}` in `{organization}`."
				)
			},
		);
	let who = state.email.as_ref().map_or_else(
		|| "You're signed in.".to_owned(),
		|email| format!("You're signed in as {email}."),
	);

	sheet(
		[
			masthead(),
			View()
				.class("flex-col gap-2")
				.child(Heading(1, "Open this review?").class(style::DISPLAY))
				.child(
					Text(
						"Someone is showing a change to an app, before and after, from their own \
						 computer. You can use both versions and say what should be different.",
					)
					.class(style::SECONDARY),
				)
				.child(prose(&about, style::SECONDARY)),
			sheet_rule(),
			Text(format!("{who} The review learns that it's you."))
				.class(style::BODY)
				.id("review-who"),
		]
		.into_iter()
		.chain(state.problem.clone().map(problem))
		.chain([
			focus_ring(
				console.focus,
				"review-open",
				block_button("Open the review", state.opening.then_some("Opening…"), open),
			)
			.class("w-full"),
			focus_ring(
				console.focus,
				"review-sign-out",
				plain_button(
					Kind::Quiet,
					"Sign out",
					console
						.account
						.sign_out
						.is_pending()
						.then_some("Signing out…"),
					sign_out,
				),
			),
		]),
	)
	.test_id("review")
}

/// Leaves the console for the review.
fn go(url: &str) {
	#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
	if let Some(window) = web_sys::window() {
		let _ = window.location().assign(url);
	}

	#[cfg(not(all(target_arch = "wasm32", feature = "hydrate")))]
	let _ = url;
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn refusals_become_plain_sentences() {
		let said = |message: &str| review_problem(&FnError::Server(message.to_owned()));
		assert_eq!(
			said("reviews_unavailable: this cloud has no relay to share reviews with"),
			"This cloud doesn't share reviews."
		);
		assert_eq!(
			said("organization_policy: sign in with single sign-on"),
			"Sign in with single sign-on."
		);
	}
}
