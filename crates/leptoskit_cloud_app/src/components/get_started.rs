//! `GetStarted`: the two steps from no app to a launched one, as commands
//! to copy. Welcome, New project and an organisation with no projects all
//! show it, so the steps read the same wherever someone starts, and each
//! command is written once.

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
		let title = if self.level <= 2 {
			style::CARD_TITLE
		} else {
			style::STEP_TITLE
		};
		// `lk` is code, so it ends the sentence in the mono face rather
		// than sitting in the hand, where it would read "Ik".
		let tool = View()
			.class("flex-row flex-wrap items-center gap-x-1.5")
			.child(
				Text("Both steps use leptoskit's command line,")
					.class(style::SECONDARY)
					.class("min-w-0 shrink"),
			)
			.child(Text("lk").class(style::CODE))
			.child(View().class("w-1.5").aria_hidden(true))
			.child(link("Install it ↗", crate::INSTALL_URL).class("-my-2.5"));
		let make = View()
			.class("flex-col gap-2 w-full")
			.test_id("get-started-make")
			.child(Heading(self.level, "Make an app").class(title))
			.child(Text("Skip this if you have one.").class(style::SECONDARY))
			.child(
				CommandBlock {
					commands: vec!["lk new my-app --cloud".to_owned(), "cd my-app".to_owned()],
				}
				.build(copied),
			);
		let launch = View()
			.class("flex-col gap-2 w-full")
			.test_id("get-started-launch")
			.child(Heading(self.level, "Launch it").class(title))
			.child(
				Text("In the app's folder, connect your terminal (once), then launch:")
					.class(style::SECONDARY),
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
			.child(make)
			.child(launch)
	}
}
