//! "Email addresses": the account's addresses, which one is primary, and
//! adding another with a code sent to it.

use leptoskit_auth::ConfirmEmail;
use leptoskit_auth::EmailAddress;
use leptoskit_auth::EmailConfirmed;
use leptoskit_auth::EmailInfo;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::client::add_email;
use leptoskit_auth::client::confirm_email;
use leptoskit_auth::client::emails;
use leptoskit_auth::client::make_email_primary;
use leptoskit_auth::client::remove_email;
use leptoskit_db::Id;
use leptoskit_native::Capitalize;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::Keyboard;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Button;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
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
use leptoskit_reactive::Update;
use leptoskit_reactive::With;
use leptoskit_reactive::untrack;

use crate::Element as Part;
use crate::parts::CODE_REFUSALS;
use crate::parts::EMAIL_REFUSALS;
use crate::parts::FieldRefusal;
use crate::parts::ResendWait;
use crate::parts::field;
use crate::parts::form_problem;
use crate::parts::notice;
use crate::parts::on_enter;
use crate::parts::pressed;
use crate::parts::problem;
use crate::parts::refuses;
use crate::parts::row;
use crate::parts::section;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// Where adding an address has got to.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Adding {
	/// Not adding one.
	Closed,
	/// Typing the address.
	Address,
	/// A code went to this address.
	Code(String),
}

/// What adding an address ended with.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Added {
	/// This address is on the account now.
	Address(String),
	/// Another account of the person's has it, and can be merged.
	Merge,
	/// This address is the primary one now.
	Primary(String),
	/// This address is off the account.
	Removed(String),
}

/// The email addresses section's state.
#[derive(Clone, Copy)]
pub(crate) struct EmailsState {
	proof: Proof,
	list: QueryHandle<Vec<EmailInfo>, ErrorResponse>,
	add: MutationHandle<String, (), ErrorResponse>,
	confirm: MutationHandle<ConfirmEmail, EmailConfirmed, ErrorResponse>,
	primary: MutationHandle<Id<EmailAddress>, (), ErrorResponse>,
	remove: MutationHandle<Id<EmailAddress>, (), ErrorResponse>,
	adding: RwSignal<Adding>,
	address: RwSignal<String>,
	code: RwSignal<String>,
	notice: RwSignal<Option<Added>>,
	problem: RwSignal<Option<ErrorResponse>>,
	/// How many codes went to the address being added: past the first,
	/// the notice says a new one went.
	sends: RwSignal<u32>,
	/// The wait before another code may go to the same address.
	wait: ResendWait,
	/// Moves focus to the open form's field: as it opens, as it moves on
	/// to the code, and when what was typed is refused.
	field_focus: FocusRequest,
	/// Moves focus back to "Add an email address" as the form closes, so
	/// it isn't lost with the form.
	opener_focus: FocusRequest,
}

/// The id of the section's notice, which the open form's field names as
/// its description.
const NOTICE_ID: &str = "lk-emails-notice";
/// Where the code went, over the Code field, which it describes.
const SENT_ID: &str = "lk-emails-code-sent";
/// The id of what went wrong with the open form, under its field.
const PROBLEM_ID: &str = "lk-emails-problem";

impl EmailsState {
	pub(crate) fn new(proof: Proof, enabled: impl Fn() -> bool + Send + Sync + 'static) -> Self {
		Self {
			proof,
			list: use_query_with(
				emails(),
				|| (),
				QueryObserverOptions::default().with_enabled(enabled),
			),
			add: use_mutation(add_email()),
			confirm: use_mutation(confirm_email()),
			primary: use_mutation(make_email_primary()),
			remove: use_mutation(remove_email()),
			adding: RwSignal::new(Adding::Closed),
			address: RwSignal::new(String::new()),
			code: RwSignal::new(String::new()),
			notice: RwSignal::new(None),
			problem: RwSignal::new(None),
			sends: RwSignal::new(0),
			wait: ResendWait::new(),
			field_focus: FocusRequest::new(),
			opener_focus: FocusRequest::new(),
		}
	}

	pub(crate) fn view(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let mut body = Vec::new();

		// The addresses together, so the notice after them keeps its place
		// however many there are, and its words are announced when they
		// come.
		if let Some(addresses) = self.list.data() {
			let busy = self.is_busy();
			body.push(
				// Laid out as a section is, so its body takes the width beside
				// a title, as `SectionBody` does, and never the height left
				// on the page.
				View().class("flex-col md:flex-row").child(
					View()
						.class(appearance.class(Part::SectionBody))
						.children(addresses.iter().map(|address| self.row(address, busy))),
				),
			);
		} else {
			let list = self.list;
			body.push(unloaded(self.list.error(), move || drop(list.refetch())));
		}

		// One slot says what happened to the addresses. Where a code went
		// is the code form's own words, which its field names as its
		// description: focus moves there as a code is sent, so they're
		// read once, not announced here as well.
		let said = match self.notice.get() {
			Some(Added::Address(email)) => Some(messages.email_added(&email)),
			Some(Added::Merge) => Some(messages.email_on_another_account()),
			Some(Added::Primary(email)) => Some(messages.email_made_primary(&email)),
			Some(Added::Removed(email)) => Some(messages.email_removed(&email)),
			None => None,
		};

		body.push(notice(said).id(NOTICE_ID));
		// With a form open, what went wrong is said in it (`adding`);
		// otherwise here.
		if matches!(self.adding.get(), Adding::Closed) {
			body.extend(problem(self.problem.get()));
		}

		body.push(self.adding());

		section(messages.emails_title(), messages.emails_description(), body)
	}

	fn is_busy(&self) -> bool {
		self.add.is_pending()
			|| self.confirm.is_pending()
			|| self.primary.is_pending()
			|| self.remove.is_pending()
	}

	/// One address: its badges, and making it primary or removing it.
	fn row(&self, address: &EmailInfo, busy: bool) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let mut badges = Vec::new();
		let mut actions = Vec::new();

		if address.primary {
			badges.push(messages.primary_badge());
		}

		if address.verified_at.is_none() {
			badges.push(messages.unconfirmed_badge());
		}

		if !address.primary && address.verified_at.is_some() {
			let this = *self;
			let id = address.id;
			let email = address.email.clone();
			actions.push(
				Button(messages.make_primary())
					.aria_label(messages.make_primary_label(&address.email))
					// Pressable while busy, so focus stays on it; the press
					// is ignored then.
					.aria_busy(busy)
					.on_press(move || this.make_primary(id, email.clone()))
					.class(appearance.class(Part::LinkButton)),
			);
		}

		if !address.primary {
			let this = *self;
			let id = address.id;
			let email = address.email.clone();
			actions.push(
				Button(messages.remove())
					.aria_label(messages.remove_email_label(&address.email))
					.aria_busy(busy)
					.on_press(move || this.remove(id, email.clone()))
					.class(appearance.class(Part::LinkButton)),
			);
		}

		row(address.email.clone(), badges, [], actions)
	}

	/// The button that starts adding an address, or the form that adds it.
	fn adding(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.is_busy();
		// What went wrong with the open form: a refusal of what was typed
		// is said under the field, which is marked invalid and described by
		// it; any other, such as a rate limit, after the form's buttons.
		let refused = self.problem.get();
		let form_problem = |field: &[&str]| form_problem(refused.clone(), &[field]);

		match self.adding.get() {
			Adding::Closed => Button(messages.add_email())
				.aria_busy(busy)
				.focus_on(self.opener_focus)
				.on_press(move || this.open())
				.class(appearance.class(Part::SecondaryButton)),
			Adding::Address => {
				let address = self.address;
				let label = messages.email_label();
				let sending = self.add.is_pending();
				let wrong = FieldRefusal::of(refused.as_ref(), EMAIL_REFUSALS, PROBLEM_ID);

				View()
					.class(appearance.class(Part::Form))
					.child(
						field(
							label.clone(),
							wrong.mark(
								TextInput()
									.aria_label(label)
									.aria_required(true)
									.keyboard(Keyboard::Email)
									.autocomplete("email")
									.placeholder("ada@example.com")
									.value(address.get_untracked())
									.on_change(move |text| address.set(text.to_owned()))
									.submit_label(SubmitLabel::Go)
									.on_key(on_enter(move || this.send()))
									.focus_on(self.field_focus)
									.class(appearance.class(Part::Input)),
								&[],
							),
						)
						.children(wrong.said()),
					)
					.child(self.buttons(
						if sending {
							messages.working()
						} else {
							messages.send_code()
						},
						address.with(|address| !address.trim().is_empty()),
						sending,
						move || this.send(),
					))
					.children(form_problem(EMAIL_REFUSALS))
			}
			Adding::Code(email) => {
				let code = self.code;
				let label = messages.code_label();
				let confirming = self.confirm.is_pending();
				let wrong = FieldRefusal::of(refused.as_ref(), CODE_REFUSALS, PROBLEM_ID);
				let sent = if self.sends.get() > 1 {
					messages.new_code_sent(&email)
				} else {
					messages.code_sent(&email)
				};

				View()
					.class(appearance.class(Part::Form))
					.child(Text(sent).id(SENT_ID).class(appearance.class(Part::Hint)))
					.child(
						field(
							label.clone(),
							wrong.mark(
								TextInput()
									.aria_label(label)
									.aria_required(true)
									// Emailed codes have letters: the full keyboard,
									// in capitals.
									.capitalize(Capitalize::Characters)
									.autocorrect(false)
									.autocomplete("one-time-code")
									.value(code.get_untracked())
									.on_change(move |text| code.set(text.to_owned()))
									.submit_label(SubmitLabel::Go)
									.on_key(on_enter(move || this.confirm()))
									.focus_on(self.field_focus)
									.class(appearance.class(Part::CodeInput)),
								&[SENT_ID],
							),
						)
						.children(wrong.said()),
					)
					// Another code to the same address, beside Cancel, as
					// the sign-in page offers it beside its other way.
					.child(
						self.buttons(
							if confirming {
								messages.working()
							} else {
								messages.confirm()
							},
							code.with(|code| !code.trim().is_empty()),
							confirming,
							move || this.confirm(),
						)
						.child(
							Button(messages.send_new_code())
								.aria_busy(self.add.is_pending())
								.on_press(self.wait.press(move || this.send()))
								.class(appearance.class(Part::LinkButton)),
						),
					)
					.child(self.wait.status())
					.children(form_problem(CODE_REFUSALS))
			}
		}
	}

	/// A form's main button, and Cancel. The main button stays pressable
	/// while its request runs (`busy` says so, and a second press does
	/// nothing), so a keyboard press never leaves focus on a control that
	/// went away.
	fn buttons(
		&self,
		label: String,
		enabled: bool,
		busy: bool,
		send: impl Fn() + Send + Sync + 'static,
	) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;

		View()
			.class(appearance.class(Part::RowActions))
			.child(
				Button(label)
					.enabled(enabled)
					.aria_busy(busy)
					.on_press(pressed(send))
					.class(appearance.class(Part::PrimaryButton)),
			)
			.child(
				Button(messages.cancel())
					.on_press(move || this.close())
					.class(appearance.class(Part::LinkButton)),
			)
	}

	fn open(&self) {
		if untrack(|| self.is_busy()) {
			return;
		}

		self.address.set(String::new());
		self.code.set(String::new());
		self.notice.set(None);
		self.problem.set(None);
		self.sends.set(0);
		self.adding.set(Adding::Address);

		self.field_focus.request();
	}

	fn close(&self) {
		self.address.set(String::new());
		self.code.set(String::new());
		self.problem.set(None);
		self.adding.set(Adding::Closed);
		self.opener_focus.request();
	}

	/// Starts adding `email`, such as one a connected account gave: sends
	/// it a code, and asks for it.
	pub(crate) fn add_address(&self, email: &str) {
		self.open();
		self.address.set(email.to_owned());
		self.send();
	}

	/// Sends a code to the address typed.
	fn send(&self) {
		let email = self.address.get_untracked().trim().to_owned();

		if email.is_empty() || untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.notice.set(None);
		self.add.mutate_with(
			email.clone(),
			MutateCallbacks::new()
				.on_success(move |_| {
					this.code.set(String::new());
					this.sends.update(|sends| *sends += 1);
					this.wait.sent();
					this.adding.set(Adding::Code(email.clone()));
					this.field_focus.request();
				})
				.on_error(move |args| this.failed(args.error, move || this.send())),
		);
	}

	/// Adds the address with the code it was sent.
	fn confirm(&self) {
		let Adding::Code(email) = self.adding.get_untracked() else {
			return;
		};
		let code = self.code.get_untracked().trim().to_owned();

		if code.is_empty() || self.confirm.is_pending() {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.confirm.mutate_with(
			ConfirmEmail { email, code },
			MutateCallbacks::new()
				.on_success(move |args| {
					this.notice.set(Some(match &args.data {
						EmailConfirmed::Added(added) => Added::Address(added.email.clone()),
						EmailConfirmed::Merge => Added::Merge,
					}));

					this.close();
				})
				.on_error(move |args| this.refused(args.error)),
		);
	}

	/// Makes `email` the primary address. Its button goes away, so focus
	/// moves to the section's own button, and the notice says it's done.
	fn make_primary(&self, id: Id<EmailAddress>, email: String) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.notice.set(None);
		self.problem.set(None);
		let again = email.clone();
		self.primary.mutate_with(
			id,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.notice.set(Some(Added::Primary(email.clone())));
					this.settle_focus();
				})
				.on_error(move |args| {
					let again = again.clone();
					this.failed(args.error, move || this.make_primary(id, again.clone()));
				}),
		);
	}

	/// Removes `email`. Its row goes away, so focus moves to the section's
	/// own button, and the notice says it's done.
	fn remove(&self, id: Id<EmailAddress>, email: String) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.notice.set(None);
		self.problem.set(None);
		let again = email.clone();
		self.remove.mutate_with(
			id,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.notice.set(Some(Added::Removed(email.clone())));
					this.settle_focus();
				})
				.on_error(move |args| {
					let again = again.clone();
					this.failed(args.error, move || this.remove(id, again.clone()));
				}),
		);
	}

	/// After a row's button goes away: focus to the open form's field, or
	/// to "Add an email address".
	fn settle_focus(&self) {
		if matches!(self.adding.get_untracked(), Adding::Closed) {
			self.opener_focus.request();
		} else {
			self.field_focus.request();
		}
	}

	/// Asks for proof when the server wants it, then tries again with
	/// `retry`; otherwise says what went wrong.
	fn failed(&self, error: ErrorResponse, retry: impl Fn() + Send + Sync + 'static) {
		if !self.proof.refused(&error, retry) {
			self.refused(error);
		}
	}

	/// Says what went wrong; when it's what was typed, focus goes back to
	/// the field, which it now describes.
	fn refused(&self, error: ErrorResponse) {
		let typed = !matches!(self.adding.get_untracked(), Adding::Closed)
			&& refuses(Some(&error), self.field_refusals());
		self.problem.set(Some(error));

		if typed {
			self.field_focus.request();
		}
	}

	/// The refusals of the open form's field: the address, then the code.
	fn field_refusals(&self) -> &'static [&'static str] {
		match self.adding.get_untracked() {
			Adding::Code(_) => CODE_REFUSALS,
			_ => EMAIL_REFUSALS,
		}
	}
}
