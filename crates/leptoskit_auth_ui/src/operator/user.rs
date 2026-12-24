//! One account, for an app's operators: its state, addresses, how it signs
//! in, where it's signed in, its organizations, and what happened to it,
//! with what support can do to it.

use std::sync::Arc;

use leptoskit_auth::Account;
use leptoskit_auth::AccountOverview;
use leptoskit_auth::Activity;
use leptoskit_auth::DisableAccount;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Event;
use leptoskit_auth::ImpersonationLink;
use leptoskit_auth::Organization;
use leptoskit_auth::client::AccountAction;
use leptoskit_auth::client::AccountChange;
use leptoskit_auth::client::ActivityPage;
use leptoskit_auth::client::Impersonation;
use leptoskit_auth::client::OPERATOR_ROUTES;
use leptoskit_auth::client::go_to;
use leptoskit_auth::client::mfa;
use leptoskit_auth::client::operator_account;
use leptoskit_auth::client::operator_activity;
use leptoskit_auth::client::operator_change;
use leptoskit_auth::client::operator_impersonate;
use leptoskit_auth::client::use_auth;
use leptoskit_db::Id;
use leptoskit_db::Timestamp;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::IntoView;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Button;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::SuccessArgs;
use leptoskit_query::now_ms;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::With;
use leptoskit_reactive::WithUntracked;
use leptoskit_reactive::untrack;

use super::Open;
use super::PAGE;
use super::Then;
use super::pages;
use crate::Element as Part;
use crate::Messages;
use crate::account::activity::entry;
use crate::account::devices::device_name;
use crate::account::devices::whereabouts;
use crate::account::merge::short;
use crate::parts::field;
use crate::parts::notice;
use crate::parts::on_enter;
use crate::parts::pick_one;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section;
use crate::parts::section_focusing;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::screens;
use crate::use_appearance;
use crate::use_messages;

/// How long a disable may last, in days: `None` until an operator enables
/// it.
const LENGTHS: [Option<u32>; 4] = [None, Some(1), Some(7), Some(30)];

/// A day, in milliseconds.
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// Whether signing in as an account asks the operator why.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AskWhy {
	/// It doesn't: an app's own operator routes take no reason.
	#[default]
	No,
	/// It asks, and goes on without an answer.
	Optional,
	/// It asks, and waits for an answer, as LeptosKit Cloud does for a
	/// production environment.
	Required,
}

/// One account, as an app's operators see it, like a user's page in
/// Clerk's dashboard: whether it's disabled or locked, its addresses, its
/// password, second factors, passkeys, connected accounts and wallets,
/// where it's signed in, its organizations, and what happened to it, with
/// who did it. Support can disable it for a reason (for a while, or until
/// someone enables it), enable it, unlock it, sign it out everywhere, reset
/// its two-step verification for someone who lost their phone, sign in as
/// its owner to see what they see, and delete it. Each asks before it
/// acts, and asks the operator to prove it's them ("Confirm it's you")
/// when the server wants a recent sign-in. An operator's own account, and
/// other operators', only show.
///
/// It reads the app's `/auth/operator` routes, or those `routes` names,
/// and the signed-in person must be one of the app's operators. It reads
/// the app's [`Appearance`](crate::Appearance) and
/// [`Messages`](crate::Messages), and needs [`provide`](crate::provide)
/// when the app starts.
///
/// ```ignore
/// use leptoskit::auth_ui::operator::User;
///
/// fn user(account: Id<Account>) -> Element {
/// 	User::new(account)
/// 		.on_deleted(|| navigate("/users"))
/// 		.on_organization(|organization| navigate(&format!("/organizations/{organization}")))
/// 		.into_view()
/// }
/// ```
#[derive(Clone)]
pub struct User {
	account: Id<Account>,
	routes: String,
	why: AskWhy,
	deleted: Option<Then>,
	organization: Option<Open<Organization>>,
}

impl User {
	/// The page of `account`, from this site's own operator routes.
	#[must_use]
	pub fn new(account: Id<Account>) -> Self {
		Self {
			account,
			routes: OPERATOR_ROUTES.to_owned(),
			why: AskWhy::No,
			deleted: None,
			organization: None,
		}
	}

	/// Reads and changes the account through `routes`, which pass the
	/// `/auth/operator` routes on, such as `/admin/api/operator`.
	#[must_use]
	pub fn routes(mut self, routes: impl Into<String>) -> Self {
		self.routes = routes.into();
		self
	}

	/// Whether signing in as the account asks why, and sends the answer,
	/// for routes that keep it, such as a platform's that records it in
	/// its audit log and the account's activity.
	#[must_use]
	pub fn ask_why(mut self, why: AskWhy) -> Self {
		self.why = why;
		self
	}

	/// What the app does once the account is deleted, such as going back
	/// to the list. Without it, the page says it's gone.
	#[must_use]
	pub fn on_deleted(mut self, deleted: impl Fn() + Send + Sync + 'static) -> Self {
		self.deleted = Some(Arc::new(deleted));
		self
	}

	/// What Open does with one of its organizations, such as going to its
	/// page. Without it, they have no Open.
	#[must_use]
	pub fn on_organization(
		mut self,
		open: impl Fn(Id<Organization>) + Send + Sync + 'static,
	) -> Self {
		self.organization = Some(Arc::new(open));
		self
	}

	fn render(&self) -> Element {
		let state = screens::operator_user();
		state.at(&self.routes, self.account);

		if state.why.get_untracked() != self.why {
			state.why.set(self.why);
		}

		state.view(self.deleted.as_ref(), self.organization.as_ref())
	}
}

impl From<User> for Element {
	fn from(user: User) -> Self {
		user.render()
	}
}

impl IntoView for User {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// What the page is asking about before it acts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asking {
	Disable,
	SignOut,
	Reset,
	Impersonate,
	Delete,
}

/// What the last change did, for the notice under the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Done {
	Disabled,
	Enabled,
	Unlocked,
	SignedOut,
	Reset,
}

impl Done {
	/// What a change did, unless it deleted the account.
	const fn of(action: &AccountAction) -> Option<Self> {
		match action {
			AccountAction::Disable(_) => Some(Self::Disabled),
			AccountAction::Enable => Some(Self::Enabled),
			AccountAction::Unlock => Some(Self::Unlocked),
			AccountAction::SignOut => Some(Self::SignedOut),
			AccountAction::ResetTwoStep => Some(Self::Reset),
			AccountAction::Delete => None,
		}
	}

	fn notice(self, messages: &dyn Messages) -> String {
		match self {
			Self::Disabled => messages.operator_disabled(),
			Self::Enabled => messages.operator_enabled(),
			Self::Unlocked => messages.operator_unlocked(),
			Self::SignedOut => messages.operator_signed_out(),
			Self::Reset => messages.operator_was_reset(),
		}
	}
}

/// The account page's state, made once under the app's root owner.
#[derive(Clone, Copy)]
pub(crate) struct UserState {
	/// Where the operator routes are.
	routes: RwSignal<String>,
	/// The account shown.
	account: RwSignal<Option<Id<Account>>>,
	overview: QueryHandle<AccountOverview, ErrorResponse>,
	/// The last entry of the activity page before, for an older page;
	/// `None` shows the newest, which come with the account.
	before: RwSignal<Option<Id<Event>>>,
	older: QueryHandle<Vec<Activity>, ErrorResponse>,
	proof: Proof,
	change: MutationHandle<AccountChange, (), ErrorResponse>,
	impersonate: MutationHandle<Impersonation, ImpersonationLink, ErrorResponse>,
	/// Whether signing in as it asks why.
	why: RwSignal<AskWhy>,
	asking: RwSignal<Option<Asking>>,
	/// Why the operator disables it, or signs in as it.
	reason: RwSignal<String>,
	/// For how many days, or until enabled.
	days: RwSignal<Option<u32>>,
	/// What the operator typed to delete it.
	typed: RwSignal<String>,
	notice: RwSignal<Option<Done>>,
	/// The account this page deleted.
	deleted: RwSignal<Option<Id<Account>>>,
	problem: RwSignal<Option<ErrorResponse>>,
	/// The last question asked, whose button takes focus back as it
	/// closes.
	asked: RwSignal<Option<Asking>>,
	/// Focus: what answers a question, as it opens; the button that
	/// asked, as it closes; the account's title once a change is made,
	/// where the notice says what it did.
	answer_focus: FocusRequest,
	/// The checked length, which takes focus as the arrow keys check
	/// another.
	days_focus: FocusRequest,
	back_focus: FocusRequest,
	title_focus: FocusRequest,
}

impl UserState {
	/// Made in the owner that holds the `QueryClient`. The account loads
	/// once the screen says which, and where the routes are.
	pub(crate) fn new() -> Self {
		let session = use_auth();
		let signed_in = move || matches!(session.data(), Some(Some(_)));
		let routes = RwSignal::new(String::new());
		let account = RwSignal::new(None);
		let before = RwSignal::new(None);
		let mfa = use_query_with(
			mfa(),
			|| (),
			QueryObserverOptions::default().with_enabled(signed_in),
		);
		let shown = move || {
			let routes = routes.get();
			let account = account.get()?;
			(!routes.is_empty()).then_some((routes, account))
		};

		Self {
			routes,
			account,
			overview: use_query_with(operator_account(), shown, QueryObserverOptions::default()),
			before,
			older: use_query_with(
				operator_activity(),
				move || {
					let before = before.get()?;
					let (routes, account) = shown()?;
					Some(ActivityPage {
						routes,
						account,
						before: Some(before),
					})
				},
				QueryObserverOptions::default(),
			),
			proof: Proof::new(mfa),
			change: use_mutation(operator_change()),
			impersonate: use_mutation(operator_impersonate()),
			why: RwSignal::new(AskWhy::No),
			asking: RwSignal::new(None),
			reason: RwSignal::new(String::new()),
			days: RwSignal::new(None),
			typed: RwSignal::new(String::new()),
			notice: RwSignal::new(None),
			deleted: RwSignal::new(None),
			problem: RwSignal::new(None),
			asked: RwSignal::new(None),
			answer_focus: FocusRequest::new(),
			days_focus: FocusRequest::new(),
			back_focus: FocusRequest::new(),
			title_focus: FocusRequest::new(),
		}
	}

	/// Shows `account` from `routes`, starting over when either changes.
	fn at(&self, routes: &str, account: Id<Account>) {
		let moved = self.routes.with_untracked(|shown| shown != routes);

		if moved || self.account.get_untracked() != Some(account) {
			self.routes.set(routes.to_owned());
			self.account.set(Some(account));
			self.before.set(None);
			self.notice.set(None);
			self.close();
		}
	}

	fn view(&self, deleted: Option<&Then>, organization: Option<&Open<Organization>>) -> Element {
		let messages = use_messages();
		let account = self.account.get();

		let page = if account.is_some() && self.deleted.get() == account {
			pages(
				messages.operator_account_title(),
				vec![
					Status(messages.operator_deleted()).class(use_appearance().class(Part::Notice)),
				],
			)
		} else if let Some(overview) = self.overview.data() {
			let mut sections = vec![
				self.state(&overview, deleted),
				emails(&overview),
				methods(&overview),
				devices(&overview),
			];
			sections.extend(organizations(&overview, organization));
			sections.push(self.activity(&overview));
			pages(name(&overview), sections)
		} else {
			let overview = self.overview;
			pages(
				messages.operator_account_title(),
				vec![unloaded(self.overview.error(), move || {
					drop(overview.refetch());
				})],
			)
		};

		page.child(self.proof.view())
	}

	/// The account: its state, and what support can do.
	fn state(&self, overview: &AccountOverview, deleted: Option<&Then>) -> Element {
		let messages = use_messages();
		let appearance = use_appearance();
		let name = name(overview);
		let locked = overview.locked_until.is_some();
		let badges = [
			overview
				.disabled
				.is_some()
				.then(|| messages.disabled_badge()),
			locked.then(|| messages.locked_badge()),
			overview.operator.then(|| messages.operator_badge()),
		]
		.into_iter()
		.flatten();
		let mut details = vec![
			messages.made_on(&messages.date(overview.created_at)),
			messages.id_detail(&overview.id.to_string()),
		];

		if let Some(disabled) = &overview.disabled {
			details.push(
				messages.operator_disabled_detail(
					&messages.date(disabled.at),
					disabled.reason.as_deref(),
					disabled
						.until
						.map(|until| messages.date_time(until))
						.as_deref(),
				),
			);
		}

		if let Some(until) = overview.locked_until {
			details.push(messages.operator_locked_until(&messages.date_time(until)));
		}

		if overview.operator {
			details.push(messages.operator_account_note());
		}

		let asking = self.asking.get();
		// The notice always there and first, so it keeps its place
		// whatever follows, and a change is announced as it happens.
		let mut body = vec![
			notice(self.notice.get().map(|done| done.notice(messages.as_ref()))),
			row(name.clone(), badges, details, []),
		];

		if !overview.operator && asking.is_none() {
			body.push(
				View()
					.class(appearance.class(Part::RowActions))
					.children(self.actions(overview)),
			);
		}

		if let Some(asking) = asking {
			body.push(self.form(asking, &name, deleted));
		} else {
			body.extend(problem(self.problem.get()));
		}

		section_focusing(
			messages.operator_account_title(),
			messages.operator_account_description(),
			body,
			self.title_focus,
		)
	}

	/// What support can do to the account now.
	fn actions(&self, overview: &AccountOverview) -> Vec<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.is_busy();
		let asked = self.asked.get();
		let ask = |label: String, asking: Asking, class: Part| {
			let button = Button(label)
				.aria_busy(busy)
				.on_press(move || this.ask(asking))
				.class(appearance.class(class));
			// The button that asked takes focus back as the question
			// closes.
			if asked == Some(asking) {
				button.focus_on(self.back_focus)
			} else {
				button
			}
		};
		let two_step =
			overview.mfa.totp || overview.mfa.recovery_codes > 0 || !overview.passkeys.is_empty();
		let mut actions = Vec::new();

		if overview.disabled.is_some() {
			actions.push(
				Button(messages.operator_enable())
					.aria_busy(busy)
					.on_press(move || {
						if !untrack(|| this.is_busy()) {
							this.change(AccountAction::Enable, None);
						}
					})
					.class(appearance.class(Part::SecondaryButton)),
			);
		} else {
			actions.push(ask(
				messages.operator_disable(),
				Asking::Disable,
				Part::SecondaryButton,
			));
		}

		if overview.locked_until.is_some() {
			actions.push(
				Button(messages.operator_unlock())
					.aria_busy(busy)
					.on_press(move || {
						if !untrack(|| this.is_busy()) {
							this.change(AccountAction::Unlock, None);
						}
					})
					.class(appearance.class(Part::SecondaryButton)),
			);
		}

		if !overview.devices.is_empty() {
			actions.push(ask(
				messages.operator_sign_out(),
				Asking::SignOut,
				Part::SecondaryButton,
			));
		}

		if two_step {
			actions.push(ask(
				messages.operator_reset_two_step(),
				Asking::Reset,
				Part::SecondaryButton,
			));
		}

		// A disabled account can't be signed in to, by anyone.
		if overview.disabled.is_none() {
			actions.push(ask(
				messages.operator_impersonate(),
				Asking::Impersonate,
				Part::SecondaryButton,
			));
		}

		actions.push(ask(
			messages.operator_delete(),
			Asking::Delete,
			Part::DangerButton,
		));

		actions
	}

	/// What the page asks before it acts, under the account.
	fn form(&self, asking: Asking, name: &str, deleted: Option<&Then>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let busy = self.is_busy();
		let working = |label: String| if busy { messages.working() } else { label };
		let mut form = View().class(appearance.class(Part::Form));

		let go = match asking {
			Asking::Disable => {
				let (asked, go) = self.disabling(busy);
				form = form.children(asked);
				go
			}
			Asking::SignOut => {
				form = form.child(
					Text(messages.operator_sign_out_explained())
						.class(appearance.class(Part::Hint)),
				);

				Button(working(messages.operator_sign_out()))
					.aria_busy(busy)
					.on_press(move || {
						if !untrack(|| this.is_busy()) {
							this.change(AccountAction::SignOut, None);
						}
					})
					.focus_on(self.answer_focus)
					.class(appearance.class(Part::DangerButton))
			}
			Asking::Reset => {
				form = form.child(
					Text(messages.operator_reset_explained()).class(appearance.class(Part::Hint)),
				);

				Button(working(messages.operator_reset()))
					.aria_busy(busy)
					.on_press(move || {
						if !untrack(|| this.is_busy()) {
							this.change(AccountAction::ResetTwoStep, None);
						}
					})
					.focus_on(self.answer_focus)
					.class(appearance.class(Part::DangerButton))
			}
			Asking::Impersonate => {
				let (asked, go) = self.impersonation(busy);
				form = form.children(asked);
				go
			}
			Asking::Delete => {
				let typed = self.typed;
				let prompt = messages.operator_delete_prompt(name);
				let matches = typed.with(|typed| confirms(typed, name));
				let then = deleted.cloned();
				let delete = {
					let name = name.to_owned();
					let then = then.clone();
					move || {
						if typed.with_untracked(|typed| confirms(typed, &name)) {
							this.change(AccountAction::Delete, then.clone());
						}
					}
				};

				form = form.child(field(
					prompt.clone(),
					TextInput()
						.aria_label(prompt)
						.aria_required(true)
						.autocomplete("off")
						.placeholder(name.to_owned())
						.value(typed.get_untracked())
						.on_change(move |text| typed.set(text.to_owned()))
						.submit_label(SubmitLabel::Go)
						.on_key(on_enter(delete))
						.focus_on(self.answer_focus)
						.class(appearance.class(Part::Input)),
				));

				Button(working(messages.operator_delete()))
					.enabled(matches)
					.aria_busy(busy)
					.on_press(move || {
						if !untrack(|| this.is_busy()) {
							this.change(AccountAction::Delete, then.clone());
						}
					})
					.class(appearance.class(Part::DangerButton))
			}
		};

		form.children(problem(self.problem.get())).child(
			View()
				.class(appearance.class(Part::RowActions))
				.child(go)
				.child(
					Button(messages.cancel())
						.aria_busy(busy)
						.on_press(move || {
							if untrack(|| this.is_busy()) {
								return;
							}

							this.close();
							this.back_focus.request();
						})
						.class(appearance.class(Part::LinkButton)),
				),
		)
	}

	/// What disabling the account asks: why, and for how long; and its
	/// button, which waits for a reason.
	fn disabling(&self, busy: bool) -> (Vec<Element>, Element) {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let reason = self.reason;
		let days = self.days;
		let label = messages.operator_disable_reason();
		let chosen = days.get();
		let given = reason.with(|reason| !reason.trim().is_empty());

		let asked = vec![
			Text(messages.operator_disable_explained()).class(appearance.class(Part::Hint)),
			field(
				label.clone(),
				TextInput()
					.aria_label(label)
					.aria_required(true)
					.autocomplete("off")
					.value(reason.get_untracked())
					.on_change(move |text| reason.set(text.to_owned()))
					.submit_label(SubmitLabel::Go)
					.on_key(on_enter(move || this.disable()))
					.focus_on(self.answer_focus)
					.class(appearance.class(Part::Input)),
			),
			// The group says its own name: the words over it are
			// for the eye, so they aren't read twice.
			View()
				.class(appearance.class(Part::Field))
				.child(
					Text(messages.operator_disable_for())
						.aria_hidden(true)
						.class(appearance.class(Part::Label)),
				)
				.child(pick_one(
					messages.operator_disable_for(),
					appearance.class(Part::RowActions),
					LENGTHS.len(),
					LENGTHS
						.iter()
						.position(|&length| length == chosen)
						.unwrap_or(0),
					self.days_focus,
					move |index| {
						if !untrack(|| this.is_busy()) {
							days.set(LENGTHS[index]);
						}
					},
					|index, on| {
						let length = LENGTHS[index];

						Pressable(messages.operator_disable_days(length))
							.aria_busy(busy)
							.on_press(move || {
								if !untrack(|| this.is_busy()) {
									days.set(length);
								}
							})
							.class(appearance.class(if on {
								Part::ChoiceSelected
							} else {
								Part::Choice
							}))
							.child(
								Text(messages.operator_disable_days(length))
									.class(appearance.class(Part::RowTitle)),
							)
					},
				)),
		];
		let go = Button(if busy {
			messages.working()
		} else {
			messages.operator_disable()
		})
		.enabled(given)
		.aria_busy(busy)
		.on_press(move || this.disable())
		.class(appearance.class(Part::DangerButton));

		(asked, go)
	}

	/// What signing in as the account asks: what it does, and why, where
	/// the routes keep a reason; and its button, which waits for a reason
	/// that's needed.
	fn impersonation(&self, busy: bool) -> (Vec<Element>, Element) {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let why = self.why.get();
		let reason = self.reason;
		let given = reason.with(|reason| !reason.trim().is_empty());
		let mut asked = vec![
			Text(messages.operator_impersonate_explained()).class(appearance.class(Part::Hint)),
		];

		if why != AskWhy::No {
			let label = messages.operator_impersonate_reason();
			let required = why == AskWhy::Required;

			asked.push(field(
				label.clone(),
				TextInput()
					.aria_label(label)
					.aria_required(required)
					.autocomplete("off")
					.value(reason.get_untracked())
					.on_change(move |text| reason.set(text.to_owned()))
					.submit_label(SubmitLabel::Go)
					.on_key(on_enter(move || this.sign_in_as()))
					.focus_on(self.answer_focus)
					.class(appearance.class(Part::Input)),
			));
			asked.push(
				Text(messages.operator_impersonate_reason_hint(required))
					.class(appearance.class(Part::Hint)),
			);
		}

		let go = Button(if busy {
			messages.working()
		} else {
			messages.operator_impersonate()
		})
		.enabled(why != AskWhy::Required || given)
		.aria_busy(busy)
		.on_press(move || this.sign_in_as())
		.class(appearance.class(Part::PrimaryButton));
		// With no reason to give, the button is what answers.
		let go = if why == AskWhy::No {
			go.focus_on(self.answer_focus)
		} else {
			go
		};

		(asked, go)
	}

	/// What happened to it, newest first, with who did it.
	fn activity(&self, overview: &AccountOverview) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let before = self.before;
		let mut body = Vec::new();
		let entries = if before.get().is_some() {
			self.older.data()
		} else {
			Some(overview.activity.clone())
		};

		match entries {
			Some(entries) if entries.is_empty() && before.get().is_none() => {
				body.push(Status(messages.no_activity()).class(appearance.class(Part::Empty)));
			}

			Some(entries) => {
				body.extend(entries.iter().map(entry));

				let older = (entries.len() >= PAGE)
					.then(|| entries.last().map(|last| last.id))
					.flatten()
					.map(|last| {
						Button(messages.older_activity())
							.on_press(move || before.set(Some(last)))
							.class(appearance.class(Part::SecondaryButton))
					});
				let newest = before.get().is_some().then(|| {
					Button(messages.newest_activity())
						.on_press(move || before.set(None))
						.class(appearance.class(Part::LinkButton))
				});

				if older.is_some() || newest.is_some() {
					body.push(
						View()
							.class(appearance.class(Part::RowActions))
							.children(older)
							.children(newest),
					);
				}
			}
			None => {
				let older = self.older;
				body.push(unloaded(self.older.error(), move || drop(older.refetch())));
			}
		}

		section(
			messages.activity_title(),
			messages.operator_activity_description(),
			body,
		)
	}

	fn is_busy(&self) -> bool {
		self.change.is_pending() || self.impersonate.is_pending() || self.proof.is_asking()
	}

	/// Asks before it acts, with focus on what answers.
	fn ask(&self, asking: Asking) {
		if untrack(|| self.is_busy()) {
			return;
		}

		self.reason.set(String::new());
		self.days.set(None);
		self.typed.set(String::new());
		self.problem.set(None);
		self.notice.set(None);
		self.asked.set(Some(asking));
		self.asking.set(Some(asking));
		self.answer_focus.request();
	}

	/// Stops asking, and forgets what was typed.
	fn close(&self) {
		self.asking.set(None);
		self.reason.set(String::new());
		self.days.set(None);
		self.typed.set(String::new());
		self.problem.set(None);
	}

	/// Disables it, for the reason given, for as long as chosen.
	fn disable(&self) {
		let reason = self.reason.get_untracked().trim().to_owned();

		if reason.is_empty() || untrack(|| self.is_busy()) {
			return;
		}

		let until = self.days.get_untracked().and_then(|days| {
			let at = now_ms().saturating_add(u64::from(days).saturating_mul(DAY_MS));
			Timestamp::from_timestamp_millis(i64::try_from(at).ok()?)
		});
		self.change(
			AccountAction::Disable(DisableAccount { reason, until }),
			None,
		);
	}

	/// Makes the change, running `then` once it's deleted.
	fn change(&self, action: AccountAction, then: Option<Then>) {
		let Some(account) = self.account.get_untracked() else {
			return;
		};

		if self.change.is_pending() {
			return;
		}

		let this = *self;
		let again = action.clone();
		let done = Done::of(&action);
		let then_again = then.clone();
		self.problem.set(None);
		self.notice.set(None);
		self.change.mutate_with(
			AccountChange {
				routes: self.routes.get_untracked(),
				account,
				action,
			},
			MutateCallbacks::new()
				.on_success(move |_| {
					this.close();

					if done.is_some() {
						// The buttons change with the account: focus goes
						// to its title, where the notice says what changed.
						this.notice.set(done);
						this.title_focus.request();
					} else {
						this.deleted.set(Some(account));

						if let Some(then) = then {
							then();
						}
					}
				})
				.on_error(move |args| {
					let retry = move || this.change(again.clone(), then_again.clone());

					if !this.proof.refused(&args.error, retry) {
						this.problem.set(Some(args.error));
					}
				}),
		);
	}

	/// Signs this browser in as the account, through the link the server
	/// makes.
	fn sign_in_as(&self) {
		let Some(account) = self.account.get_untracked() else {
			return;
		};

		if untrack(|| self.is_busy()) {
			return;
		}

		let why = self.why.get_untracked();
		let reason = Some(self.reason.get_untracked().trim().to_owned())
			.filter(|reason| why != AskWhy::No && !reason.is_empty());

		if why == AskWhy::Required && reason.is_none() {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.impersonate.mutate_with(
			Impersonation {
				routes: self.routes.get_untracked(),
				account,
				reason,
			},
			MutateCallbacks::new()
				.on_success(
					move |args: SuccessArgs<ImpersonationLink, Impersonation, ()>| match go_to(
						&args.data.url,
					) {
						Ok(()) => this.close(),
						Err(error) => this.problem.set(Some(error)),
					},
				)
				.on_error(move |args| {
					if !this.proof.refused(&args.error, move || this.sign_in_as()) {
						this.problem.set(Some(args.error));
					}
				}),
		);
	}
}

/// What the page calls the account: its primary address, or its ID.
fn name(overview: &AccountOverview) -> String {
	overview
		.emails
		.iter()
		.find(|email| email.primary)
		.or_else(|| overview.emails.first())
		.map_or_else(|| overview.id.to_string(), |email| email.email.clone())
}

/// Whether `typed` is the account's name, without regard to case or the
/// spaces around it.
fn confirms(typed: &str, name: &str) -> bool {
	typed.trim().eq_ignore_ascii_case(name.trim())
}

/// Its addresses, the primary one first.
fn emails(overview: &AccountOverview) -> Element {
	let messages = use_messages();
	let body: Vec<Element> = overview
		.emails
		.iter()
		.map(|email| {
			let badges = [
				email.primary.then(|| messages.primary_badge()),
				Some(if email.verified_at.is_some() {
					messages.verified_badge()
				} else {
					messages.unverified_badge()
				}),
			]
			.into_iter()
			.flatten();

			row(email.email.clone(), badges, [], [])
		})
		.collect();

	section(
		messages.emails_title(),
		messages.operator_emails_description(),
		body,
	)
}

/// How it signs in: its password, authenticator app, passkeys, connected
/// accounts and wallets.
fn methods(overview: &AccountOverview) -> Element {
	let messages = use_messages();
	let date = |at: Timestamp| messages.date(at);
	let mut body = vec![
		row(
			messages.password_title(),
			[],
			[messages.operator_password(overview.mfa.password)],
			[],
		),
		row(
			messages.authenticator_app(),
			[],
			[messages.operator_totp(overview.mfa.totp, overview.mfa.recovery_codes)],
			[],
		),
	];

	body.extend(overview.passkeys.iter().map(|passkey| {
		row(
			passkey.name.clone(),
			[messages.passkey_badge()],
			[messages.added_and_used(
				&date(passkey.created_at),
				passkey.last_used_at.map(date).as_deref(),
			)],
			[],
		)
	}));

	body.extend(overview.identities.iter().map(|identity| {
		let who = identity.email.clone().or_else(|| identity.name.clone());

		row(
			identity.provider_name.clone(),
			[],
			who.into_iter().chain([messages.added_and_used(
				&date(identity.created_at),
				identity.last_used_at.map(date).as_deref(),
			)]),
			[],
		)
	}));

	body.extend(overview.wallets.iter().map(|wallet| {
		let address = wallet.address.as_str();
		let name = wallet.label.clone().unwrap_or_else(|| short(address));

		row(
			name,
			[messages.wallet_badge()],
			[
				address.to_owned(),
				messages.added_and_used(
					&date(wallet.verified_at),
					Some(date(wallet.last_proved_at).as_str()),
				),
			],
			[],
		)
	}));

	section(
		messages.operator_methods_title(),
		messages.operator_methods_description(),
		body,
	)
}

/// Where it's signed in.
fn devices(overview: &AccountOverview) -> Element {
	let appearance = use_appearance();
	let messages = use_messages();
	let body: Vec<Element> = if overview.devices.is_empty() {
		vec![Status(messages.operator_no_devices()).class(appearance.class(Part::Empty))]
	} else {
		overview
			.devices
			.iter()
			.map(|device| {
				let details = whereabouts(device.place.as_ref(), device.ip_address.as_deref())
					.into_iter()
					.chain([messages.device_times(
						&messages.date(device.session.created_at),
						&messages.date(device.session.last_seen_at),
					)]);

				row(device_name(messages.as_ref(), device), [], details, [])
			})
			.collect()
	};

	section(
		messages.devices_title(),
		messages.operator_devices_description(),
		body,
	)
}

/// The organizations it's in, and its role in each, when the app has any.
fn organizations(overview: &AccountOverview, open: Option<&Open<Organization>>) -> Option<Element> {
	if overview.organizations.is_empty() {
		return None;
	}

	let appearance = use_appearance();
	let messages = use_messages();
	let body = overview.organizations.iter().map(|organization| {
		let id = organization.id;
		let open = open.cloned().map(|open| {
			Button(messages.operator_open())
				.aria_label(messages.operator_open_label(&organization.name))
				.on_press(move || open(id))
				.class(appearance.class(Part::LinkButton))
		});

		row(
			organization.name.clone(),
			[messages.organization_role(&organization.role)],
			[messages.joined_on(&messages.date(organization.joined_at))],
			open,
		)
	});

	Some(section(
		messages.operator_organizations_title(),
		messages.operator_account_organizations_description(),
		body,
	))
}
