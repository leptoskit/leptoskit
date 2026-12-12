//! `/`: the logo above a centered prompt, with the version in the corner.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::Action;
use crate::Store;
use crate::VERSION;
use crate::routes::Navigation;
use crate::routes::Session;
use crate::ui::Hints;
use crate::ui::Prompt;

/// Names the route `Home` instead of `Index`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Home;

/// The placeholder suggestion in the empty prompt.
const SUGGESTION: &str = "Ask anything… \"Fix a TODO in the codebase\"";

/// The prompt's width: 75 cells.
const PROMPT_WIDTH: &str = "w-[600px] max-w-full";

/// Submitting a prompt starts the scripted session and opens it.
#[component]
pub fn Page(navigation: &Navigation) -> Element {
	let store = Store::current();
	let directory = store.directory().get();
	let submit = {
		let store = store.clone();
		let navigation = navigation.clone();
		move || {
			store.apply(Action::StartSession);
			navigation.navigate(Session);
		}
	};

	View()
		.id("home")
		.class("flex-1 items-center justify-center")
		.child(crate::logo::Logo())
		.child(
			View().class(format!("mt-8 {PROMPT_WIDTH}")).child(
				Prompt::builder()
					.store(&store)
					.placeholder(SUGGESTION)
					.submit(submit)
					.build(),
			),
		)
		.child(
			View()
				.id("home-hints")
				.class(format!("mt-2 {PROMPT_WIDTH} flex-row justify-between"))
				.child(Text(directory).class("text-[#808080]"))
				.child(
					Hints::builder()
						.pairs(&[("shift+tab", "agents"), ("ctrl+p", "commands")])
						.build(),
				),
		)
		.child(
			Text(VERSION)
				.id("home-version")
				.class("absolute bottom-4 right-4 text-[#808080]"),
		)
}
