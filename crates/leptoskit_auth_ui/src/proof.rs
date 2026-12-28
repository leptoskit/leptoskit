//! "Confirm it's you": what a change waits for when the server wants fresh
//! proof first.
//!
//! Changes to how someone signs in, and deleting the account, need a recent
//! sign-in, or a step-up with a passkey or the authenticator app when the
//! account has one. The server refuses with `step_up_required` or
//! `reauthenticate`; [`Proof::refused`] keeps the change, asks for the proof
//! in a dialog, and runs the change again once it's given.
//!
//! Signing in again means signing out here, unless the app says how with
//! [`provide_sign_in_again`]: an app whose sessions come from another site,
//! such as an admin signed in through its main site, sends the person there.

use std::sync::Arc;

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Factor;
use leptoskit_auth::MfaStatus;
use leptoskit_auth::PublicSession;
use leptoskit_auth::client::mfa;
use leptoskit_auth::client::sign_out_mutation;
use leptoskit_auth::client::step_up;
use leptoskit_auth::client::step_up_with_passkey;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::Keyboard;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Modal;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::ErrorArgs;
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
use leptoskit_reactive::With;
use leptoskit_reactive::provide_context;
use leptoskit_reactive::untrack;
use leptoskit_reactive::use_context;

use crate::Element as Part;
use crate::parts::CODE_REFUSALS;
use crate::parts::FieldRefusal;
use crate::parts::field;
use crate::parts::form_problem;
use crate::parts::on_enter;
use crate::parts::pressed;
use crate::parts::problem;
use crate::parts::refuses;
use crate::use_appearance;
use crate::use_messages;

/// The id of what went wrong with the code typed, under its field.
const PROBLEM_ID: &str = "lk-proof-problem";

/// How the app signs someone in again, when it isn't signing out here.
#[derive(Clone)]
struct SignInAgain(Arc<dyn Fn() + Send + Sync>);

/// Says how someone signs in again when a change needs a recent sign-in:
/// "Sign in again" runs `sign_in_again` in place of signing out here. An
/// app whose sessions come from another site provides it, such as an admin
/// that sends the person to its main site and back to the page they were
/// on. Call it once, beside [`provide`](crate::provide).
///
/// ```ignore
/// leptoskit::auth_ui::provide_sign_in_again(|| go("/sign-in/fresh?return_to=/users"));
/// ```
pub fn provide_sign_in_again(sign_in_again: impl Fn() + Send + Sync + 'static) {
	provide_context(SignInAgain(Arc::new(sign_in_again)));
}

/// "Confirm it's you" for an app's own screens: the dialog the drop-ins
/// show when the server wants fresh proof before a change, for a change the
/// app makes itself.
///
/// Make it where the screen's state is made, under the owner that holds the
/// `QueryClient`, keep [`view`](Self::view) in the screen's tree, and give
/// each refusal to [`refused`](Self::refused): for `step_up_required` it
/// asks for a passkey or a code from the authenticator app, for
/// `reauthenticate` it offers to sign in again
/// ([`provide_sign_in_again`] says how), and once the person has proved
/// it's them the change runs again. It reads which factors the account has
/// only once it asks.
///
/// ```ignore
/// let confirm = ConfirmItsYou::new();
/// let decide = use_mutation(decide_device());
/// let approve = move || {
/// 	decide.mutate_with(
/// 		decision.clone(),
/// 		MutateCallbacks::new().on_error(move |args| {
/// 			confirm.refused(&args.error, None, approve);
/// 		}),
/// 	);
/// };
/// View().child(sheet).child(confirm.view())
/// ```
#[derive(Clone, Copy)]
pub struct ConfirmItsYou {
	proof: Proof,
	/// Whether it has asked, so the account's factors load.
	asked: RwSignal<bool>,
}

impl ConfirmItsYou {
	/// Made in the owner that holds the `QueryClient`.
	#[must_use]
	pub fn new() -> Self {
		let asked = RwSignal::new(false);
		let mfa = use_query_with(
			mfa(),
			|| (),
			QueryObserverOptions::default().with_enabled(move || asked.get()),
		);

		Self {
			proof: Proof::new(mfa),
			asked,
		}
	}

	/// Whether `error` asks for proof: `step_up_required` or
	/// `reauthenticate`. If it does, the dialog shows, saying `why` when
	/// there is one in place of its usual words, and `retry` runs once the
	/// person gives it.
	pub fn refused(
		&self,
		error: &ErrorResponse,
		why: Option<String>,
		retry: impl Fn() + Send + Sync + 'static,
	) -> bool {
		let refused = self.proof.refused_saying(error, why, retry);

		if refused {
			self.asked.set(true);
		}

		refused
	}

	/// Whether `error` is one [`refused`](Self::refused) answers, so the
	/// screen needn't show it too.
	#[must_use]
	pub fn answers(error: &ErrorResponse) -> bool {
		matches!(error.error.as_str(), "step_up_required" | "reauthenticate")
	}

	/// Whether a change is waiting for proof.
	#[must_use]
	pub fn is_asking(&self) -> bool {
		self.proof.is_asking()
	}

	/// The dialog. Keep it in the screen's tree: it shows only while a
	/// change waits.
	#[must_use]
	pub fn view(&self) -> Element {
		self.proof.view()
	}
}

impl Default for ConfirmItsYou {
	fn default() -> Self {
		Self::new()
	}
}

/// A change to run again once the person has proved it's them.
#[derive(Clone)]
pub(crate) struct Retry(Arc<dyn Fn() + Send + Sync>);

/// The proof a change waits for, shared by every section of a screen.
#[derive(Clone, Copy)]
pub(crate) struct Proof {
	mfa: QueryHandle<MfaStatus, ErrorResponse>,
	step_up: MutationHandle<String, PublicSession, ErrorResponse>,
	passkey: MutationHandle<(), PublicSession, ErrorResponse>,
	sign_out: MutationHandle<(), (), ErrorResponse>,
	waiting: RwSignal<Option<Retry>>,
	reauthenticate: RwSignal<bool>,
	code: RwSignal<String>,
	/// Whether the person asked for the codes, when the dialog starts with
	/// a passkey.
	other_method: RwSignal<bool>,
	/// Why the dialog asks, in place of its usual words: what an
	/// organization asks of the session.
	why: RwSignal<Option<String>>,
	problem: RwSignal<Option<ErrorResponse>>,
	/// Moves focus back to the code field when the code is refused.
	field_focus: FocusRequest,
}

impl Proof {
	/// Made in the owner that holds the `QueryClient`. `mfa` says which
	/// factors the account has.
	pub(crate) fn new(mfa: QueryHandle<MfaStatus, ErrorResponse>) -> Self {
		Self::with_passkey_scope(mfa, step_up_with_passkey())
	}

	pub(crate) fn with_passkey_scope(
		mfa: QueryHandle<MfaStatus, ErrorResponse>,
		passkey: leptoskit_query::MutationScope<(), PublicSession, ErrorResponse>,
	) -> Self {
		Self {
			mfa,
			step_up: use_mutation(step_up()),
			passkey: use_mutation(passkey),
			sign_out: use_mutation(sign_out_mutation()),
			waiting: RwSignal::new(None),
			reauthenticate: RwSignal::new(false),
			code: RwSignal::new(String::new()),
			other_method: RwSignal::new(false),
			why: RwSignal::new(None),
			problem: RwSignal::new(None),
			field_focus: FocusRequest::new(),
		}
	}

	/// Whether `error` asks for proof. If it does, `retry` runs once the
	/// person gives it, and the dialog shows until then.
	pub(crate) fn refused(
		&self,
		error: &ErrorResponse,
		retry: impl Fn() + Send + Sync + 'static,
	) -> bool {
		self.refused_saying(error, None, retry)
	}

	/// As [`refused`](Self::refused), saying `why` in place of the dialog's
	/// usual words when there is one.
	pub(crate) fn refused_saying(
		&self,
		error: &ErrorResponse,
		why: Option<String>,
		retry: impl Fn() + Send + Sync + 'static,
	) -> bool {
		let kind = error.error.as_str();

		if !matches!(kind, "step_up_required" | "reauthenticate") {
			return false;
		}

		if untrack(|| self.checking()) {
			return true;
		}

		self.why.set(why);

		if kind == "step_up_required" {
			self.step_up(retry);
		} else {
			self.reauthenticate.set(true);
		}

		true
	}

	/// Asks for a step-up, saying `why`, such as an organization's policy,
	/// and runs `retry` once the person gives it.
	pub(crate) fn step_up_for(&self, why: String, retry: impl Fn() + Send + Sync + 'static) {
		if untrack(|| self.checking()) {
			return;
		}

		self.why.set(Some(why));
		self.step_up(retry);
	}

	/// Asks the person to sign in again, saying `why`.
	pub(crate) fn sign_in_again_for(&self, why: String) {
		if untrack(|| self.checking()) {
			return;
		}

		self.why.set(Some(why));
		self.reauthenticate.set(true);
	}

	fn step_up(&self, retry: impl Fn() + Send + Sync + 'static) {
		self.code.set(String::new());
		self.other_method.set(false);
		self.problem.set(None);
		self.waiting.set(Some(Retry(Arc::new(retry))));
	}

	/// Whether a change is waiting for proof.
	pub(crate) fn is_asking(&self) -> bool {
		self.waiting.with(Option::is_some) || self.reauthenticate.get()
	}

	/// The dialog that asks for proof. It's always in the tree, and shows
	/// only while a change waits.
	///
	/// While a passkey ceremony runs, the dialog closes without dropping the
	/// waiting change: on the web a modal `<dialog>` makes everything outside
	/// it inert and under its top-layer backdrop, blocking a browser-extension
	/// passkey manager's prompt, and on native platforms the system passkey
	/// sheet takes its place. When the ceremony fails or is cancelled, the
	/// dialog opens again with any problem shown.
	pub(crate) fn view(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let open = self.is_asking() && !self.passkey.is_pending();
		let dialog = Modal(open)
			.class(appearance.class(Part::Overlay))
			.aria_label(messages.confirm_title())
			.on_dismiss(move || this.dismiss());

		if !open {
			return dialog;
		}

		dialog.child(if self.reauthenticate.get() {
			self.sign_in_again()
		} else {
			self.step_up_view()
		})
	}

	fn panel(description: String) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();

		View().class(appearance.class(Part::Card)).child(
			View()
				.class(appearance.class(Part::Header))
				.child(Heading(2, messages.confirm_title()).class(appearance.class(Part::Title)))
				.child(Text(description).class(appearance.class(Part::Subtitle))),
		)
	}

	fn step_up_view(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let checking = self.step_up.is_pending() || self.passkey.is_pending();
		let panel = Self::panel(
			self.why
				.get()
				.unwrap_or_else(|| messages.confirm_description()),
		);

		let Some(status) = self.mfa.data() else {
			return panel.child(match self.mfa.error() {
				Some(error) => Alert(messages.error(&error)).class(appearance.class(Part::Alert)),
				None => Status(messages.loading()).class(appearance.class(Part::Loading)),
			});
		};

		let codes = status.totp || status.recovery_codes > 0;
		let passkey = status.passkeys > 0;
		// The passkey on its own, with the codes behind "Use another
		// method", unless the person made the authenticator app their
		// default.
		let passkey_first = passkey
			&& codes && status.default_factor.unwrap_or(Factor::Passkey)
			== Factor::Passkey
			&& !self.other_method.get();
		let passkey_button = |primary: bool| {
			// Pressable while it checks, so focus stays on it; a second
			// press does nothing.
			Button(messages.use_passkey())
				.aria_busy(checking)
				.on_press(move || this.with_passkey())
				.class(appearance.class(if primary {
					Part::PrimaryButton
				} else {
					Part::SecondaryButton
				}))
		};
		let cancel = Button(messages.cancel())
			.on_press(move || this.cancel())
			.class(appearance.class(Part::LinkButton));
		let mut form = View().class(appearance.class(Part::Form));
		// The buttons go in one row, the way out last.
		let mut buttons = View().class(appearance.class(Part::RowActions));

		if passkey_first {
			let other = self.other_method;
			let field_focus = self.field_focus;
			buttons = buttons.child(passkey_button(true)).child(
				Button(messages.use_another_method())
					.aria_busy(checking)
					.on_press(move || {
						if untrack(|| this.checking()) {
							return;
						}

						// The code's field takes the passkey's place:
						// focus goes to it.
						other.set(true);
						field_focus.request();
					})
					.class(appearance.class(Part::LinkButton)),
			);
		} else {
			if codes {
				let code = self.code;
				let label = messages.step_up_code_label();

				let wrong =
					FieldRefusal::of(self.problem.get().as_ref(), CODE_REFUSALS, PROBLEM_ID)
						.saying_instead(messages.step_up_code_wrong());
				form = form.child(
					field(
						label.clone(),
						wrong.mark(
							TextInput()
								.aria_label(label)
								.aria_required(true)
								.keyboard(Keyboard::Text)
								.autocomplete("one-time-code")
								.value(code.get_untracked())
								.on_change(move |text| code.set(text.to_owned()))
								.submit_label(SubmitLabel::Go)
								.on_key(on_enter(move || this.with_code()))
								.focus_on(self.field_focus)
								.class(appearance.class(Part::CodeInput)),
							&[],
						),
					)
					.children(wrong.said()),
				);
				buttons = buttons.child(
					Button(if checking {
						messages.working()
					} else {
						messages.confirm()
					})
					// Pressable while it checks: `with_code` ignores a
					// second press, and focus stays on it.
					.enabled(!self.code.with(|code| code.trim().is_empty()))
					.aria_busy(checking)
					.on_press(pressed(move || this.with_code()))
					.class(appearance.class(Part::PrimaryButton)),
				);
			}

			if passkey {
				buttons = buttons.child(passkey_button(!codes));
			}
		}

		// What went wrong that isn't the code's is the form's, after its
		// buttons.
		panel.child(
			form.child(buttons.child(cancel))
				.children(form_problem(self.problem.get(), &[CODE_REFUSALS])),
		)
	}

	fn sign_in_again(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let signing_out = self.sign_out.is_pending();
		let panel = Self::panel(self.why.get().unwrap_or_else(|| messages.sign_in_again()));
		let cancel = Button(messages.cancel())
			.on_press(move || this.cancel())
			.class(appearance.class(Part::LinkButton));

		if let Some(SignInAgain(sign_in_again)) = use_context::<SignInAgain>() {
			return panel.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(messages.sign_in_again_elsewhere())
							.on_press(move || sign_in_again())
							.class(appearance.class(Part::PrimaryButton)),
					)
					.child(cancel),
			);
		}

		panel.child(
			View()
				.class(appearance.class(Part::Form))
				.child(
					View()
						.class(appearance.class(Part::RowActions))
						.child(
							Button(messages.sign_out_to_sign_in_again())
								.aria_busy(signing_out)
								.on_press(move || {
									if untrack(|| this.sign_out.is_pending()) {
										return;
									}

									let reauthenticate = this.reauthenticate;
									this.sign_out.mutate_with(
										(),
										MutateCallbacks::new()
											.on_success(move |_| reauthenticate.set(false)),
									);
								})
								.class(appearance.class(Part::PrimaryButton)),
						)
						.child(cancel),
				)
				.children(problem(self.sign_out.error())),
		)
	}

	fn with_code(&self) {
		let code = self.code.get_untracked().trim().to_owned();

		if code.is_empty() || untrack(|| self.checking()) {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.step_up.mutate_with(
			code,
			MutateCallbacks::new()
				.on_success(move |_| this.proven())
				.on_error(move |args| {
					let typed = refuses(Some(&args.error), CODE_REFUSALS);
					this.problem.set(Some(args.error));
					if typed {
						this.field_focus.request();
					}
				}),
		);
	}

	/// Whether a code or a passkey is being checked.
	fn checking(&self) -> bool {
		self.step_up.is_pending() || self.passkey.is_pending()
	}

	fn with_passkey(&self) {
		if untrack(|| self.checking()) {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.passkey.mutate_with(
			(),
			MutateCallbacks::new()
				.on_success(move |_| this.proven())
				.on_error(move |args: ErrorArgs<ErrorResponse, (), ()>| {
					// Closing the passkey prompt isn't a problem to show.
					if args.error.error != "cancelled" {
						this.problem.set(Some(args.error));
					}
				}),
		);
	}

	/// The proof is in: run the change that waited for it.
	fn proven(&self) {
		self.code.set(String::new());

		if let Some(Retry(retry)) = self.waiting.get_untracked() {
			self.waiting.set(None);
			retry();
		}
	}

	/// Ignores a dismiss that arrives while a passkey ceremony holds the dialog
	/// closed; otherwise cancels the waiting change.
	fn dismiss(&self) {
		if untrack(|| self.passkey.is_pending()) {
			return;
		}

		self.cancel();
	}

	/// Drops the change that waited, and closes the dialog.
	pub(crate) fn cancel(&self) {
		self.waiting.set(None);
		self.reauthenticate.set(false);
		self.why.set(None);
		self.problem.set(None);
		self.code.set(String::new());
		self.other_method.set(false);
	}
}
