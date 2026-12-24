//! "Delete account": deleting the account for good, once the person types
//! a phrase that says they mean it.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::client::delete_account;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Button;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::use_mutation;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::With;
use leptoskit_reactive::WithUntracked;

use super::Then;
use crate::Element as Part;
use crate::Messages;
use crate::parts::field;
use crate::parts::on_enter;
use crate::parts::problem;
use crate::parts::section;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// The delete account section's state.
#[derive(Clone, Copy)]
pub(crate) struct DeleteState {
	proof: Proof,
	delete: MutationHandle<(), (), ErrorResponse>,
	open: RwSignal<bool>,
	typed: RwSignal<String>,
	problem: RwSignal<Option<ErrorResponse>>,
	/// Focus for the phrase as the form opens, and for Delete account as
	/// it closes.
	field_focus: FocusRequest,
	opener_focus: FocusRequest,
}

impl DeleteState {
	pub(crate) fn new(proof: Proof) -> Self {
		Self {
			proof,
			delete: use_mutation(delete_account()),
			open: RwSignal::new(false),
			typed: RwSignal::new(String::new()),
			problem: RwSignal::new(None),
			field_focus: FocusRequest::new(),
			opener_focus: FocusRequest::new(),
		}
	}

	/// The section; `then` runs once the account is gone.
	pub(crate) fn view(&self, then: Option<Then>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;

		let body = if self.open.get() {
			let typed = self.typed;
			let phrase = messages.delete_account_phrase();
			let deleting = self.delete.is_pending();
			let prompt = messages.delete_account_prompt(&phrase);
			let matches = typed.with(|typed| confirms(messages.as_ref(), typed));

			View()
				.class(appearance.class(Part::Form))
				.child(field(
					prompt.clone(),
					TextInput()
						.aria_label(prompt)
						.aria_required(true)
						.autocomplete("off")
						.placeholder(phrase)
						.value(typed.get_untracked())
						.on_change(move |text| typed.set(text.to_owned()))
						.submit_label(SubmitLabel::Go)
						.on_key(on_enter({
							let messages = messages.clone();
							let then = then.clone();
							move || {
								if typed.with_untracked(|typed| confirms(messages.as_ref(), typed))
								{
									this.delete(then.clone());
								}
							}
						}))
						.focus_on(self.field_focus)
						.class(appearance.class(Part::Input)),
				))
				.child(
					View()
						.class(appearance.class(Part::RowActions))
						.child(
							Button(if deleting {
								messages.working()
							} else {
								messages.delete_account_confirm()
							})
							// Pressable while it runs, so focus stays on it;
							// a second press does nothing.
							.enabled(matches)
							.aria_busy(deleting)
							.on_press(move || this.delete(then.clone()))
							.class(appearance.class(Part::DangerButton)),
						)
						.child(
							Button(messages.cancel())
								.on_press(move || this.close())
								.class(appearance.class(Part::LinkButton)),
						),
				)
				// After the buttons it answers.
				.children(problem(self.problem.get()))
		} else {
			View().class(appearance.class(Part::RowActions)).child(
				Button(messages.delete_account())
					.focus_on(self.opener_focus)
					.on_press(move || this.open())
					.class(appearance.class(Part::DangerButton)),
			)
		};

		section(
			messages.delete_account_title(),
			messages.delete_account_description(),
			[body],
		)
	}

	/// Opens the form, focus going to the phrase.
	fn open(&self) {
		self.typed.set(String::new());
		self.problem.set(None);
		self.open.set(true);
		self.field_focus.request();
	}

	/// Closes the form, focus going back to Delete account.
	fn close(&self) {
		self.typed.set(String::new());
		self.problem.set(None);
		self.open.set(false);
		self.opener_focus.request();
	}

	/// Deletes the account; the button only offers it once the phrase is
	/// typed. On success the session ends, and `then` runs, or the app goes
	/// wherever signed-out people go.
	fn delete(&self, then: Option<Then>) {
		if self.delete.is_pending() {
			return;
		}

		let this = *self;
		let again = then.clone();
		self.problem.set(None);
		self.delete.mutate_with(
			(),
			MutateCallbacks::new()
				.on_success(move |_| {
					this.close();

					if let Some(then) = then {
						then();
					}
				})
				.on_error(move |args| {
					if !this
						.proof
						.refused(&args.error, move || this.delete(again.clone()))
					{
						this.problem.set(Some(args.error));
					}
				}),
		);
	}
}

/// Whether `typed` is the phrase that confirms, without regard to case or
/// the spaces around it.
fn confirms(messages: &dyn Messages, typed: &str) -> bool {
	typed
		.trim()
		.eq_ignore_ascii_case(messages.delete_account_phrase().trim())
}
