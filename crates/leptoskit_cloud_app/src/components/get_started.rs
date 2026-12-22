//! `GetStarted`: the two steps from no app to a launched one, as commands
//! to copy. Welcome, New project and an organisation with no projects all
//! show it, so the steps read the same wherever someone starts, and each
//! command is written once.

use leptoskit::native::Role;
use leptoskit::prelude::*;

use super::CommandBlock;
use super::link;
use crate::style;

/// The steps, for an organisation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GetStarted {
	/// Where the console is, for the commands' `--url`.
	pub host: String,
	/// The organisation launch makes the project in, when it isn't the
	/// person's own: `--org` says it.
	pub organization: Option<String>,
	/// The steps' heading level: 2 on a sheet, 3 inside a card.
	pub level: u8,
	/// Whether to say what launch does once it runs.
	pub explain_launch: bool,
}

impl GetStarted {
	/// The steps under one line naming the command line, with the way to
	/// install it.
	pub fn build(&self, copied: RwSignal<Option<String>>) -> Element {
		// One size of step title wherever the steps are, so Welcome, New
		// project and an empty organisation rank them alike.
		let title = style::STEP_TITLE;
		// `lk` is code, so it's in the mono face rather than the hand, where
		// it would read "Ik". The way to install it is its own line, so it
		// never hangs off the sentence's end.
		let tool = View()
			.class("flex-col gap-1 items-start")
			.child(super::prose(
				"Both steps use `lk`, short for the `leptoskit` command line.",
				style::SECONDARY,
			))
			.child(link("Installation ↗", crate::INSTALL_URL).class("-mb-2.5"));
		let make = View()
			.class("flex-col gap-2 w-full")
			.role(Role::ListItem)
			.test_id("get-started-make")
			// The step's title leads; what to know before running it is its
			// caption, set as a terminal row's label is.
			.child(
				View()
					.class("flex-col gap-1")
					.child(step_title(self.level, 1, "Make an app", title))
					.child(caption("Skip this if you have one.")),
			)
			.child(
				CommandBlock {
					commands: vec!["lk new my-app --cloud".to_owned(), "cd my-app".to_owned()],
				}
				.build(copied),
			);
		let launch = View()
			.class("flex-col gap-2 w-full")
			.role(Role::ListItem)
			.test_id("get-started-launch")
			.child(
				View()
					.class("flex-col gap-1")
					.child(step_title(self.level, 2, "Launch it", title))
					.child(caption("In the app's folder, sign in once, then launch:")),
			)
			.child(
				CommandBlock {
					commands: vec![
						crate::commands::login(&self.host),
						crate::commands::launch(&self.host, self.organization.as_deref()),
					],
				}
				.build(copied),
			)
			.children(self.explain_launch.then(|| {
				Text(
					"Launch makes the project, shows what it will cost each month, and ships the \
					 first deployment when you say yes.",
				)
				.class(style::MUTED)
			}));

		// More room between the steps than inside one, so each reads as
		// its own.
		View()
			.class("flex-col gap-6 w-full")
			.test_id("get-started")
			.child(tool)
			// A list, so the steps' order is heard as their numbers show it.
			.child(
				View()
					.class("flex-col gap-6 w-full")
					.role(Role::List)
					.accessibility_label("Steps")
					.child(make)
					.child(launch),
			)
	}
}

/// A step's caption, under its title's words rather than its number, so it
/// reads as the step's and not as the well's label: the ring's 24px and the
/// row's 10px gap.
fn caption(words: &str) -> Element {
	Text(words.to_owned())
		.class(style::LABEL)
		.class("pl-[34px]")
}

/// A step's number in its ring and its title, as one heading row: the
/// number is seen, and the heading heard.
fn step_title(level: u8, number: u8, title: &str, class: &'static str) -> Element {
	View()
		.class("flex-row items-center gap-2.5")
		.child(
			View()
				.class(style::STEP_NUMBER)
				.aria_hidden(true)
				.child(Text(number.to_string()).class(style::STEP_FIGURE)),
		)
		.child(Heading(level, title).class(class))
}
