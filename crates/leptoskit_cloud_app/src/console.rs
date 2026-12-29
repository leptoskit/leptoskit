//! The console's state: made once when the app starts, before the first
//! screen builds, and shared through context.
//!
//! Every query handle is made here, once, in the same order on the server and
//! in the browser, so the server's results stream to the page and hydration
//! picks them up. Each query's key follows the route (see [`Console::new`]
//! for the one that also waits on `whoami`): a screen never makes a handle of
//! its own while it builds.

pub mod pictures;
pub mod project;

use leptoskit::auth::ActiveOrganization;
use leptoskit::auth::AuthSummary;
use leptoskit::auth::ErrorResponse;
use leptoskit::auth::Organization;
use leptoskit::auth::ProviderInfo;
use leptoskit::auth::PublicSession;
use leptoskit::auth::SsoRoute;
use leptoskit::auth::StartProvider;
use leptoskit::auth::WalletSettings;
use leptoskit::auth::client::EmailCode;
use leptoskit::auth::client::PasskeyMode;
use leptoskit::auth::client::SignInStep;
use leptoskit::auth::client::WalletApp;
use leptoskit::db::Id;
use leptoskit::idp::DeviceDecision;
use leptoskit::idp::DeviceRequest;
use leptoskit::prelude::*;
use leptoskit::query::MutationHandle;
use leptoskit::query::QueryClient;
use leptoskit::query::QueryFilter;
use leptoskit::query::QueryHandle;
use leptoskit::query::QueryObserverOptions;
use leptoskit::query::use_mutation;
use leptoskit::query::use_query_with;
use leptoskit::reactive::GetValue as _;
use leptoskit::reactive::Owner;
use leptoskit::reactive::SetValue as _;
use leptoskit::reactive::StoredValue;
use leptoskit::reactive::WithValue as _;
use leptoskit::reactive::provide_context;
use leptoskit::reactive::use_context;
use leptoskit::rpc::FnError;
use leptoskit::rpc::client::Args;
use leptoskit::rpc::client::action_scope;
use leptoskit::rpc::client::mutation_scope;
use leptoskit::rpc::client::query_scope;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::account::CreateOrganization;
use leptoskit_cloud::account::JoinWaitlist;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::account::Organizations;
use leptoskit_cloud::account::RedeemCloudInvite;
use leptoskit_cloud::account::RenameOrganization;
use leptoskit_cloud::account::WaitlistPlace;
use leptoskit_cloud::account::WhoAmI;
use leptoskit_cloud::account::Whoami;
use leptoskit_cloud::billing::BillingLink;
use leptoskit_cloud::billing::Checkout;
use leptoskit_cloud::billing::PlanList;
use leptoskit_cloud::billing::Plans;
use leptoskit_cloud::billing::Portal;
use leptoskit_cloud::billing::SetSpendCap;
use leptoskit_cloud::billing::SpendCap;
use leptoskit_cloud::billing::Subscription;
use leptoskit_cloud::billing::SubscriptionSummary;
use leptoskit_cloud::billing::Usage;
use leptoskit_cloud::billing::UsageReport;
use leptoskit_cloud::deployments::EnvironmentStatus;
use leptoskit_cloud::operator::AdmitFromWaitlist;
use leptoskit_cloud::operator::CatalogueSettings;
use leptoskit_cloud::operator::CloudInviteSummary;
use leptoskit_cloud::operator::CloudInvites;
use leptoskit_cloud::operator::GrantPlan;
use leptoskit_cloud::operator::IssueCloudInvite;
use leptoskit_cloud::operator::IssuedCloudInvite;
use leptoskit_cloud::operator::OperatorCatalogue;
use leptoskit_cloud::operator::OrganizationLimitSummary;
use leptoskit_cloud::operator::OrganizationLimits;
use leptoskit_cloud::operator::PlanGrantSummary;
use leptoskit_cloud::operator::PlanGrants;
use leptoskit_cloud::operator::RevokeCloudInvite;
use leptoskit_cloud::operator::RevokePlanGrant;
use leptoskit_cloud::operator::SetOrganizationLimits;
use leptoskit_cloud::operator::SetPriceCatalogue;
use leptoskit_cloud::operator::Waitlist;
use leptoskit_cloud::operator::WaitlistEntrySummary;
use leptoskit_cloud::project_access::GivenAccess;
use leptoskit_cloud::project_access::OrganizationAccess;
use leptoskit_cloud::project_access::ProjectAccess;
use leptoskit_cloud::projects;
use leptoskit_cloud::projects::ProjectDetail;
use leptoskit_cloud::projects::ProjectSummary;
use leptoskit_cloud::projects::Projects;
use leptoskit_cloud::reviews::OpenReview;
use leptoskit_cloud::reviews::ReviewEntry;
use leptoskit_cloud::test_mcp::ConfigureTestMcp;
use leptoskit_cloud::test_mcp::TestMcpPolicy;
use leptoskit_cloud::test_mcp::TestMcpPolicyView;
use uuid::Uuid;

use self::project::ProjectSettings;
use crate::components::Connection;
use crate::components::Turned;
use crate::routes::Navigation;
use crate::routes::Route;

/// Something a screen waits for: loading, there, or failed with a sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Load<T> {
	/// Not here yet.
	Loading,
	/// Here.
	Ready(T),
	/// It failed: what went wrong, in the server's words.
	Failed(String),
}

impl<T: Clone + Send + Sync + 'static> Load<T> {
	/// A query's state.
	pub fn of<E>(handle: &QueryHandle<T, E>, describe: impl Fn(&E) -> String) -> Self
	where
		E: Clone + Send + Sync + 'static,
	{
		match (handle.data(), handle.error()) {
			(Some(data), _) => Self::Ready(data),
			(None, Some(error)) => Self::Failed(describe(&error)),
			(None, None) => Self::Loading,
		}
	}
}

/// What an environment's app answered about its own users, as the console's
/// operator summary call found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppAuth {
	/// The summary hasn't loaded.
	Loading,
	/// The app takes the cloud's calls, with its users in sum.
	Ready(AuthSummary),
	/// The live release doesn't take the cloud's calls yet: it needs `[auth]`
	/// in `leptoskit.toml` and `leptoskit`'s `auth-platform` feature. This is
	/// an optional setup, not an outage.
	OptionalSetup,
	/// A genuine failure, in the server's words, such as an authorization
	/// refusal or an app that didn't answer.
	Failed(String),
}

impl AppAuth {
	/// What the app's summary query says.
	#[must_use]
	pub fn of(handle: &QueryHandle<AuthSummary, ErrorResponse>) -> Self {
		Self::from_parts(handle.data(), handle.error())
	}

	/// [`Self::of`] from its two halves: a structured error first, so a
	/// failed refetch never hides behind the stale summary it still holds.
	fn from_parts(data: Option<AuthSummary>, error: Option<ErrorResponse>) -> Self {
		match (error, data) {
			(Some(error), _) if error.error == "platform_unavailable" => Self::OptionalSetup,
			(Some(error), _) => Self::Failed(error.message),
			(None, Some(summary)) => Self::Ready(summary),
			(None, None) => Self::Loading,
		}
	}
}

/// An operation's error as the server wrote it, `code: sentence`, for the
/// screens that turn a code they know into their own words. Never shown as
/// it is: [`rpc_problem`] is what a person reads.
#[must_use]
pub fn rpc_message(error: &FnError) -> String {
	match error {
		FnError::Network(_) => "network: unavailable".to_owned(),
		FnError::Invalid(message)
		| FnError::Server(message)
		| FnError::Decode(message)
		| FnError::Other(message)
		| FnError::Refused { message, .. } => message.clone(),
	}
}

/// The code an operation's error starts with, such as `slug_taken`, for a
/// screen that answers one code in its own words.
#[must_use]
pub fn rpc_code(error: &FnError) -> Option<String> {
	let message = rpc_message(error);
	let (code, _) = message.split_once(": ")?;
	(!code.is_empty()
		&& code
			.chars()
			.all(|letter| letter.is_ascii_lowercase() || letter == '_'))
	.then(|| code.to_owned())
}

/// What's wrong with a slug, as every slug field says it. The words stay
/// the same while the slug changes, so a field that says its problem as
/// it's typed doesn't repeat itself at every key.
#[must_use]
pub fn slug_problem(error: &leptoskit_cloud::slug::SlugError) -> String {
	use leptoskit_cloud::slug::Slug;
	use leptoskit_cloud::slug::SlugError;

	// What's wrong, and with what was typed.
	let (wrong, typed) = match error {
		SlugError::Length { slug, length } => (
			format!("A slug has 3 to 40 characters, and this has {length}"),
			slug,
		),
		SlugError::Start(slug) => ("A slug starts with a lower-case letter".to_owned(), slug),
		SlugError::End(slug) => (
			"A slug ends with a lower-case letter or a digit".to_owned(),
			slug,
		),
		// Every kind at once, as the command line names them, so one fix
		// isn't followed by another refusal: "capitals and a space".
		SlugError::Character { slug, .. } => (
			format!(
				"A slug is lower-case letters, digits and hyphens, and this has {}",
				error.characters().unwrap_or_default()
			),
			slug,
		),
		SlugError::DoubleHyphen(slug) => (
			"A slug has one hyphen between words, not two".to_owned(),
			slug,
		),
		SlugError::Reserved(slug) => (
			"That slug is one of the console's own addresses".to_owned(),
			slug,
		),
		SlugError::NoLetters(_) => {
			return "Choose a slug: 3 to 40 lower-case letters, digits and hyphens.".to_owned();
		}
	};

	// The nearest slug that keeps the rules, where there is one.
	match Slug::suggest(typed)
		.ok()
		.filter(|suggestion| suggestion.as_str() != typed)
	{
		Some(suggestion) => format!("{wrong}: try `{}`.", suggestion.as_str()),
		None => format!("{wrong}; choose another."),
	}
}

/// Says a slug someone chose is taken, as every form with a slug says it,
/// the slug on a chip as a field's problem sets code
/// (`components::problem_words`).
#[must_use]
pub fn slug_taken(slug: &str) -> String {
	format!("`{slug}` is taken; choose another.")
}

/// What can't be reached, in the words every screen uses.
pub const UNREACHABLE: &str =
	"LeptosKit Cloud can't be reached. Check your connection, then try again.";

/// An operation's error as the console says it: one plain sentence, with no
/// error code, no backticks, a capital and a full stop. A network failure
/// and an ended session get the console's own words.
#[must_use]
pub fn rpc_problem(error: &FnError) -> String {
	rpc_problem_as(error, plain_sentence)
}

/// [`rpc_problem`] for a form's refusal, drawn by
/// `components::problem_words`: the server's code stays on chips
/// (`` `acme` is taken``), as every field's problem sets it.
#[must_use]
pub fn rpc_refusal(error: &FnError) -> String {
	rpc_problem_as(error, chipped_sentence)
}

fn rpc_problem_as(error: &FnError, said: fn(&str) -> String) -> String {
	if let FnError::Network(_) = error {
		return UNREACHABLE.to_owned();
	}

	let message = rpc_message(error);

	let (code, sentence) = match message.split_once(": ") {
		Some((code, sentence))
			if !code.is_empty()
				&& code
					.chars()
					.all(|letter| letter.is_ascii_lowercase() || letter == '_') =>
		{
			(Some(code), sentence)
		}
		_ => (None, message.as_str()),
	};

	match code {
		Some("sign_in_required" | "session_expired") => {
			"Your session has ended. Sign in again to carry on.".to_owned()
		}
		_ => said(sentence),
	}
}

/// `sentence` with each plan the server names by its id ("the `hobby`
/// plan") named as Billing names it ("the Hobby plan").
fn plans_named(sentence: &str) -> String {
	// The server names a plan by its id ("the `hobby` plan"); the console
	// says its name, as Billing and the plan chip do.
	let mut named = String::with_capacity(sentence.len());
	let mut rest = sentence;

	while let Some(start) = rest.find("the `") {
		let after = &rest[start + 5..];

		match after.find("` plan") {
			Some(end) if !after[..end].contains([' ', '`']) => {
				let mut id = after[..end].chars();
				named.push_str(&rest[..start]);
				named.push_str("the ");
				named.extend(id.next().into_iter().flat_map(char::to_uppercase));
				named.extend(id);
				rest = &after[end + 1..];
			}

			_ => {
				named.push_str(&rest[..start + 5]);
				rest = after;
			}
		}
	}

	named.push_str(rest);
	named
}

/// The server's sentence as the console says it: plans by name, no
/// backticks, a capital and a full stop.
#[must_use]
pub fn plain_sentence(sentence: &str) -> String {
	finished(&plans_named(sentence).replace('`', ""))
}

/// [`plain_sentence`] with its code kept in backticks, for words a
/// problem sets on chips: a capital only where the sentence starts with a
/// word, not a chip.
#[must_use]
pub fn chipped_sentence(sentence: &str) -> String {
	finished(&plans_named(sentence))
}

/// `sentence` with a capital first (a chip first stays as it is) and one
/// full stop last.
fn finished(sentence: &str) -> String {
	let sentence = sentence.trim().trim_end_matches('.');
	let mut letters = sentence.chars();
	let first = letters
		.next()
		.map(|first| first.to_uppercase().chain(letters).collect::<String>())
		.unwrap_or_default();

	if first.ends_with(['?', '!']) {
		first
	} else {
		format!("{first}.")
	}
}

/// A sign-in error as the console says it.
#[must_use]
pub fn auth_problem(error: &ErrorResponse) -> String {
	error.message.clone()
}

/// Where someone is: signed in, out, or not known yet.
#[derive(Clone, Debug, PartialEq)]
pub enum Who {
	/// The session hasn't loaded.
	Checking,
	/// No one is signed in.
	SignedOut,
	/// Someone is.
	SignedIn(PublicSession),
	/// The session couldn't be read.
	Unknown(String),
}

/// The sign-in sheets' state.
#[derive(Clone, Copy)]
pub struct SignInFlow {
	/// The address, as typed.
	pub email: RwSignal<String>,
	/// The emailed code, as typed.
	pub code: RwSignal<String>,
	/// The authenticator app's code, after the emailed code asked for one.
	pub factor_code: RwSignal<String>,
	/// The address the last code went to.
	pub sent_to: RwSignal<Option<String>>,
	/// Whether the last code to `sent_to` was another one, sent from the
	/// code sheet, rather than the first.
	pub resent: RwSignal<bool>,
	/// Whether the account asked for a second step.
	pub second_step: RwSignal<bool>,
	/// What's wrong with what was typed, found before anything is sent.
	pub problem: RwSignal<Option<String>>,
	/// The same, for the emailed code.
	pub code_problem: RwSignal<Option<String>>,
	/// Seconds until another code can be sent.
	pub resend_in: RwSignal<u32>,
	/// What a press of "Send a new code" during the wait says, for a
	/// moment: how long is left, then that the wait is over.
	pub wait_note: RwSignal<Option<String>>,
	/// Whether "Send a new code" was pressed during this wait, so its end
	/// is said.
	pub wait_pressed: RwSignal<bool>,
	/// The provider being opened, by ID.
	pub opening: RwSignal<Option<String>>,
	/// Emailing a code.
	pub send: MutationHandle<String, (), ErrorResponse>,
	/// Checking the emailed code.
	pub verify: MutationHandle<EmailCode, SignInStep, ErrorResponse>,
	/// Checking the second step's code.
	pub finish: MutationHandle<String, PublicSession, ErrorResponse>,
	/// Going to GitHub or Google.
	pub provider: MutationHandle<StartProvider, (), ErrorResponse>,
	/// Signing in with a passkey.
	pub passkey: MutationHandle<PasskeyMode, PublicSession, ErrorResponse>,
	/// Signing in with a Solana wallet.
	pub wallet: MutationHandle<String, SignInStep, ErrorResponse>,
	/// Asking whether the address signs in with its organisation's single
	/// sign-on.
	pub sso: MutationHandle<String, Option<SsoRoute>, ErrorResponse>,
	/// The single sign-on the address signs in with, once asked.
	pub sso_route: RwSignal<Option<SsoRoute>>,
}

/// The device sheet's state.
#[derive(Clone, Copy)]
pub struct DeviceFlow {
	/// The code, as typed when the link didn't carry one.
	pub typed: RwSignal<String>,
	/// Whether Continue was pressed with no code typed.
	pub empty: RwSignal<bool>,
	/// The terminal waiting for the code in the address.
	pub request: QueryHandle<DeviceRequest, ErrorResponse>,
	/// The answer.
	pub decide: MutationHandle<DeviceDecision, (), ErrorResponse>,
	/// Asks the person to confirm it's them, when the terminal wants a
	/// recent sign-in, as `lk cloud login --fresh` does.
	pub confirm: leptoskit::auth_ui::ConfirmItsYou,
}

/// The invite redemption sheet's state.
#[derive(Clone, Copy)]
pub struct InviteFlow {
	/// The invite code, as typed.
	pub code: RwSignal<String>,
	/// What's wrong with what was typed, found before anything is sent.
	pub problem: RwSignal<Option<String>>,
	/// Redeeming the invite code.
	pub redeem: MutationHandle<RedeemCloudInvite, OrganizationSummary, FnError>,
	/// Joining the waitlist, or, for someone on it already, asking when they
	/// joined: joining again changes nothing and answers the same place.
	pub join: MutationHandle<JoinWaitlist, WaitlistPlace, FnError>,
	/// Whether the page has asked when a waiting person joined, so it asks
	/// once.
	pub asked_place: RwSignal<bool>,
}

/// The organisations page's form.
#[derive(Clone, Copy)]
pub struct NewOrganization {
	/// Whether the form is open.
	pub open: RwSignal<bool>,
	/// The name, as typed.
	pub name: RwSignal<String>,
	/// The slug, as typed, or `None` while it follows the name.
	pub slug: RwSignal<Option<String>>,
	/// Making it.
	pub create: MutationHandle<CreateOrganization, OrganizationSummary, FnError>,
	/// Whether Create was pressed with something missing, so the form says
	/// what.
	pub tried: RwSignal<bool>,
	/// The sentence saying the limit is reached, which a refused press's
	/// "How to make room ↑" takes focus to.
	pub full_focus: FocusRequest,
	/// Brings the buttons back into view once a refusal over them has
	/// pushed them down, on a phone past the bottom of the screen.
	pub refused: Reveal,
	/// Create, which a refusal moves focus to from a field, so a phone's
	/// keyboard goes and the refusal can be seen.
	pub create_focus: FocusRequest,
	/// Whether focus was sent to the warning at the limit, so it shows the
	/// ring where it lands (a tap shows no `:focus-visible`), and only
	/// then.
	pub landed: RwSignal<bool>,
}

/// The new project page's form.
#[derive(Clone, Copy)]
pub struct NewProject {
	/// The name, as typed.
	pub name: RwSignal<String>,
	/// The slug, as typed, or `None` while it follows the name.
	pub slug: RwSignal<Option<String>>,
	/// Making it.
	pub create: MutationHandle<projects::CreateProject, projects::CreatedProject, FnError>,
	/// Whether Create was pressed with something missing, so the form says
	/// what.
	pub tried: RwSignal<bool>,
	/// The sentence saying the plan's limit is reached, which a refused
	/// press's "How to make room ↑" takes focus to.
	pub full_focus: FocusRequest,
	/// Brings Create back into view once a refusal over it has pushed it
	/// down, on a phone past the bottom of the screen.
	pub refused: Reveal,
	/// Create, which a refusal moves focus to from a field, so a phone's
	/// keyboard goes and the refusal can be seen.
	pub create_focus: FocusRequest,
	/// Whether focus was sent to the warning at the limit, so it shows the
	/// ring where it lands (a tap shows no `:focus-visible`), and only
	/// then.
	pub landed: RwSignal<bool>,
	/// The empty project's form, which "Start with an empty project ↓"
	/// takes focus to at the limit, rather than into a field whose Create
	/// would be refused.
	pub form_focus: FocusRequest,
	/// Whether that jump sent focus to the form, so it shows the ring
	/// where it lands, as the warning does, and only then.
	pub form_landed: RwSignal<bool>,
}

impl NewProject {
	fn new() -> Self {
		Self {
			name: RwSignal::new(String::new()),
			slug: RwSignal::new(None),
			tried: RwSignal::new(false),
			form_focus: FocusRequest::new(),
			form_landed: RwSignal::new(false),
			full_focus: FocusRequest::new(),
			refused: Reveal::new(),
			create_focus: FocusRequest::new(),
			landed: RwSignal::new(false),
			create: use_mutation(
				mutation_scope::<projects::CreateProject>().with_on_success_async(
					|args| async move {
						args.client
							.invalidate_scope(&query_scope::<Projects>())
							.await;
					},
				),
			),
		}
	}
}

/// The account page's username field.
#[derive(Clone, Copy)]
pub struct UsernameState {
	/// Whether the field is open.
	pub editing: RwSignal<bool>,
	/// The username, as typed.
	pub typed: RwSignal<String>,
	/// The server's refusal of the last save, as the field says it.
	pub problem: RwSignal<Option<String>>,
	/// A refusal of the last save that isn't about the name (a deployment
	/// under way, a server that couldn't be reached), as the form says it
	/// after its buttons.
	pub refused: RwSignal<Option<String>>,
	/// Brings that refusal into view as it comes, since on a short phone
	/// it can arrive below the screen's edge.
	pub reveal: Reveal,
	/// Save, where such a refusal puts focus: after Enter in the field a
	/// phone's keyboard would hide the refusal, and Save tries again.
	pub save_focus: FocusRequest,
	/// Whether the last save went through, which a status says once.
	pub saved: RwSignal<bool>,
	/// Renaming the person's own organisation.
	pub rename: MutationHandle<RenameOrganization, OrganizationSummary, FnError>,
}

/// The account page's one action of its own: the drop-in panel keeps the
/// rest.
#[derive(Clone, Copy)]
pub struct AccountState {
	/// Signing out of this device.
	pub sign_out: MutationHandle<(), (), ErrorResponse>,
}

/// The organisation settings page: the drop-in organization page shows the
/// organisation the session works in, so the page has the session work in
/// the one in the address first.
#[derive(Clone, Copy)]
pub struct OrganizationSettings {
	/// The organisation the session works in, asked on
	/// `/<org>/settings/organization` once the page is live.
	pub active: QueryHandle<Option<ActiveOrganization>, ErrorResponse>,
	/// Having the session work in another organisation.
	pub choose: MutationHandle<Option<Id<Organization>>, Option<ActiveOrganization>, ErrorResponse>,
	/// The organisation the page last asked to work in, so it asks once.
	pub asked: RwSignal<Option<Uuid>>,
}

impl OrganizationSettings {
	fn new(navigation: &Navigation, mounted: RwSignal<bool>) -> Self {
		let navigation = navigation.clone();
		Self {
			active: use_query_with(
				leptoskit::auth::client::active_organization(),
				move || {
					(matches!(navigation.current(), Route::OrgSettings(_)) && mounted.get())
						.then_some(())
				},
				QueryObserverOptions::default(),
			),
			choose: use_mutation(leptoskit::auth::client::choose_organization()),
			asked: RwSignal::new(None),
		}
	}
}

/// The billing page's reads and actions.
#[derive(Clone, Copy)]
pub struct BillingState {
	/// The plan and the subscription that pays for it.
	pub subscription: QueryHandle<SubscriptionSummary, FnError>,
	/// The plans and prices this cloud offers.
	pub plans: QueryHandle<PlanList, FnError>,
	/// This month's usage, priced.
	pub usage: QueryHandle<UsageReport, FnError>,
	/// The organisation the typed cap, the last action and its link
	/// belong to: the page shows them only on that organisation's billing,
	/// so a checkout made for one is never offered on another.
	pub owner: RwSignal<Option<String>>,
	/// The spend cap, as typed, in the currency's major unit.
	pub cap: RwSignal<String>,
	/// Whether "Set cap" was pressed with nothing typed, so the field
	/// says what it needs.
	pub cap_tried: RwSignal<bool>,
	/// Setting the spend cap.
	pub set_cap: MutationHandle<SetSpendCap, SpendCap, FnError>,
	/// Asking the payment provider for a checkout page.
	pub checkout: MutationHandle<Checkout, BillingLink, FnError>,
	/// Asking the payment provider for its portal.
	pub portal: MutationHandle<Portal, BillingLink, FnError>,
	/// The chosen browser wallet name when multiple Solana wallets exist.
	pub solana_wallet: RwSignal<Option<String>>,
	/// Moves keyboard focus to the wallet the arrow keys chose.
	pub solana_wallet_focus: FocusRequest,
	/// Whether a 1-click browser-wallet Solana billing action is running.
	pub solana_busy: RwSignal<bool>,
	/// Live step status while a Solana wallet transaction runs.
	pub solana_status: RwSignal<Option<String>>,
	/// Polite completion notice after a Solana wallet transaction finishes.
	pub solana_done: RwSignal<Option<String>>,
	/// Error from the last Solana wallet transaction attempt.
	pub solana_problem: RwSignal<Option<String>>,
}

impl BillingState {
	/// The billing page's reads, asked on `/<org>/settings/billing` only,
	/// in this order. Welcome and an organisation's page ask for the
	/// subscription too, once the page is live, to say when a trial ends.
	fn new(
		navigation: &Navigation,
		mounted: RwSignal<bool>,
		whoami: QueryHandle<WhoAmI, FnError>,
	) -> Self {
		let organization = {
			let navigation = navigation.clone();
			move || match navigation.current() {
				Route::OrgBilling(route) => Some(route.org),
				_ => None,
			}
		};

		Self {
			subscription: use_query_with(
				query_scope::<Subscription>(),
				{
					let organization = organization.clone();
					let navigation = navigation.clone();
					move || {
						// The first-run pages say when a trial ends: Welcome for
						// the person's own organisation, and an organisation's
						// page for someone who may see its bill.
						let organization = match navigation.current() {
							Route::Welcome if mounted.get() => whoami.with_data(|me| {
								first_organization(me).map(|organization| organization.slug.clone())
							})?,
							Route::Org(route) if mounted.get() => whoami.with_data(|me| {
								me.organizations
									.iter()
									.find(|organization| {
										organization.slug == route.org
											&& organization.role.allows(Permission::ViewBilling)
									})
									.map(|organization| organization.slug.clone())
							})?,

							_ => organization(),
						};

						organization.map(|organization| Args::new(Subscription { organization }))
					}
				},
				QueryObserverOptions::default(),
			),
			// The plans are asked for on a project's pages too, where the
			// scale example keeps within the organisation's plan.
			plans: use_query_with(
				query_scope::<Plans>(),
				{
					let navigation = navigation.clone();
					// And on the first-run pages, which say what the plan
					// includes, New project, which says when the plan has no
					// room for one, and an environment's App users and App orgs,
					// which name why the cloud stopped it as its overview does.
					move || match navigation.current() {
						Route::OrgBilling(_)
						| Route::OrgProject(_)
						| Route::OrgProjectEnv(_)
						| Route::EnvUsers(_)
						| Route::EnvUser(_)
						| Route::EnvOrganizations(_)
						| Route::EnvOrganization(_)
						| Route::Org(_)
						| Route::OrgNew(_)
						| Route::Welcome => Some(Args::new(Plans {})),
						_ => None,
					}
				},
				QueryObserverOptions::default(),
			),
			usage: use_query_with(
				query_scope::<Usage>(),
				move || {
					organization().map(|organization| {
						Args::new(Usage {
							organization,
							period: None,
						})
					})
				},
				QueryObserverOptions::default(),
			),
			owner: RwSignal::new(None),
			cap: RwSignal::new(String::new()),
			cap_tried: RwSignal::new(false),
			set_cap: use_mutation(mutation_scope::<SetSpendCap>().with_on_success_async(
				|args| async move {
					args.client.invalidate_scope(&query_scope::<Usage>()).await;
				},
			)),
			checkout: use_mutation(action_scope::<Checkout>()),
			portal: use_mutation(action_scope::<Portal>()),
			solana_wallet: RwSignal::new(None),
			solana_wallet_focus: FocusRequest::new(),
			solana_busy: RwSignal::new(false),
			solana_status: RwSignal::new(None),
			solana_done: RwSignal::new(None),
			solana_problem: RwSignal::new(None),
		}
	}
}

/// Where the operator page's Refresh is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refresh {
	/// Not pressed lately.
	Idle,
	/// Fetching the lists again.
	Fetching,
	/// Done: the lists are fresh.
	Done,
	/// Done, but a list didn't load; its card says why.
	Failed,
}

/// The operator screen's reads, forms and actions (`/operator`).
#[derive(Clone, Copy)]
pub struct OperatorState {
	pub catalogue: QueryHandle<CatalogueSettings, FnError>,
	pub catalogue_draft: RwSignal<Option<CatalogueSettings>>,
	pub editing_plan: RwSignal<Option<usize>>,
	pub save_catalogue: MutationHandle<SetPriceCatalogue, CatalogueSettings, FnError>,
	pub limit_slug: RwSignal<String>,
	pub lookup: RwSignal<Option<String>>,
	pub limits: QueryHandle<OrganizationLimitSummary, FnError>,
	pub limit_draft: RwSignal<Option<LimitDraft>>,
	pub save_limits: MutationHandle<SetOrganizationLimits, OrganizationLimitSummary, FnError>,
	/// Every cloud invite, newest first.
	pub invites: QueryHandle<Vec<CloudInviteSummary>, FnError>,
	/// Everyone on the waitlist, oldest first.
	pub waitlist: QueryHandle<Vec<WaitlistEntrySummary>, FnError>,
	/// The live plan grants, the soonest to end first.
	pub grants: QueryHandle<Vec<PlanGrantSummary>, FnError>,
	/// The catalogue's plans, to choose one from.
	pub plans: QueryHandle<PlanList, FnError>,
	/// The invite form, as typed.
	pub invite_form: RwSignal<InviteForm>,
	/// What's wrong with the invite form, or why issuing failed.
	pub invite_problem: RwSignal<Option<FormProblem>>,
	/// Issuing an invite.
	pub issue: MutationHandle<IssueCloudInvite, IssuedCloudInvite, FnError>,
	/// The invite just issued, with its code, until it's put away.
	pub issued: RwSignal<Option<IssuedCloudInvite>>,
	/// Moves keyboard focus to the new code's copy button as it appears.
	pub issued_focus: FocusRequest,
	/// Revoking an invite.
	pub revoke_invite: MutationHandle<RevokeCloudInvite, CloudInviteSummary, FnError>,
	/// What the invites card last did.
	pub invite_notice: RwSignal<Option<String>>,
	/// Letting someone in from the waitlist.
	pub admit: MutationHandle<AdmitFromWaitlist, WaitlistEntrySummary, FnError>,
	/// What the waitlist card last did.
	pub waitlist_notice: RwSignal<Option<String>>,
	/// The grant form, as typed.
	pub grant_form: RwSignal<GrantForm>,
	/// What's wrong with the grant form, or why granting failed.
	pub grant_problem: RwSignal<Option<FormProblem>>,
	/// Granting a plan.
	pub grant: MutationHandle<GrantPlan, PlanGrantSummary, FnError>,
	/// Taking a grant away.
	pub revoke_grant: MutationHandle<RevokePlanGrant, PlanGrantSummary, FnError>,
	/// What the grants card last did.
	pub grant_notice: RwSignal<Option<String>>,
	/// After a grant from a page that sent someone here, the way back to
	/// it: its words and its address.
	pub grant_back: RwSignal<Option<(String, String)>>,
	/// Where Refresh is: not pressed, fetching, or done, which a screen
	/// reader hears.
	pub refresh: RwSignal<Refresh>,
	/// What a row is in the middle of: a question, or letting someone in.
	pub edit: RwSignal<OperatorEdit>,
	/// Why the last action in a row failed, said in that row.
	pub row_problem: RwSignal<Option<String>>,
	/// The control keyboard focus goes back to when a row's question or
	/// editor closes.
	pub back: RwSignal<Option<OperatorControl>>,
	/// Moves keyboard focus into a row when it opens, and back to `back`
	/// when it closes.
	pub row_focus: FocusRequest,
	/// The card whose heading takes focus once an action has removed the
	/// control that had it (an invite revoked, someone let in, a grant
	/// taken away), by its test id.
	pub landing: RwSignal<Option<&'static str>>,
	/// Moves keyboard focus, once, to that card's heading.
	pub card_focus: FocusRequest,
	/// Moves keyboard focus to the plan the arrow keys opened in the
	/// catalogue's editor.
	pub plan_focus: FocusRequest,
	/// Moves keyboard focus, once, back to "Issue invite" when the code
	/// shown once is put away.
	pub issue_focus: FocusRequest,
	/// Moves keyboard focus back to "Grant plan" when the grant is refused
	/// as a whole.
	pub grant_focus: FocusRequest,
	/// Where Next on each of the forms' fields goes: the field after it,
	/// in order, so Enter fills the form in rather than sending it early.
	pub fields: OperatorFields,
}

/// The operator forms' fields that Next moves focus to.
#[derive(Clone, Copy)]
pub struct OperatorFields {
	/// What the invite is for.
	pub invite_note: FocusRequest,
	/// The invite's email.
	pub invite_email: FocusRequest,
	/// The invite's uses.
	pub invite_uses: FocusRequest,
	/// The invite's days until it expires.
	pub invite_expires: FocusRequest,
	/// The invite's plan choice.
	pub invite_plan: FocusRequest,
	/// The days the invite's plan lasts.
	pub invite_days: FocusRequest,
	/// The organisation a plan is granted to.
	pub grant_organization: FocusRequest,
	/// The plan grant's plan choice.
	pub grant_plan: FocusRequest,
	/// The days the plan grant lasts.
	pub grant_days: FocusRequest,
	/// The plan grant's note.
	pub grant_note: FocusRequest,
}

/// Preserve the exact organisation and previous values being edited across refetches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitDraft {
	pub original: OrganizationLimitSummary,
	pub projects: String,
	pub organizations: String,
	pub domains: String,
	pub size: String,
	pub replicas: String,
	pub sleep: String,
}

/// The invite form, as typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteForm {
	/// What it's for.
	pub note: String,
	/// The only address that may redeem it, if any.
	pub email: String,
	/// How many times it may be used.
	pub uses: String,
	/// Days until it expires, if it does.
	pub expires: String,
	/// The plan it grants, if any.
	pub plan: Option<String>,
	/// Days the plan lasts, if not until it's taken away.
	pub plan_days: String,
}

impl Default for InviteForm {
	fn default() -> Self {
		Self {
			note: String::new(),
			email: String::new(),
			uses: "1".to_owned(),
			expires: String::new(),
			plan: None,
			plan_days: String::new(),
		}
	}
}

/// The grant form, as typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrantForm {
	/// The organisation's slug.
	pub organization: String,
	/// The plan.
	pub plan: Option<String>,
	/// Days it lasts, if not until it's taken away.
	pub days: String,
	/// What it's for.
	pub note: String,
	/// The page that sent someone here to grant it, when one did.
	pub from: Option<GrantFrom>,
}

/// A page that sends an operator to Operator's grant form for one
/// organisation: a stopped environment, or its Billing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrantFrom {
	/// The organisation's slug, as the form was filled with it.
	pub slug: String,
	/// Its name, which the link said.
	pub name: String,
	/// The plan it's on, which granting again changes nothing.
	pub plan: String,
	/// The way back: its words and its address.
	pub back: (String, String),
}

/// What's wrong with a form: the field it's about, when it's about one,
/// and the sentence. Without a field it goes under the form's button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormProblem {
	/// The field's name in its form, such as `note`.
	pub field: Option<&'static str>,
	/// What's wrong, in plain words.
	pub text: String,
}

/// What a row on the operator screen is in the middle of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OperatorEdit {
	/// Nothing.
	#[default]
	Idle,
	/// Asking before revoking this invite.
	RevokingInvite(Uuid),
	/// Choosing a plan before letting this waitlist entry in.
	Admitting {
		/// The entry.
		entry: Uuid,
		/// The plan chosen, if any.
		plan: Option<String>,
		/// Its days, as typed.
		days: String,
	},
	/// Asking before taking away this organisation's grant.
	RevokingGrant(String),
}

/// A control on the operator screen that keyboard focus can go back to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OperatorControl {
	/// An invite's bin.
	RevokeInvite(Uuid),
	/// A waitlist entry's "Let in".
	LetIn(Uuid),
	/// A grant's bin, by organisation.
	RevokeGrant(String),
}

impl OperatorState {
	/// The operator screen's reads: asked on `/operator` only, once the page
	/// is live and `whoami` says the person runs the cloud, so nobody else's
	/// browser ever calls them. They wait on `whoami`, so they're made after
	/// every query keyed by the route alone (see [`Console::new`]).
	#[expect(
		clippy::too_many_lines,
		reason = "every signal of the screen, in the order its type lists them"
	)]
	fn new(
		navigation: &Navigation,
		mounted: RwSignal<bool>,
		whoami: QueryHandle<WhoAmI, FnError>,
	) -> Self {
		let allowed = {
			let navigation = navigation.clone();
			move || {
				matches!(navigation.current(), Route::Operator)
					&& mounted.get()
					&& whoami.with_data(|me| me.operator) == Some(true)
			}
		};
		let lookup = RwSignal::new(None);
		Self {
			catalogue: use_query_with(
				query_scope::<OperatorCatalogue>(),
				{
					let allowed = allowed.clone();
					move || allowed().then(|| Args::new(OperatorCatalogue {}))
				},
				QueryObserverOptions::default(),
			),
			catalogue_draft: RwSignal::new(None),
			editing_plan: RwSignal::new(None),
			save_catalogue: use_mutation(
				mutation_scope::<SetPriceCatalogue>().with_on_success_async(|args| async move {
					drop(args.client.invalidate_scope(&query_scope::<Plans>()));
					drop(plans_changed(&args.client));
					args.client
						.invalidate_scope(&query_scope::<OperatorCatalogue>())
						.await;
				}),
			),
			limit_slug: RwSignal::new(String::new()),
			lookup,
			limits: use_query_with(
				query_scope::<OrganizationLimits>(),
				{
					let allowed = allowed.clone();
					move || {
						if allowed() {
							lookup
								.get()
								.map(|organization| Args::new(OrganizationLimits { organization }))
						} else {
							None
						}
					}
				},
				QueryObserverOptions::default(),
			),
			limit_draft: RwSignal::new(None),
			save_limits: use_mutation(
				mutation_scope::<SetOrganizationLimits>().with_on_success_async(
					|args| async move {
						args.client
							.invalidate_scope(&query_scope::<OrganizationLimits>())
							.await;
					},
				),
			),
			invites: use_query_with(
				query_scope::<CloudInvites>(),
				{
					let allowed = allowed.clone();
					move || allowed().then(|| Args::new(CloudInvites {}))
				},
				QueryObserverOptions::default(),
			),
			waitlist: use_query_with(
				query_scope::<Waitlist>(),
				{
					let allowed = allowed.clone();
					move || allowed().then(|| Args::new(Waitlist {}))
				},
				QueryObserverOptions::default(),
			),
			grants: use_query_with(
				query_scope::<PlanGrants>(),
				{
					let allowed = allowed.clone();
					move || allowed().then(|| Args::new(PlanGrants {}))
				},
				QueryObserverOptions::default(),
			),
			plans: use_query_with(
				query_scope::<Plans>(),
				move || allowed().then(|| Args::new(Plans {})),
				QueryObserverOptions::default(),
			),
			invite_form: RwSignal::new(InviteForm::default()),
			invite_problem: RwSignal::new(None),
			issue: use_mutation(action_scope::<IssueCloudInvite>().with_on_success_async(
				|args| async move {
					args.client
						.invalidate_scope(&query_scope::<CloudInvites>())
						.await;
				},
			)),
			issued: RwSignal::new(None),
			issued_focus: FocusRequest::new(),
			revoke_invite: use_mutation(
				mutation_scope::<RevokeCloudInvite>().with_on_success_async(|args| async move {
					args.client
						.invalidate_scope(&query_scope::<CloudInvites>())
						.await;
				}),
			),
			invite_notice: RwSignal::new(None),
			refresh: RwSignal::new(Refresh::Idle),
			admit: use_mutation(mutation_scope::<AdmitFromWaitlist>().with_on_success_async(
				|args| {
					let waitlist = args.client.invalidate_scope(&query_scope::<Waitlist>());
					let grants = plans_changed(&args.client);
					async move {
						waitlist.await;
						grants.await;
					}
				},
			)),
			waitlist_notice: RwSignal::new(None),
			grant_form: RwSignal::new(GrantForm::default()),
			grant_problem: RwSignal::new(None),
			grant: use_mutation(
				mutation_scope::<GrantPlan>()
					.with_on_success_async(|args| plans_changed(&args.client)),
			),
			revoke_grant: use_mutation(
				mutation_scope::<RevokePlanGrant>()
					.with_on_success_async(|args| plans_changed(&args.client)),
			),
			grant_notice: RwSignal::new(None),
			grant_back: RwSignal::new(None),
			edit: RwSignal::new(OperatorEdit::Idle),
			row_problem: RwSignal::new(None),
			back: RwSignal::new(None),
			row_focus: FocusRequest::new(),
			landing: RwSignal::new(None),
			card_focus: FocusRequest::new(),
			plan_focus: FocusRequest::new(),
			issue_focus: FocusRequest::new(),
			grant_focus: FocusRequest::new(),
			fields: OperatorFields {
				invite_note: FocusRequest::new(),
				invite_email: FocusRequest::new(),
				invite_uses: FocusRequest::new(),
				invite_expires: FocusRequest::new(),
				invite_plan: FocusRequest::new(),
				invite_days: FocusRequest::new(),
				grant_organization: FocusRequest::new(),
				grant_plan: FocusRequest::new(),
				grant_days: FocusRequest::new(),
				grant_note: FocusRequest::new(),
			},
		}
	}
}

/// What granting a plan, taking one away or letting someone in on one
/// changes, asked again. The organisation may be the operator's own, so
/// besides the grants the operator screen lists, the person and their
/// organisations (whose plans the top bar and the rail show) and every
/// organisation's billing are asked for again, without waiting. The returned
/// future finishes when the grants are back, so the button stays busy until
/// then.
pub fn plans_changed(client: &QueryClient) -> impl Future<Output = ()> + Send + use<> {
	drop(client.invalidate_scope(&query_scope::<OrganizationLimits>()));
	drop(client.invalidate_scope(&query_scope::<Whoami>()));
	drop(client.invalidate_scope(&query_scope::<Organizations>()));
	drop(client.invalidate_scope(&query_scope::<Subscription>()));
	drop(client.invalidate_scope(&query_scope::<Usage>()));

	client
		.invalidate_scope(&query_scope::<PlanGrants>())
		.into_future()
}

/// The project and the environment in the address, for their pages: both
/// keyed by the route alone.
fn place(
	navigation: &Navigation,
) -> (
	QueryHandle<ProjectDetail, FnError>,
	QueryHandle<EnvironmentStatus, FnError>,
) {
	let project = use_query_with(
		query_scope::<projects::Project>(),
		{
			let navigation = navigation.clone();
			move || {
				project_in(&navigation.current()).map(|(organization, slug)| {
					Args::new(projects::Project {
						organization: organization.to_owned(),
						slug: slug.to_owned(),
					})
				})
			}
		},
		QueryObserverOptions::default(),
	);
	let environment = use_query_with(
		query_scope::<projects::EnvironmentStatus>(),
		{
			let navigation = navigation.clone();
			move || {
				environment_in(&navigation.current()).map(|(organization, project, environment)| {
					Args::new(projects::EnvironmentStatus {
						organization: organization.to_owned(),
						project: project.to_owned(),
						environment: environment.to_owned(),
					})
				})
			}
		},
		QueryObserverOptions::default(),
	);

	(project, environment)
}

/// The roles given on single projects, for the organisation settings: asked
/// on `/<org>/settings/organization` once the page is live, and only for
/// those who manage the organisation's members.
fn given(
	navigation: &Navigation,
	mounted: RwSignal<bool>,
	whoami: QueryHandle<WhoAmI, FnError>,
) -> QueryHandle<Vec<GivenAccess>, FnError> {
	let navigation = navigation.clone();

	use_query_with(
		query_scope::<OrganizationAccess>(),
		move || {
			let Route::OrgSettings(route) = navigation.current() else {
				return None;
			};
			let manages = whoami.with_data(|me| {
				me.organizations.iter().any(|organization| {
					organization.slug == route.org
						&& organization.role.allows(Permission::ManageMembers)
				})
			});

			(mounted.get() && manages == Some(true)).then(|| {
				Args::new(OrganizationAccess {
					organization: route.org,
				})
			})
		},
		QueryObserverOptions::default(),
	)
}

/// The environment's app's users in sum, and whether its live release takes
/// the cloud's calls at all: asked on the overview and the app's own pages
/// once the page is live, for those whose role sees the app's users
/// (`view_users`), once the cluster says something has shipped, or an app
/// section's status failed so the section still asks the app directly.
fn app_summary(
	navigation: &Navigation,
	mounted: RwSignal<bool>,
	project: QueryHandle<ProjectDetail, FnError>,
	environment: QueryHandle<EnvironmentStatus, FnError>,
) -> QueryHandle<AuthSummary, ErrorResponse> {
	let navigation = navigation.clone();

	use_query_with(
		leptoskit::auth::client::operator_summary(),
		move || {
			let route = navigation.current();
			let (organization, project_slug, environment_name) = environment_in(&route)?;
			let sees_users = project.with_data(|detail| {
				detail.project.slug == project_slug
					&& detail.project.role.allows(Permission::ViewUsers)
			});
			let shipped = environment.with_data(|status| {
				status.environment == environment_name
					&& crate::screens::environment::answers(status)
			});
			// The overview hides the card when the status didn't load; an app
			// section still asks the app itself, as its frame says.
			let asks_after_status_error =
				!matches!(&route, Route::OrgProjectEnv(_)) && environment.is_error();
			let ask = shipped == Some(true) || asks_after_status_error;

			(mounted.get() && sees_users == Some(true) && ask).then(|| {
				leptoskit_cloud::users::operator_routes(
					organization,
					project_slug,
					environment_name,
				)
			})
		},
		QueryObserverOptions::default(),
	)
}

/// The environment overview's Test & Seeding MCP policy read and controls.
#[derive(Clone, Copy)]
pub struct TestMcpState {
	/// Current policy for the environment on screen, loaded once the page is live.
	pub policy: QueryHandle<TestMcpPolicyView, FnError>,
	/// Updates the environment's Test & Seeding MCP mode or triggers disable & cleanup.
	pub configure: MutationHandle<ConfigureTestMcp, TestMcpPolicyView, FnError>,
	/// Audit reason typed for production break-glass windows or canary mode.
	pub reason: RwSignal<String>,
	/// Last server refusal for the Test & Seeding MCP card.
	pub problem: RwSignal<Option<String>>,
	/// Polite status notice after a successful policy update.
	pub notice: RwSignal<Option<String>>,
}

impl TestMcpState {
	fn new(navigation: &Navigation, mounted: RwSignal<bool>) -> Self {
		let navigation = navigation.clone();
		Self {
			policy: use_query_with(
				query_scope::<TestMcpPolicy>(),
				move || {
					let Route::OrgProjectEnv(route) = navigation.current() else {
						return None;
					};
					mounted.get().then(|| {
						Args::new(TestMcpPolicy {
							organization: route.org,
							project: route.project,
							environment: route.env,
						})
					})
				},
				QueryObserverOptions::default(),
			),
			configure: use_mutation(action_scope::<ConfigureTestMcp>().with_on_success_async(
				|args| async move {
					args.client
						.invalidate_scope(&query_scope::<TestMcpPolicy>())
						.await;
				},
			)),
			reason: RwSignal::new(String::new()),
			problem: RwSignal::new(None),
			notice: RwSignal::new(None),
		}
	}
}

impl SignInFlow {
	fn new() -> Self {
		Self {
			email: RwSignal::new(String::new()),
			code: RwSignal::new(String::new()),
			factor_code: RwSignal::new(String::new()),
			sent_to: RwSignal::new(None),
			resent: RwSignal::new(false),
			second_step: RwSignal::new(false),
			problem: RwSignal::new(None),
			code_problem: RwSignal::new(None),
			resend_in: RwSignal::new(0),
			wait_note: RwSignal::new(None),
			wait_pressed: RwSignal::new(false),
			opening: RwSignal::new(None),
			send: use_mutation(leptoskit::auth::client::send_code()),
			verify: use_mutation(leptoskit::auth::client::verify_code()),
			finish: use_mutation(leptoskit::auth::client::complete_sign_in()),
			provider: use_mutation(leptoskit::auth::client::sign_in_with_provider()),
			passkey: use_mutation(leptoskit::auth::client::passkey_sign_in()),
			wallet: use_mutation(leptoskit::auth::client::wallet_sign_in()),
			sso: use_mutation(leptoskit::auth::client::sso_lookup()),
			sso_route: RwSignal::new(None),
		}
	}
}

impl DeviceFlow {
	/// The flow for the code in the address on `/device`, normalised as the
	/// server reads it.
	fn new(navigation: &Navigation) -> Self {
		let user_code = {
			let navigation = navigation.clone();
			move || match navigation.current() {
				Route::Device(route) => route
					.user_code
					.as_deref()
					.map(normalize_code)
					.filter(|code| !code.is_empty()),
				_ => None,
			}
		};

		Self {
			typed: RwSignal::new(String::new()),
			empty: RwSignal::new(false),
			request: use_query_with(
				leptoskit::idp::client::device_request()
					.with_ssr()
					.with_ssr_errors(),
				user_code,
				QueryObserverOptions::default(),
			),
			decide: use_mutation(leptoskit::idp::client::decide_device()),
			confirm: leptoskit::auth_ui::ConfirmItsYou::new(),
		}
	}
}

impl InviteFlow {
	fn new() -> Self {
		Self {
			code: RwSignal::new(String::new()),
			problem: RwSignal::new(None),
			redeem: use_mutation(mutation_scope::<RedeemCloudInvite>().with_on_success_async(
				|args| async move {
					args.client.invalidate_scope(&query_scope::<Whoami>()).await;
					args.client
						.invalidate_scope(&query_scope::<Organizations>())
						.await;
				},
			)),
			// Whoever joins is told so by `whoami` too (`waitlisted`), and
			// whoever turns out to be in already is let into the console.
			join: use_mutation(mutation_scope::<JoinWaitlist>().with_on_success_async(
				|args| async move {
					args.client.invalidate_scope(&query_scope::<Whoami>()).await;
				},
			)),
			asked_place: RwSignal::new(false),
		}
	}
}

impl NewOrganization {
	fn new() -> Self {
		Self {
			open: RwSignal::new(false),
			name: RwSignal::new(String::new()),
			slug: RwSignal::new(None),
			tried: RwSignal::new(false),
			full_focus: FocusRequest::new(),
			refused: Reveal::new(),
			create_focus: FocusRequest::new(),
			landed: RwSignal::new(false),
			create: use_mutation(
				mutation_scope::<CreateOrganization>().with_on_success_async(|args| async move {
					args.client.invalidate_scope(&query_scope::<Whoami>()).await;
					args.client
						.invalidate_scope(&query_scope::<Organizations>())
						.await;
				}),
			),
		}
	}
}

impl UsernameState {
	/// A save changes what the console holds as [`organization_renamed`]
	/// says.
	fn new(billing_owner: RwSignal<Option<String>>) -> Self {
		Self {
			editing: RwSignal::new(false),
			typed: RwSignal::new(String::new()),
			problem: RwSignal::new(None),
			refused: RwSignal::new(None),
			reveal: Reveal::new(),
			save_focus: FocusRequest::new(),
			saved: RwSignal::new(false),
			rename: use_mutation(mutation_scope::<RenameOrganization>().with_on_success(
				move |args| {
					organization_renamed(
						&args.client,
						&args.variables.organization,
						&args.data,
						billing_owner,
					);
				},
			)),
		}
	}
}

/// What a saved username changes in what the console holds: the renamed
/// organisation (`renamed`, formerly `old`) takes the old one's place in
/// `whoami` and the organisations at once, so the rail, its links and the
/// projects it asks for name the new slug, and a billing page's typed state
/// that belonged to the old slug moves with it (`billing_owner`). What the
/// console holds under the old slug (projects, a project and its
/// environment's status, and billing) is dropped, and any fetch of it
/// stopped, so no request names the old slug again. Then it asks again for
/// the person, their organisations and the projects, without waiting.
pub fn organization_renamed(
	client: &QueryClient,
	old: &str,
	renamed: &OrganizationSummary,
	billing_owner: RwSignal<Option<String>>,
) {
	let replace = |organizations: &mut Vec<OrganizationSummary>| {
		for organization in organizations.iter_mut() {
			if organization.id == renamed.id {
				organization.clone_from(renamed);
			}
		}
	};

	client.update_query_data(&query_scope::<Whoami>(), Args::new(Whoami {}), |me| {
		me.map(|mut me: WhoAmI| {
			replace(&mut me.organizations);
			me
		})
	});
	client.update_query_data(
		&query_scope::<Organizations>(),
		Args::new(Organizations {}),
		|organizations| {
			organizations.map(|mut organizations| {
				replace(&mut organizations);
				organizations
			})
		},
	);

	if billing_owner.get_untracked().as_deref() == Some(old) {
		billing_owner.set(Some(renamed.slug.clone()));
	}

	// Nothing may ask for the old slug again: the server answers it with
	// "not found", and a query still watched under it would be asked for, and
	// retried, before the screens move to the new one. So every query keyed
	// by it stops and is dropped first; whatever watched one moves to the
	// new slug's when it next looks.
	let forget = [
		QueryFilter::keys_where(&query_scope::<Projects>(), {
			let old = old.to_owned();
			move |args: &Args<Projects>| args.get().organization == old
		}),
		QueryFilter::keys_where(&query_scope::<projects::Project>(), {
			let old = old.to_owned();
			move |args: &Args<projects::Project>| args.get().organization == old
		}),
		QueryFilter::keys_where(&query_scope::<projects::EnvironmentStatus>(), {
			let old = old.to_owned();
			move |args: &Args<projects::EnvironmentStatus>| args.get().organization == old
		}),
		QueryFilter::keys_where(&query_scope::<ProjectAccess>(), {
			let old = old.to_owned();
			move |args: &Args<ProjectAccess>| args.get().organization == old
		}),
		QueryFilter::keys_where(&query_scope::<OrganizationAccess>(), {
			let old = old.to_owned();
			move |args: &Args<OrganizationAccess>| args.get().organization == old
		}),
		QueryFilter::keys_where(&query_scope::<Subscription>(), {
			let old = old.to_owned();
			move |args: &Args<Subscription>| args.get().organization == old
		}),
		QueryFilter::keys_where(&query_scope::<Usage>(), {
			let old = old.to_owned();
			move |args: &Args<Usage>| args.get().organization == old
		}),
	];

	for filter in forget {
		client.cancel_queries(filter.clone());
		client.remove_queries(filter);
	}

	drop(client.invalidate_scope(&query_scope::<Whoami>()));
	drop(client.invalidate_scope(&query_scope::<Organizations>()));
	drop(client.invalidate_scope(&query_scope::<Projects>()));
	drop(client.invalidate_scope(&query_scope::<projects::Project>()));
	drop(client.invalidate_scope(&query_scope::<projects::EnvironmentStatus>()));
}

impl AccountState {
	fn new() -> Self {
		Self {
			sign_out: use_mutation(leptoskit::auth::client::sign_out_mutation()),
		}
	}
}

/// Everything the console's screens read and change.
#[derive(Clone, Copy)]
pub struct Console {
	/// Who's signed in.
	pub session: QueryHandle<Option<PublicSession>, ErrorResponse>,
	/// The providers the server set up: GitHub and Google, when configured.
	pub providers: QueryHandle<Vec<ProviderInfo>, ErrorResponse>,
	/// Whether wallets may sign in here.
	pub wallet_settings: QueryHandle<WalletSettings, ErrorResponse>,
	/// The Solana wallets this browser offers, read once the page is live.
	pub wallet_apps: QueryHandle<Vec<WalletApp>, ErrorResponse>,
	pub transaction_wallet_apps: QueryHandle<Vec<WalletApp>, ErrorResponse>,
	/// The person, and their organisations.
	pub whoami: QueryHandle<WhoAmI, FnError>,
	/// The organisations, for `/organizations`.
	pub organizations: QueryHandle<Vec<OrganizationSummary>, FnError>,
	/// The projects of the organisation on screen.
	pub projects: QueryHandle<Vec<ProjectSummary>, FnError>,
	/// The project on screen, with its environments.
	pub project: QueryHandle<ProjectDetail, FnError>,
	/// What the environment on screen runs, as its cluster last said.
	pub environment: QueryHandle<EnvironmentStatus, FnError>,
	/// The project settings page.
	pub project_settings: ProjectSettings,
	/// The roles given on single projects of the organisation on screen, for
	/// its settings: asked for those who manage its members.
	pub given: QueryHandle<Vec<GivenAccess>, FnError>,
	/// The app's users in sum, for the environment's overview: asked
	/// through the cloud's operator routes once something has shipped, and
	/// only for those who see the app's users.
	pub app_summary: QueryHandle<AuthSummary, ErrorResponse>,
	/// The environment's Test & Seeding MCP policy and controls.
	pub test_mcp: TestMcpState,
	/// Changing logos and pictures, and the members' pictures.
	pub pictures: pictures::Pictures,
	/// The sign-in sheets.
	pub sign_in: SignInFlow,
	/// The device sheet.
	pub device: DeviceFlow,
	/// The invite redemption sheet.
	pub invite: InviteFlow,
	/// Getting in at a review someone shared.
	pub review: MutationHandle<OpenReview, ReviewEntry, FnError>,
	/// The organisations page's form.
	pub new_organization: NewOrganization,
	/// The new project page's form.
	pub new_project: NewProject,
	/// The account page.
	pub account: AccountState,
	/// The account page's username field.
	pub username: UsernameState,
	/// The billing page.
	pub billing: BillingState,
	/// The organisation settings page.
	pub settings: OrganizationSettings,
	/// The operator screen.
	pub operator: OperatorState,
	/// Which cards are turned over.
	pub turned: Turned,
	/// The control whose focus ring shows.
	pub focus: RwSignal<Option<String>>,
	/// The rail's project filter.
	pub filter: RwSignal<String>,
	/// Whether a text field has focus, so the console's keys leave it alone.
	pub typing: RwSignal<bool>,
	/// Moves keyboard focus, once, to the field a step leads to: the code
	/// field on arriving at "Check your email", the username field after
	/// "Edit username". Once there, focus stays where the person puts it.
	pub field_focus: FocusRequest,
	/// Moves keyboard focus, once, back to the control that opened what
	/// just closed: "New organisation" after Cancel, "Edit" after the
	/// username is saved or left.
	pub back_focus: FocusRequest,
	/// Moves keyboard focus, once, to a form's next field, as Enter does
	/// on a field that isn't the form's last.
	pub next_field: FocusRequest,
	/// Whether the page is live: what only the browser knows, such as its
	/// wallets, waits for it, so the server's page and the browser's first
	/// render agree. It starts false where there's a page to agree with (the
	/// server rendering one, the browser hydrating it, until `app::App`
	/// marks it live) and true where there's none, as in a test.
	pub mounted: RwSignal<bool>,
	/// The live connection, for the offline chip.
	pub connection: RwSignal<Connection>,
	/// What a copy button copied last, while that's recent.
	pub copied: RwSignal<Option<String>>,
	/// Whether a phone shows the "From your terminal" commands, which it
	/// folds away so the page's own content comes first.
	pub commands_shown: RwSignal<bool>,
	host: StoredValue<String>,
	navigation: StoredValue<Navigation>,
	/// The organisation the person last had on screen, which pages that
	/// belong to none (the account, the organisations list) keep showing.
	last_organization: StoredValue<Option<String>>,
}

impl Console {
	/// Makes the console's state in the current reactive owner, which holds
	/// the `QueryClient`, with the queries following `navigation`. `host` is
	/// where the console is, such as `cloud.leptoskit.dev`, for sentences
	/// that name an address.
	///
	/// The server's page hands each query's answer to the browser under a
	/// number, given in the order the queries start. The browser starts every
	/// query as it's made, since the answers are already in the page; the
	/// server starts a query whose key waits on another query's answer only
	/// once that answer arrives, and may finish the page before that query
	/// does. So every key here comes from the route alone, and the console
	/// is made after the page's `Suspense` has taken its own number
	/// (`app::App`). The exceptions wait on other answers: the projects of
	/// the person's own organisation and the operator screen's reads on
	/// `whoami`, and the app's users in sum on `whoami` and the environment's
	/// status. They're made last, and asked only once the page is live, so
	/// the server's page and the browser's first render both go without
	/// them. A query a signed-out visit starts fails quietly: the frame
	/// follows the session.
	#[expect(
		clippy::too_many_lines,
		reason = "registers every SSR and live Console query handle in one deterministic sequence"
	)]
	pub fn new(navigation: &Navigation, host: String) -> Self {
		let mounted = RwSignal::new(Owner::current_shared_context().is_none());
		let session = use_query_with(
			leptoskit::auth::client::session()
				.with_ssr()
				.with_ssr_errors(),
			|| (),
			QueryObserverOptions::default(),
		);
		let providers = use_query_with(
			leptoskit::auth::client::providers()
				.with_ssr()
				.with_ssr_errors(),
			|| (),
			QueryObserverOptions::default(),
		);
		let wallet_settings = use_query_with(
			leptoskit::auth::client::wallet_settings()
				.with_ssr()
				.with_ssr_errors(),
			|| (),
			QueryObserverOptions::default(),
		);
		// Only the browser knows its wallets; the server's page has none.
		let wallet_apps = use_query_with(
			leptoskit::auth::client::wallet_apps(),
			move || mounted.get().then_some(()),
			QueryObserverOptions::default(),
		);
		let transaction_wallet_apps = use_query_with(
			leptoskit::auth::client::transaction_wallet_apps(),
			move || mounted.get().then_some(()),
			QueryObserverOptions::default(),
		);
		let whoami = use_query_with(
			query_scope::<Whoami>(),
			{
				let navigation = navigation.clone();
				move || shows_an_account(&navigation.current()).then(|| Args::new(Whoami {}))
			},
			QueryObserverOptions::default(),
		);
		let organizations = use_query_with(
			query_scope::<Organizations>(),
			{
				let navigation = navigation.clone();
				move || {
					matches!(navigation.current(), Route::Organizations)
						.then(|| Args::new(Organizations {}))
				}
			},
			QueryObserverOptions::default(),
		);

		let (project, environment) = place(navigation);
		let project_settings = ProjectSettings::new(navigation);
		let device = DeviceFlow::new(navigation);
		let account = AccountState::new();
		let billing = BillingState::new(navigation, mounted, whoami);
		let settings = OrganizationSettings::new(navigation, mounted);
		let username = UsernameState::new(billing.owner);
		let sign_in = SignInFlow::new();
		let invite = InviteFlow::new();
		let review = use_mutation(mutation_scope::<OpenReview>());
		let new_organization = NewOrganization::new();
		let new_project = NewProject::new();
		// The organisation on screen: the one in the address, or the one
		// last on screen (else the person's own) everywhere else, for the
		// rail and the first-run pages. Away from an organisation's pages
		// this waits on `whoami`, so it's the last query made, and only the
		// live page asks (see above).
		let last_organization = StoredValue::new(None::<String>);
		let projects = use_query_with(
			query_scope::<Projects>(),
			{
				let navigation = navigation.clone();
				move || {
					let organization = match navigation.current() {
						Route::Org(route) => route.org,
						Route::OrgNew(route) => route.org,
						Route::OrgBilling(route) => route.org,
						Route::OrgSettings(route) => route.org,
						Route::OrgProject(route) => route.org,
						Route::OrgProjectSettings(route) => route.org,
						Route::OrgProjectEnv(route) => route.org,
						Route::EnvUsers(route) => route.org,
						Route::EnvUser(route) => route.org,
						Route::EnvOrganizations(route) => route.org,
						Route::EnvOrganization(route) => route.org,
						Route::Home
						| Route::SignIn(_)
						| Route::SignInEmail(_)
						| Route::Invitations(_)
						| Route::Join(_)
						| Route::Review(_)
						| Route::Setup(_)
						| Route::NotFound(_) => {
							return None;
						}
						Route::Welcome
						| Route::Device(_)
						| Route::Account
						| Route::Organizations
						| Route::Operator => {
							if !mounted.get() {
								return None;
							}

							whoami.with_data(|me| {
								remembered(me, last_organization.get_value())
									.map(|org| org.slug.clone())
							})??
						}
					};

					Some(Args::new(Projects { organization }))
				}
			},
			QueryObserverOptions::default(),
		);
		// The operator screen's reads wait on `whoami` too, so they come
		// last.
		let operator = OperatorState::new(navigation, mounted, whoami);
		// So do the roles given on single projects, and the app's users in
		// sum, on the project and its environment's status.
		let given = given(navigation, mounted, whoami);
		let app_summary = app_summary(navigation, mounted, project, environment);
		let test_mcp = TestMcpState::new(navigation, mounted);
		// The members' pictures wait on `whoami` too.
		let pictures = pictures::Pictures::new(navigation, mounted, whoami);

		Self {
			session,
			providers,
			wallet_settings,
			wallet_apps,
			transaction_wallet_apps,
			whoami,
			organizations,
			projects,
			project,
			environment,
			project_settings,
			given,
			app_summary,
			test_mcp,
			pictures,
			sign_in,
			device,
			invite,
			review,
			new_organization,
			new_project,
			account,
			username,
			billing,
			settings,
			operator,
			turned: Turned::new(),
			focus: RwSignal::new(None),
			filter: RwSignal::new(String::new()),
			typing: RwSignal::new(false),
			field_focus: FocusRequest::new(),
			back_focus: FocusRequest::new(),
			next_field: FocusRequest::new(),
			mounted,
			connection: RwSignal::new(Connection::Fine),
			copied: RwSignal::new(None),
			commands_shown: RwSignal::new(false),
			host: StoredValue::new(host),
			navigation: StoredValue::new(navigation.clone()),
			last_organization,
		}
	}

	/// Shares the state with every screen beneath the current owner, and
	/// gets the drop-in screens ready in the console's look and words.
	#[must_use]
	pub fn provide(self) -> Self {
		provide_context(self);
		leptoskit::auth_ui::provide(crate::screens::account::appearance());
		leptoskit::auth_ui::provide_messages(crate::screens::organization::Words);
		self
	}

	/// The state [`provide`](Self::provide) shared.
	///
	/// # Panics
	///
	/// When no owner above this one provided it: the app always does before
	/// its first screen builds.
	#[must_use]
	pub fn get() -> Self {
		use_context::<Self>().expect("the console provides its state before any screen builds")
	}

	/// Who's signed in.
	#[must_use]
	pub fn who(&self) -> Who {
		match (self.session.data(), self.session.error()) {
			(Some(Some(session)), _) => Who::SignedIn(session),
			(Some(None), _) => Who::SignedOut,
			(None, Some(error)) => Who::Unknown(auth_problem(&error)),
			(None, None) => Who::Checking,
		}
	}

	/// The person and their organisations.
	#[must_use]
	pub fn me(&self) -> Load<WhoAmI> {
		Load::of(&self.whoami, rpc_problem)
	}

	/// Where the console is, such as `cloud.leptoskit.dev`.
	#[must_use]
	pub fn host(&self) -> String {
		self.host.get_value()
	}

	/// The organisation last on screen, by slug.
	#[must_use]
	pub fn last_organization(&self) -> Option<String> {
		self.last_organization.get_value()
	}

	/// Notes the organisation on screen, for pages that belong to none.
	pub fn remember_organization(&self, slug: &str) {
		if self
			.last_organization
			.with_value(|last| last.as_deref() != Some(slug))
		{
			self.last_organization.set_value(Some(slug.to_owned()));
		}
	}

	/// The router, to go to another page.
	#[must_use]
	pub fn navigation(&self) -> Navigation {
		self.navigation.get_value()
	}

	/// Whether the page on screen is about one of an environment's apps,
	/// whose users and organizations are the app's own rather than the
	/// cloud's.
	#[must_use]
	pub fn on_an_app(&self) -> bool {
		let navigation = self.navigation.get_value();
		let route = leptoskit::reactive::untrack(|| navigation.current());
		environment_in(&route).is_some()
	}
}

/// The project `route` is about, as its organisation's slug and its own.
#[must_use]
pub fn project_in(route: &Route) -> Option<(&str, &str)> {
	match route {
		Route::OrgProject(route) => Some((&route.org, &route.project)),
		Route::OrgProjectSettings(route) => Some((&route.org, &route.project)),
		_ => environment_in(route).map(|(org, project, _)| (org, project)),
	}
}

/// The environment `route` is about, as its organisation's slug, its
/// project's and its own name.
#[must_use]
pub fn environment_in(route: &Route) -> Option<(&str, &str, &str)> {
	match route {
		Route::OrgProjectEnv(route) => Some((&route.org, &route.project, &route.env)),
		Route::EnvUsers(route) => Some((&route.org, &route.project, &route.env)),
		Route::EnvUser(route) => Some((&route.org, &route.project, &route.env)),
		Route::EnvOrganizations(route) => Some((&route.org, &route.project, &route.env)),
		Route::EnvOrganization(route) => Some((&route.org, &route.project, &route.env)),
		_ => None,
	}
}

/// Whether `route` shows someone's account, so the console asks `whoami`:
/// every page but the two sign-in sheets.
#[must_use]
pub const fn shows_an_account(route: &Route) -> bool {
	!matches!(route, Route::SignIn(_) | Route::SignInEmail(_))
}

/// The organisation named `last`, if the person is still in it, or else
/// their first.
#[must_use]
pub fn remembered(me: &WhoAmI, last: Option<String>) -> Option<&OrganizationSummary> {
	last.and_then(|slug| {
		me.organizations
			.iter()
			.find(|organization| organization.slug == slug)
	})
	.or_else(|| first_organization(me))
}

/// The organisation `/` and the first-run pages use: the personal one, or
/// else the first.
#[must_use]
pub fn first_organization(me: &WhoAmI) -> Option<&OrganizationSummary> {
	me.organizations
		.iter()
		.find(|organization| organization.personal)
		.or_else(|| me.organizations.first())
}

/// Whether the account looks new: only its personal organisation, with no
/// projects. The control plane doesn't say when an account was made, so the
/// first-run pages read it from what the account has.
#[must_use]
pub fn looks_new(me: &WhoAmI, projects: Option<&[ProjectSummary]>) -> bool {
	me.organizations.len() == 1
		&& me
			.organizations
			.iter()
			.all(|organization| organization.personal)
		&& projects.is_some_and(<[ProjectSummary]>::is_empty)
}

/// A typed device code as the server reads it: letters, digits and the dash,
/// in capitals, with the dash put back when it was left out.
#[must_use]
pub fn normalize_code(code: &str) -> String {
	let tidy: String = code
		.chars()
		.filter(char::is_ascii_alphanumeric)
		.map(|c| c.to_ascii_uppercase())
		.collect();

	if tidy.len() == 8 {
		format!("{}-{}", &tidy[..4], &tidy[4..])
	} else {
		tidy
	}
}

/// A device code spelled out for a screen reader: "W D J B, M J H T".
#[must_use]
pub fn spell_code(code: &str) -> String {
	code.split('-')
		.map(|part| part.chars().map(String::from).collect::<Vec<_>>().join(" "))
		.collect::<Vec<_>>()
		.join(", ")
}

/// `next`, when it's a path on this site: never another site, so a link
/// can't send anyone elsewhere after they sign in.
#[must_use]
pub fn local_path(next: Option<&str>) -> Option<String> {
	let next = next?;
	let local = next.starts_with('/') && !next.starts_with("//") && !next.contains('\\');
	local.then(|| next.to_owned())
}

/// The route a local path names, if any.
#[must_use]
pub fn route_of(path: &str) -> Option<Route> {
	use leptoskit_router::Routable as _;

	Route::parse(path).ok()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_plan_is_named_as_the_console_names_it() {
		assert_eq!(
			plain_sentence("the `hobby` plan allows 3 projects, and the organisation has 3"),
			"The Hobby plan allows 3 projects, and the organisation has 3."
		);
		assert_eq!(plain_sentence("the `lk` command"), "The lk command.");
	}

	#[test]
	fn optional_app_auth_is_structured_and_keeps_other_errors() {
		let summary = AuthSummary {
			accounts: 2,
			signed_up: 1,
			active: 1,
			days: 30,
			methods: Vec::new(),
			providers: Vec::new(),
			second_step_required: false,
			second_step_roles: Vec::new(),
			organizations: false,
		};
		assert_eq!(
			AppAuth::from_parts(Some(summary.clone()), None),
			AppAuth::Ready(summary.clone())
		);
		assert_eq!(
			AppAuth::from_parts(
				None,
				Some(ErrorResponse {
					error: "platform_unavailable".to_owned(),
					message: "the live release doesn't take the cloud's calls".to_owned(),
					retry_after: None,
				}),
			),
			AppAuth::OptionalSetup
		);
		for error in [
			ErrorResponse {
				error: "platform_token".to_owned(),
				message: "the platform's token isn't valid".to_owned(),
				retry_after: None,
			},
			ErrorResponse {
				error: "forbidden".to_owned(),
				message: "not allowed".to_owned(),
				retry_after: None,
			},
		] {
			assert_eq!(
				AppAuth::from_parts(None, Some(error.clone())),
				AppAuth::Failed(error.message.clone())
			);
			// A failed refetch replaces the stale summary it still holds.
			assert_eq!(
				AppAuth::from_parts(Some(summary.clone()), Some(error.clone())),
				AppAuth::Failed(error.message)
			);
		}
		assert_eq!(AppAuth::from_parts(None, None), AppAuth::Loading);
	}

	#[test]
	fn codes_are_read_in_any_case_with_or_without_the_dash() {
		assert_eq!(normalize_code("wdjb-mjht"), "WDJB-MJHT");
		assert_eq!(normalize_code("wdjbmjht"), "WDJB-MJHT");
		assert_eq!(normalize_code(" WDJB MJHT "), "WDJB-MJHT");
		assert_eq!(normalize_code("abc"), "ABC");
		assert_eq!(normalize_code(""), "");
	}

	#[test]
	fn codes_are_spelled_out_for_screen_readers() {
		assert_eq!(spell_code("WDJB-MJHT"), "W D J B, M J H T");
	}

	#[test]
	fn only_local_paths_are_followed_after_sign_in() {
		assert_eq!(
			local_path(Some("/device?user_code=WDJB-MJHT")).as_deref(),
			Some("/device?user_code=WDJB-MJHT")
		);
		assert_eq!(local_path(Some("//evil.example")), None);
		assert_eq!(local_path(Some("https://evil.example")), None);
		assert_eq!(local_path(Some("/\\evil.example")), None);
		assert_eq!(local_path(None), None);
	}
}
