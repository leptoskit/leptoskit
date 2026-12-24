//! "Password": setting one, changing it, or removing it, when the server
//! takes passwords.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::MfaStatus;
use leptoskit_auth::PasswordSettings;
use leptoskit_auth::client::password_settings;
use leptoskit_auth::client::remove_password;
use leptoskit_auth::client::set_password;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Button;
use leptoskit_native::components::PasswordInput;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;

use crate::Element as Part;
use crate::Messages;
use crate::parts::FieldRefusal;
use crate::parts::PASSWORD_REFUSALS;
use crate::parts::field;
use crate::parts::form_problem;
use crate::parts::notice;
use crate::parts::on_enter;
use crate::parts::pressed;
use crate::parts::problem;
use crate::parts::refuses;
use crate::parts::row;
use crate::parts::section;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// What went wrong with a new password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Problem {
	/// The field is empty.
	Missing,
	/// Shorter than the server takes.
	TooShort(u32),
	/// Longer than the server takes.
	TooLong(u32),
	/// The server refused it.
	Refused(ErrorResponse),
}

/// What the last change did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Done {
	/// Set a first password, or changed it.
	Saved { changed: bool },
	/// Removed it.
	Removed,
}

/// The id of what went wrong with the password typed, under its field.
const PROBLEM_ID: &str = "lk-password-problem";
/// The id of the rules a password follows, under its field.
const RULES_ID: &str = "lk-password-rules";

/// The password section's state.
#[derive(Clone, Copy)]
pub(crate) struct PasswordState {
	proof: Proof,
	mfa: QueryHandle<MfaStatus, ErrorResponse>,
	settings: QueryHandle<PasswordSettings, ErrorResponse>,
	set: MutationHandle<String, (), ErrorResponse>,
	remove: MutationHandle<(), (), ErrorResponse>,
	editing: RwSignal<bool>,
	typed: RwSignal<String>,
	done: RwSignal<Option<Done>>,
	problem: RwSignal<Option<Problem>>,
	/// Moves focus to the password field as it opens and when what was
	/// typed is refused.
	field_focus: FocusRequest,
	/// Moves focus back to the button that opens the form, as it closes.
	opener_focus: FocusRequest,
}

impl PasswordState {
	pub(crate) fn new(
		proof: Proof,
		mfa: QueryHandle<MfaStatus, ErrorResponse>,
		enabled: impl Fn() -> bool + Send + Sync + 'static,
	) -> Self {
		Self {
			proof,
			mfa,
			settings: use_query_with(
				password_settings(),
				|| (),
				QueryObserverOptions::default().with_enabled(enabled),
			),
			set: use_mutation(set_password()),
			remove: use_mutation(remove_password()),
			editing: RwSignal::new(false),
			typed: RwSignal::new(String::new()),
			done: RwSignal::new(None),
			problem: RwSignal::new(None),
			field_focus: FocusRequest::new(),
			opener_focus: FocusRequest::new(),
		}
	}

	/// The section, when the server takes passwords.
	pub(crate) fn view(&self) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let settings = self.settings.data().filter(|settings| settings.enabled)?;
		let has = self.mfa.data()?.password;
		let this = *self;
		let busy = self.set.is_pending() || self.remove.is_pending();
		let mut body = Vec::new();

		if self.editing.get() {
			let typed = self.typed;
			let label = messages.password_label(has);
			let rules = messages.password_rules(settings.min_length);
			let saving = self.set.is_pending();
			let wrong = self.wrong(messages.as_ref());

			body.push(
				View()
					.class(appearance.class(Part::Form))
					.child(
						field(
							label.clone(),
							// The rules are its description, so they're
							// heard with a refusal too.
							wrong.mark(
								PasswordInput()
									.aria_label(label)
									.aria_required(true)
									.autocomplete("new-password")
									.value(typed.get_untracked())
									.on_change(move |text| typed.set(text.to_owned()))
									.submit_label(SubmitLabel::Go)
									.on_key(on_enter(move || this.save(settings)))
									.focus_on(self.field_focus)
									.class(appearance.class(Part::Input)),
								&[RULES_ID],
							),
						)
						// What went wrong right under the field, above the
						// rules: read in the order the description gives.
						.children(wrong.said())
						.child(Text(rules).id(RULES_ID).class(appearance.class(Part::Hint))),
					)
					.child(
						View()
							.class(appearance.class(Part::RowActions))
							.child(
								Button(if saving {
									messages.working()
								} else {
									messages.save()
								})
								// Pressable while it saves: `save` ignores a
								// second press, and focus stays on it.
								.enabled(!self.remove.is_pending())
								.aria_busy(saving)
								.on_press(pressed(move || this.save(settings)))
								.class(appearance.class(Part::PrimaryButton)),
							)
							.child(
								Button(messages.cancel())
									.on_press(move || this.close())
									.class(appearance.class(Part::LinkButton)),
							),
					)
					.children(match self.problem.get() {
						Some(Problem::Refused(error)) => {
							form_problem(Some(error), &[PASSWORD_REFUSALS])
						}
						_ => None,
					}),
			);
		} else if has {
			body.push(row(
				messages.password_on(),
				[],
				[],
				[
					Button(messages.change_password())
						.enabled(!busy)
						.focus_on(self.opener_focus)
						.on_press(move || this.open())
						.class(appearance.class(Part::LinkButton)),
					Button(messages.remove_password())
						.enabled(!busy)
						.aria_busy(self.remove.is_pending())
						.on_press(move || this.unset())
						.class(appearance.class(Part::LinkButton)),
				],
			));
			body.extend(self.problem(messages.as_ref()));
		} else {
			body.push(
				Button(messages.set_password())
					.enabled(!busy)
					.focus_on(self.opener_focus)
					.on_press(move || this.open())
					.class(appearance.class(Part::SecondaryButton)),
			);
			body.extend(self.problem(messages.as_ref()));
		}

		// Always there, so what was done is announced as it's said.
		body.insert(
			0,
			notice(self.done.get().map(|done| match done {
				Done::Saved { changed } => messages.password_saved(changed),
				Done::Removed => messages.password_removed(),
			})),
		);

		Some(section(
			messages.password_title(),
			messages.password_description(),
			body,
		))
	}

	/// What went wrong outside the form: removing the password.
	fn problem(&self, messages: &dyn Messages) -> Option<Element> {
		match self.problem.get()? {
			Problem::Refused(error) => problem(Some(error)),
			_ => self.wrong(messages).said(),
		}
	}

	/// What went wrong with the password typed, for under its field: what
	/// the rules here refuse before sending it, or what the server refused.
	fn wrong(&self, messages: &dyn Messages) -> FieldRefusal {
		let words = match self.problem.get() {
			Some(Problem::Refused(error)) => {
				return FieldRefusal::of(Some(&error), PASSWORD_REFUSALS, PROBLEM_ID);
			}
			Some(Problem::Missing) => Some(messages.password_missing()),
			Some(Problem::TooShort(min)) => Some(messages.password_too_short(min)),
			Some(Problem::TooLong(max)) => Some(messages.password_too_long(max)),
			None => None,
		};

		FieldRefusal::saying(words, PROBLEM_ID)
	}

	fn open(&self) {
		self.typed.set(String::new());
		self.done.set(None);
		self.problem.set(None);
		self.editing.set(true);
		self.field_focus.request();
	}

	fn close(&self) {
		self.typed.set(String::new());
		self.problem.set(None);
		self.editing.set(false);
		self.opener_focus.request();
	}

	/// Sets the password typed, or changes to it, which signs out every
	/// other device.
	fn save(&self, settings: PasswordSettings) {
		if self.set.is_pending() {
			return;
		}

		let password = self.typed.get_untracked();

		if let Some(problem) = check(&password, settings) {
			self.problem.set(Some(problem));
			self.field_focus.request();

			return;
		}

		let this = *self;

		let changed = self.mfa.data().is_some_and(|status| status.password);
		self.problem.set(None);
		self.set.mutate_with(
			password,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.close();
					this.done.set(Some(Done::Saved { changed }));
				})
				.on_error(move |args| this.failed(args.error, move || this.save(settings))),
		);
	}

	fn unset(&self) {
		let this = *self;
		self.done.set(None);
		self.problem.set(None);
		self.remove.mutate_with(
			(),
			MutateCallbacks::new()
				.on_success(move |_| {
					this.done.set(Some(Done::Removed));
					this.opener_focus.request();
				})
				.on_error(move |args| this.failed(args.error, move || this.unset())),
		);
	}

	fn failed(&self, error: ErrorResponse, retry: impl Fn() + Send + Sync + 'static) {
		if !self.proof.refused(&error, retry) {
			let typed = self.editing.get_untracked() && refuses(Some(&error), PASSWORD_REFUSALS);
			self.problem.set(Some(Problem::Refused(error)));

			if typed {
				self.field_focus.request();
			}
		}
	}
}

/// What's wrong with a new password, found before it's sent. The server
/// checks the rest, such as whether it's common or breached.
pub(crate) fn check(password: &str, settings: PasswordSettings) -> Option<Problem> {
	let length = u32::try_from(password.chars().count()).unwrap_or(u32::MAX);

	if length == 0 {
		Some(Problem::Missing)
	} else if length < settings.min_length {
		Some(Problem::TooShort(settings.min_length))
	} else if length > settings.max_length {
		Some(Problem::TooLong(settings.max_length))
	} else {
		None
	}
}
