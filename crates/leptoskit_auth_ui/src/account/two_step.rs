//! "Two-step verification": the authenticator app, set up from a QR code,
//! and the backup codes that stand in for it.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Factor;
use leptoskit_auth::MfaStatus;
use leptoskit_auth::RecoveryCodes;
use leptoskit_auth::TotpSetup;
use leptoskit_auth::client::TotpConfirmation;
use leptoskit_auth::client::confirm_totp;
use leptoskit_auth::client::disable_totp;
use leptoskit_auth::client::enroll_totp;
use leptoskit_auth::client::qr_code;
use leptoskit_auth::client::regenerate_recovery_codes;
use leptoskit_auth::client::set_default_factor;
use leptoskit_native::Color;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::Keyboard;
use leptoskit_native::PathData;
use leptoskit_native::SubmitLabel;
use leptoskit_native::VectorPath;
use leptoskit_native::ViewBox;
use leptoskit_native::components::Button;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::Vector;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::SuccessArgs;
use leptoskit_query::use_mutation;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::With;
use leptoskit_reactive::untrack;

use crate::Element as Part;
use crate::parts::CODE_REFUSALS;
use crate::parts::FieldRefusal;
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

/// The id of what went wrong with the app's code, under its field.
const PROBLEM_ID: &str = "lk-two-step-problem";

/// The two-step verification section's state.
#[derive(Clone, Copy)]
pub(crate) struct TwoStepState {
	proof: Proof,
	mfa: QueryHandle<MfaStatus, ErrorResponse>,
	enroll: MutationHandle<(), TotpSetup, ErrorResponse>,
	confirm: MutationHandle<String, TotpConfirmation, ErrorResponse>,
	disable: MutationHandle<(), (), ErrorResponse>,
	regenerate: MutationHandle<(), RecoveryCodes, ErrorResponse>,
	default: MutationHandle<Factor, MfaStatus, ErrorResponse>,
	/// The app being set up: its secret, until a code from it confirms it.
	pub(super) setup: RwSignal<Option<TotpSetup>>,
	code: RwSignal<String>,
	/// Backup codes to show once.
	pub(super) codes: RwSignal<Option<Vec<String>>>,
	problem: RwSignal<Option<ErrorResponse>>,
	/// Moves focus to the app's code field as it opens and when the code
	/// is refused.
	field_focus: FocusRequest,
	/// Moves focus back to the app's row (Set up, or Turn off once it's
	/// on) as the set-up or the backup codes close.
	opener_focus: FocusRequest,
	/// Moves focus to "I've saved them" as new backup codes show.
	codes_focus: FocusRequest,
	/// Whether Turn off asks to be sure, and the focus its question's
	/// button takes.
	turning_off: RwSignal<bool>,
	off_focus: FocusRequest,
	/// Whether the app just went on (`true`) or off, said in the notice.
	turned: RwSignal<Option<bool>>,
}

impl TwoStepState {
	pub(crate) fn new(
		proof: Proof,
		mfa: QueryHandle<MfaStatus, ErrorResponse>,
		codes: RwSignal<Option<Vec<String>>>,
	) -> Self {
		Self {
			proof,
			mfa,
			enroll: use_mutation(enroll_totp()),
			confirm: use_mutation(confirm_totp()),
			disable: use_mutation(disable_totp()),
			regenerate: use_mutation(regenerate_recovery_codes()),
			default: use_mutation(set_default_factor()),
			setup: RwSignal::new(None),
			code: RwSignal::new(String::new()),
			codes,
			problem: RwSignal::new(None),
			field_focus: FocusRequest::new(),
			opener_focus: FocusRequest::new(),
			codes_focus: FocusRequest::new(),
			turning_off: RwSignal::new(false),
			off_focus: FocusRequest::new(),
			turned: RwSignal::new(None),
		}
	}

	pub(crate) fn view(&self) -> Element {
		let messages = use_messages();
		let mut body = Vec::new();
		let codes = self.codes.get();

		// Always there, so "Save these codes" is announced as they show,
		// and the app going on or off as it does.
		body.push(notice(codes.as_ref().map_or_else(
			|| {
				self.turned
					.get()
					.map(|on| messages.authenticator_turned(on))
			},
			|_| Some(messages.save_codes()),
		)));

		if let Some(codes) = codes {
			body.push(self.codes(&codes));
		} else if let Some(setup) = self.setup.get() {
			body.push(self.setting_up(&setup));
		} else if let Some(status) = self.mfa.data() {
			body.extend(self.rows(&status));
		} else {
			let mfa = self.mfa;
			body.push(unloaded(self.mfa.error(), move || drop(mfa.refetch())));
		}

		// While the app is being set up, what went wrong is said in its
		// form (`setting_up`); otherwise here.
		if self.setup.get().is_none() || self.codes.get().is_some() {
			body.extend(problem(self.problem.get()));
		}

		section(
			messages.two_step_title(),
			messages.two_step_description(),
			body,
		)
	}

	fn is_busy(&self) -> bool {
		self.enroll.is_pending()
			|| self.confirm.is_pending()
			|| self.disable.is_pending()
			|| self.regenerate.is_pending()
			|| self.default.is_pending()
	}

	/// The authenticator app, on or not, the passkeys when there are some,
	/// which of them comes first, and the backup codes left.
	fn rows(&self, status: &MfaStatus) -> Vec<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.is_busy();
		let mut rows = Vec::new();

		rows.push(if status.totp && self.turning_off.get() {
			// Asked once more, as a row that removes something is: what
			// it stops, then the button that does it, and Cancel.
			let turning = self.disable.is_pending();
			row(
				messages.authenticator_app(),
				Self::default_badge(status, Factor::Totp),
				[messages.turn_off_authenticator_question()],
				[
					Button(if turning {
						messages.working()
					} else {
						messages.turn_off()
					})
					.aria_label(messages.turn_off_authenticator_label())
					.aria_busy(turning)
					.focus_on(self.off_focus)
					.on_press(move || this.turn_off())
					.class(appearance.class(Part::DangerButton)),
					Button(messages.cancel())
						.on_press(move || {
							this.turning_off.set(false);
							this.opener_focus.request();
						})
						.class(appearance.class(Part::LinkButton)),
				],
			)
		} else if status.totp {
			row(
				messages.authenticator_app(),
				Self::default_badge(status, Factor::Totp),
				[messages.authenticator_detail()],
				self.make_default(status, Factor::Totp)
					.into_iter()
					.chain([Button(messages.turn_off())
						.aria_label(messages.turn_off_authenticator_label())
						// Pressable while busy, so focus stays on it; the
						// press is ignored then.
						.aria_busy(busy)
						.focus_on(self.opener_focus)
						.on_press(move || {
							if !untrack(|| this.is_busy()) {
								this.turned.set(None);
								this.turning_off.set(true);
								this.off_focus.request();
							}
						})
						.class(appearance.class(Part::LinkButton))]),
			)
		} else {
			let starting = self.enroll.is_pending();
			row(
				messages.authenticator_app(),
				[],
				[messages.authenticator_detail()],
				[Button(if starting {
					messages.working()
				} else {
					messages.set_up_authenticator()
				})
				.aria_busy(busy)
				.focus_on(self.opener_focus)
				.on_press(move || this.start())
				.class(appearance.class(Part::SecondaryButton))],
			)
		});

		if status.passkeys > 0 {
			rows.push(row(
				messages.passkey_factor(),
				Self::default_badge(status, Factor::Passkey),
				[messages.passkey_factor_detail(status.passkeys)],
				self.make_default(status, Factor::Passkey),
			));
		}

		if status.totp || status.passkeys > 0 || status.recovery_codes > 0 {
			rows.push(row(
				messages.backup_codes(),
				[],
				// What making new ones does is said, not only heard.
				[
					messages.backup_codes_left(status.recovery_codes),
					messages.make_new_codes_hint(),
				],
				[Button(messages.make_new_codes())
					.aria_busy(busy)
					.on_press(move || this.make_new_codes())
					.class(appearance.class(Part::LinkButton))],
			));
		}

		rows
	}

	/// "Default" on the factor the second step of signing in starts with.
	fn default_badge(status: &MfaStatus, factor: Factor) -> Option<String> {
		(status.default_factor == Some(factor)).then(|| use_messages().default_badge())
	}

	/// "Make default" on a factor the account has that isn't the default.
	fn make_default(&self, status: &MfaStatus, factor: Factor) -> Option<Element> {
		if status.default_factor.is_none_or(|first| first == factor) {
			return None;
		}

		let messages = use_messages();
		let this = *self;
		Some(
			Button(messages.make_default())
				.aria_label(messages.make_default_label(factor))
				.aria_busy(self.is_busy())
				.on_press(move || this.choose(factor))
				.class(use_appearance().class(Part::LinkButton)),
		)
	}

	/// Asks for `factor` first from now on.
	fn choose(&self, factor: Factor) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.default.mutate_with(
			factor,
			MutateCallbacks::new()
				.on_error(move |args| this.failed(args.error, move || this.choose(factor))),
		);
	}

	/// The code to scan or key to type into the app, and the code from it
	/// that turns it on.
	fn setting_up(&self, setup: &TotpSetup) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let code = self.code;
		let label = messages.app_code_label();
		let confirming = self.confirm.is_pending();
		let wrong = FieldRefusal::of(self.problem.get().as_ref(), CODE_REFUSALS, PROBLEM_ID)
			.saying_instead(messages.app_code_wrong());

		View()
			.class(appearance.class(Part::Form))
			.child(Text(messages.scan_code()).class(appearance.class(Part::Hint)))
			.children(qr(&setup.uri, messages.qr_code_label()))
			.child(field(
				messages.setup_key_label(),
				Text(group(&setup.secret)).class(appearance.class(Part::Secret)),
			))
			.child(
				field(
					label.clone(),
					wrong.mark(
						TextInput()
							.aria_label(label)
							.aria_required(true)
							.keyboard(Keyboard::Number)
							.autocomplete("one-time-code")
							.value(code.get_untracked())
							.on_change(move |text| code.set(text.to_owned()))
							.submit_label(SubmitLabel::Go)
							.on_key(on_enter(move || this.turn_on()))
							.focus_on(self.field_focus)
							.class(appearance.class(Part::CodeInput)),
						&[],
					),
				)
				.children(wrong.said()),
			)
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(if confirming {
							messages.working()
						} else {
							messages.turn_on()
						})
						// Pressable while it checks: `turn_on` ignores a
						// second press, and focus stays on it.
						.enabled(code.with(|code| !code.trim().is_empty()))
						.aria_busy(confirming)
						.on_press(pressed(move || this.turn_on()))
						.class(appearance.class(Part::PrimaryButton)),
					)
					.child(
						Button(messages.cancel())
							.on_press(move || this.cancel())
							.class(appearance.class(Part::LinkButton)),
					),
			)
			.children(form_problem(self.problem.get(), &[CODE_REFUSALS]))
	}

	/// New backup codes, shown once.
	fn codes(&self, codes: &[String]) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let shown = self.codes;
		let opener = self.opener_focus;

		View()
			.class(appearance.class(Part::Form))
			.child(
				// A named group, so the codes are heard as one set.
				View()
					.class(appearance.class(Part::Codes))
					.role(leptoskit_native::Role::Group)
					.aria_label(messages.backup_codes())
					.children(
						codes
							.iter()
							.map(|code| Text(code.clone()).class(appearance.class(Part::Secret))),
					),
			)
			.child(
				View().class(appearance.class(Part::RowActions)).child(
					Button(messages.saved_codes())
						.focus_on(self.codes_focus)
						.on_press(move || {
							shown.set(None);
							opener.request();
						})
						.class(appearance.class(Part::PrimaryButton)),
				),
			)
	}

	/// Starts setting up the app: the server makes its secret.
	fn start(&self) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.turned.set(None);
		self.enroll.mutate_with(
			(),
			MutateCallbacks::new()
				.on_success(move |args: SuccessArgs<TotpSetup, (), ()>| {
					this.code.set(String::new());
					this.setup.set(Some(args.data.clone()));
					this.field_focus.request();
				})
				.on_error(move |args| this.failed(args.error, move || this.start())),
		);
	}

	fn stop(&self) {
		self.code.set(String::new());
		self.problem.set(None);
		self.setup.set(None);
	}

	/// Leaves the set-up, focus going back to Set up.
	fn cancel(&self) {
		self.stop();
		self.opener_focus.request();
	}

	/// Turns the app on with a code from it.
	fn turn_on(&self) {
		let code = self.code.get_untracked().trim().to_owned();

		if code.is_empty() || self.confirm.is_pending() {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.confirm.mutate_with(
			code,
			MutateCallbacks::new()
				.on_success(move |args: SuccessArgs<TotpConfirmation, String, ()>| {
					this.stop();
					this.turned.set(Some(true));
					if let Some(codes) = &args.data.recovery_codes {
						this.codes.set(Some(codes.codes.clone()));
						this.codes_focus.request();
					} else {
						this.opener_focus.request();
					}
				})
				.on_error(move |args| this.failed(args.error, move || this.turn_on())),
		);
	}

	/// Turns the app off, once asked. Its row goes back to Set up, which
	/// takes focus, and the notice says it's off.
	fn turn_off(&self) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.disable.mutate_with(
			(),
			MutateCallbacks::new()
				.on_success(move |_| {
					this.turning_off.set(false);
					this.turned.set(Some(false));
					this.opener_focus.request();
				})
				.on_error(move |args| this.failed(args.error, move || this.turn_off())),
		);
	}

	fn make_new_codes(&self) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.turned.set(None);
		self.regenerate.mutate_with(
			(),
			MutateCallbacks::new()
				.on_success(move |args: SuccessArgs<RecoveryCodes, (), ()>| {
					this.codes.set(Some(args.data.codes));
					this.codes_focus.request();
				})
				.on_error(move |args| this.failed(args.error, move || this.make_new_codes())),
		);
	}

	fn failed(&self, error: ErrorResponse, retry: impl Fn() + Send + Sync + 'static) {
		if !self.proof.refused(&error, retry) {
			let typed =
				self.setup.get_untracked().is_some() && refuses(Some(&error), CODE_REFUSALS);
			self.problem.set(Some(error));

			if typed {
				self.field_focus.request();
			}
		}
	}
}

/// The setup link as a QR code, black on white whatever the appearance, so
/// a camera reads it. `None` when it can't be one; the key below it still
/// works.
fn qr(uri: &str, label: String) -> Option<Element> {
	let code = qr_code(uri)?;
	#[allow(
		clippy::cast_precision_loss,
		reason = "a QR code is at most 185 modules a side"
	)]
	let side = code.side() as f32;
	let view_box = ViewBox::new(0.0, 0.0, side, side).ok()?;
	let path = PathData::parse(&code.path()).ok()?;

	Some(
		Vector(view_box)
			.aria_label(label)
			.class(use_appearance().class(Part::QrCode))
			.path(VectorPath::new(path).fill(Color::rgba(0, 0, 0, 255))),
	)
}

/// A setup key in groups of four, as authenticator apps print them, so
/// it's easier to type.
pub(crate) fn group(key: &str) -> String {
	key.as_bytes()
		.chunks(4)
		.map(|chunk| String::from_utf8_lossy(chunk).into_owned())
		.collect::<Vec<_>>()
		.join(" ")
}
