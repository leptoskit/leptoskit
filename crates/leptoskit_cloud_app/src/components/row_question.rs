//! The question a row asks before doing something that can't be undone,
//! such as removing a passkey or revoking an invite.

use leptoskit::prelude::*;

use super::Kind;
use super::field_with_buttons;
use super::focus_ring;
use super::plain_button;
use crate::style;

/// The question a bin asks in its row before doing anything: what's asked
/// and what will happen across the row's full width, then the button that
/// does it and Cancel together on one line under it, at every width. Cancel
/// takes focus as the question opens, so a stray Enter does nothing.
///
/// Escape is the list's to hear, not the question's: the row is rebuilt in
/// place when the question opens, and on the web a key handler on an element
/// rebuilt that way isn't attached, so the list holding the rows, which
/// stays the same element, carries the handler and closes whichever question
/// is open.
pub struct RowQuestion<'a> {
	/// The start of its buttons' focus ring IDs, such as
	/// `account-passkey-question-<id>`.
	pub id: &'a str,
	/// The question, such as "Remove Work laptop?".
	pub asked: String,
	/// What answering it does, such as "It won't sign you in any more.".
	pub consequence: &'a str,
	/// The confirming button's word, such as "Remove".
	pub answer: &'a str,
	/// What that button says while the answer is carried out, such as
	/// "Removing…".
	pub busy_answer: &'a str,
	/// Whether the answer is being carried out.
	pub busy: bool,
	/// Moves keyboard focus to Cancel as the question opens.
	pub cancel_focus: FocusRequest,
}

impl RowQuestion<'_> {
	/// The question, with `confirm` on its confirming button and `cancel` on
	/// Cancel. `ring` is the screen's focus ring signal.
	pub fn build(
		self,
		ring: RwSignal<Option<String>>,
		confirm: impl Fn() + Send + Sync + 'static,
		cancel: impl Fn() + Send + Sync + 'static,
	) -> Element {
		let asked = View()
			.class("flex-col w-full")
			.child(Text(self.asked).class(style::BODY))
			.child(Text(self.consequence).class(style::MUTED));
		let buttons = [
			focus_ring(
				ring,
				&format!("{}-confirm", self.id),
				plain_button(
					Kind::Danger,
					self.answer,
					self.busy.then_some(self.busy_answer),
					confirm,
				),
			),
			focus_ring(
				ring,
				&format!("{}-cancel", self.id),
				plain_button(Kind::Quiet, "Cancel", None, cancel).focus_on(self.cancel_focus),
			),
		];

		field_with_buttons(asked, buttons)
	}
}
