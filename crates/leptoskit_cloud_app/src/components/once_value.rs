//! `OnceValue`: a secret the cloud shows once, such as a new invite code,
//! on a card's ink underside so it reads as machinery (§14.3).

use leptoskit::native::Live;
use leptoskit::native::Role;
use leptoskit::prelude::*;

use super::command_block::copy;
use super::focus_ring;
use crate::style;

/// A value shown this once: what it is, the value in the mono face, a copy
/// button, the warning that it won't be shown again, and a way to put it
/// away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnceValue {
	/// What it is, such as "Invite code for the beta group".
	pub what: String,
	/// The value.
	pub value: String,
	/// Why it won't be shown again, such as "The cloud keeps only a hash."
	pub why: String,
}

impl OnceValue {
	/// The card. `copied` holds what a copy button copied last, while that's
	/// recent; `done` puts the value away for good. `focus` moves keyboard
	/// focus to the copy button once when given, as the card appears.
	pub fn build(
		&self,
		focus_signal: RwSignal<Option<String>>,
		copied: RwSignal<Option<String>>,
		focus: Option<FocusRequest>,
		done: impl Fn() + Send + Sync + 'static,
	) -> Element {
		let state = super::command_block::Copied::of(copied, &self.value);
		// Its name stays put: the status under it says "Copied" once.
		let mut copy_button = Pressable(format!("Copy the {}", self.what.to_lowercase()))
			.role(Role::Button)
			.class(style::UNDERSIDE_BUTTON)
			.test_id("once-value-copy")
			.on_press({
				let value = self.value.clone();
				move || copy(&value, copied)
			})
			.child(Text(state.label()));

		if let Some(request) = focus {
			copy_button = copy_button.focus_on(request);
		}

		let put_away = Pressable("I've saved it")
			.role(Role::Button)
			.class(style::UNDERSIDE_BUTTON)
			.on_press(done)
			.child(Text("I've saved it"));

		View()
			.class(style::UNDERSIDE)
			.class("w-full")
			.role(Role::Region)
			.accessibility_label(self.what.clone())
			.test_id("once-value")
			.child(Text(self.what.clone()).class(style::UNDERSIDE_LABEL))
			// Nothing breaks a long word yet (§19 gap 5), so the value wraps
			// after its underscores, and its parts sit together when there's
			// room.
			.child(
				View()
					.class("flex-row flex-wrap")
					.test_id("code-pieces")
					.children(
						self.value
							.split_inclusive('_')
							.map(|part| Text(part).class(style::UNDERSIDE_CODE)),
					),
			)
			.child(
				Text(format!(
					"Copy it now. It won't be shown again; {}",
					self.why
				))
				.class(style::UNDERSIDE_LABEL),
			)
			.child(
				View()
					.class("flex-row flex-wrap items-center gap-3")
					.child(focus_ring(focus_signal, "once-value-copy", copy_button))
					.child(focus_ring(focus_signal, "once-value-done", put_away)),
			)
			// There before it speaks, so "Copied" is announced.
			.child(
				Status(match state {
					super::command_block::Copied::Not => "",
					super::command_block::Copied::Done => "Copied to the clipboard.",
					super::command_block::Copied::Refused => {
						"Couldn't copy: the browser said no. Select the value to copy it by hand."
					}
				})
				.aria_live(Live::Polite)
				.class(style::UNDERSIDE_LABEL),
			)
	}
}
