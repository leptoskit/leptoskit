//! `/<org>/settings/organization` (`docs/agents/cloud-design.md` §14.2): the
//! organisation on leptoskit's drop-in `OrganizationProfile`, drawn in the
//! console's look. General has its name and slug, its verified domains, its
//! single sign-on and directory sync, a setup link for its IT admin, leaving
//! it, and deleting it; Members has who's in it and their roles, requests to
//! join from people at its domains, and invitations. Each person sees and
//! changes what their role lets them, and the control plane keeps the
//! cloud's own rules on top: only an owner renames an organisation, to a
//! slug the console can route; one goes only once its projects have, and
//! someone's own only with their account.
//!
//! The drop-in shows the organisation the session works in, so the page has
//! the session work in the one in the address first. A rename there moves
//! the page, the rail and the console's links to the new slug at once.

use leptoskit::auth::ActiveOrganization;
use leptoskit::auth::EventKind;
use leptoskit::auth_ui::English;
use leptoskit::auth_ui::Messages;
use leptoskit::auth_ui::OrganizationProfile;
use leptoskit::db::Id;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit::query::QueryClient;
use leptoskit::query::use_query_client;
use leptoskit::reactive::use_context;
use leptoskit::rpc::client::query_scope;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::account::Organizations;
use leptoskit_cloud::account::Whoami;
use leptoskit_cloud::project_access::GivenAccess;
use leptoskit_cloud::projects::ProjectSummary;

use crate::components::Subject;
use crate::components::avatar;
use crate::console::Console;
use crate::console::Load;
use crate::console::auth_problem;
use crate::console::organization_renamed;
use crate::console::rpc_problem;
use crate::routes::Navigation;
use crate::routes::OrgSettings;
use crate::routes::Route;
use crate::screens::project_settings::people::project_role_name;
use crate::style;

/// Everything the settings page shows.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsPage {
	/// The organisations haven't loaded.
	Loading,
	/// The person's organisations didn't load.
	Failed(String),
	/// No organisation by this slug that the person can see.
	NotFound {
		/// The slug in the address.
		slug: String,
	},
	/// The session works in another organisation, or the page isn't live
	/// yet: it's moving to this one.
	Opening {
		/// The organisation.
		organization: OrganizationSummary,
		/// Why moving failed, when it did.
		problem: Option<String>,
	},
	/// The organisation, in the drop-in page.
	Ready {
		/// The organisation, as the console knows it.
		organization: OrganizationSummary,
		/// The organisation, as the session works in it.
		active: ActiveOrganization,
	},
}

impl SettingsPage {
	/// The page for `route`, from what the console holds.
	#[must_use]
	pub fn read(console: &Console, route: &OrgSettings) -> Self {
		let me = match console.me() {
			Load::Loading => return Self::Loading,
			Load::Failed(error) => return Self::Failed(error),
			Load::Ready(me) => me,
		};

		let Some(organization) = me
			.organizations
			.into_iter()
			.find(|organization| organization.slug == route.org)
		else {
			return Self::NotFound {
				slug: route.org.clone(),
			};
		};
		let settings = console.settings;

		match settings.active.data() {
			Some(Some(active)) if active.id.uuid() == organization.id => Self::Ready {
				organization,
				active,
			},

			_ => {
				// Only a failure to move to this organisation is this page's.
				let moving_here =
					settings.choose.variables() == Some(Some(Id::from_uuid(organization.id)));
				Self::Opening {
					problem: settings
						.choose
						.error()
						.filter(|_| moving_here)
						.or_else(|| settings.active.error())
						.map(|error| auth_problem(&error)),
					organization,
				}
			}
		}
	}
}

/// `/<org>/settings/organization`.
pub fn page(route: &OrgSettings, navigation: &Navigation) -> Element {
	let console = Console::get();
	let page = SettingsPage::read(&console, route);

	match &page {
		SettingsPage::NotFound { .. } => super::respond_with(404),
		SettingsPage::Opening {
			organization,
			problem: None,
		} => open(&console, organization),
		SettingsPage::Ready {
			organization,
			active,
		} => {
			if console.settings.asked.get_untracked().is_some() {
				console.settings.asked.set(None);
			}

			follow(&console, navigation, organization, active);
		}
		SettingsPage::Loading | SettingsPage::Failed(_) | SettingsPage::Opening { .. } => {}
	}

	view(&console, navigation, &page)
}

/// Has the session work in `organization`, once the page is live and knows
/// which one it works in now. It asks once for each visit.
fn open(console: &Console, organization: &OrganizationSummary) {
	let settings = console.settings;

	if !console.mounted.get_untracked()
		|| settings.active.data().is_none()
		|| settings.choose.is_pending()
		|| settings.asked.get_untracked() == Some(organization.id)
	{
		return;
	}

	settings.asked.set(Some(organization.id));
	settings.choose.mutate(Some(Id::from_uuid(organization.id)));
}

/// Brings the console up to date with a change made in the drop-in page:
/// a new name or slug renames the organisation everywhere the console shows
/// it, and the page moves to the new slug's address.
fn follow(
	console: &Console,
	navigation: &Navigation,
	organization: &OrganizationSummary,
	active: &ActiveOrganization,
) {
	if active.slug == organization.slug && active.name == organization.name {
		return;
	}

	let renamed = OrganizationSummary {
		slug: active.slug.clone(),
		name: active.name.clone(),
		..organization.clone()
	};

	if renamed.slug != organization.slug {
		super::redirect(
			navigation,
			&format!("/{}/settings/organization", renamed.slug),
		);
	}

	organization_renamed(
		&use_query_client(),
		&organization.slug,
		&renamed,
		console.billing.owner,
	);
}

/// After leaving or deleting it: the organisations again, and the list of
/// them.
fn left(client: &QueryClient, navigation: &Navigation) {
	drop(client.invalidate_scope(&query_scope::<Whoami>()));
	drop(client.invalidate_scope(&query_scope::<Organizations>()));

	if let Some(route) = crate::console::route_of("/organizations") {
		navigation.navigate(route);
	}
}

/// The side of the organisation's mark and of each member's, in pixels.
const MARK: u16 = 32;

/// `profile` with the cloud's pictures. Its logo is an uploaded picture,
/// which only an owner changes, in place of the drop-in's address field; a
/// personal organisation's is its person's picture. Each member's picture
/// shows once the cloud has said who's in it.
fn pictured(
	profile: OrganizationProfile,
	console: &Console,
	organization: &OrganizationSummary,
) -> OrganizationProfile {
	let console = *console;
	let (_, subject) = super::picture::organization_picture(organization);
	let shown = organization.clone();
	let changed = organization.clone();

	profile
		.logo(
			move |_| avatar(subject, &shown.name, shown.picture.as_deref(), MARK),
			move |_| {
				let owner = changed.role == leptoskit_cloud::access::Role::Owner;

				owner.then(|| {
					let row = super::picture::PictureRow::organization(&changed);
					super::picture::view(&console, &row)
				})
			},
		)
		.member_mark(move |member| {
			let picture = console.pictures.of_member(member.account_id.uuid());
			let name = member
				.email
				.as_ref()
				.map_or_else(String::new, |email| email.as_str().to_owned());

			Some(avatar(Subject::Person, &name, picture.as_deref(), MARK))
		})
}

/// The page.
pub fn view(console: &Console, navigation: &Navigation, page: &SettingsPage) -> Element {
	let console = *console;
	// One name for the page wherever it's named: the rail's group and the
	// tab bar say Settings, and the tab's title and the heading say
	// "Organisation settings", or "Personal account settings" for someone's
	// own.
	let own = match page {
		SettingsPage::Opening { organization, .. } | SettingsPage::Ready { organization, .. } => {
			Some(is_own_account(organization))
		}
		_ => None,
	};
	let heading = move || {
		Heading(1, settings_title(own.unwrap_or_else(personal_in_route))).class(style::PAGE_TITLE)
	};
	let title = |_: &str| heading();

	let body = match page {
		SettingsPage::Loading => vec![
			heading(),
			super::loading("Loading the organisation", &["h-28 w-full", "h-48 w-full"]),
		],
		SettingsPage::Failed(error) => {
			let whoami = console.whoami;
			vec![
				heading(),
				super::load_failed("your organisations", error, move || {
					drop(whoami.refetch());
				}),
			]
		}
		SettingsPage::NotFound { slug } => vec![super::no_organization(slug)],
		SettingsPage::Opening {
			organization,
			problem: None,
		} => vec![
			title(&organization.name),
			super::loading(
				&format!("Opening {}", organization.name),
				&["h-28 w-full", "h-48 w-full"],
			),
		],
		SettingsPage::Opening {
			organization,
			problem: Some(problem),
		} => {
			let settings = console.settings;
			vec![
				title(&organization.name),
				super::load_failed(&organization.name, problem, move || {
					settings.choose.reset();
					settings.asked.set(None);
					drop(settings.active.refetch());
				}),
			]
		}
		// The drop-in page has its own heading, as the account page's does.
		SettingsPage::Ready { organization, .. } => {
			let typing = console.typing;
			let mut profile = OrganizationProfile::new().on_left({
				let client = use_query_client();
				let navigation = navigation.clone();
				move || left(&client, &navigation)
			});

			profile = pictured(profile, &console, organization);

			// Who works on which project, for those who decide who's in it.
			if organization.role.allows(Permission::ManageMembers) {
				let organization = organization.clone();
				profile = profile.page("Projects", move |_| project_roles(&console, &organization));
			}

			// Someone's own organisation goes with their account (the
			// server refuses otherwise), so the page says so instead.
			if is_own_account(organization) {
				profile = profile
					.undeletable("It goes when you delete your account, on the Account page.")
					// Nor can its owner leave it: it's theirs while the
					// account is.
					.unleavable("Your personal account stays while your account does.");
			} else if organization.personal {
				// Someone else's, which the person was invited to: it
				// isn't theirs, and goes with the account it's named for.
				profile = profile.undeletable(
					"A personal organisation goes when the account it's named for is deleted.",
				);
			} else if let Some(projects) = console
				.projects
				.data()
				.filter(|projects| !projects.is_empty())
			{
				// The server refuses to delete one with projects: say so
				// before anyone types its name.
				let names: Vec<String> = projects
					.iter()
					.map(|project| project.name.clone())
					.collect();
				profile = profile.undeletable(format!(
					"Delete its projects first: {}. Each project's page shows the command.",
					names.join(", ")
				));
			}

			vec![
				View()
					.class("flex-col w-full")
					// While focus is in the page, its keys are its own, as on
					// the account page.
					.on(NativeEventSlot::Focus, move |_| {
						typing.set(true);
						EventOutcome::Unhandled
					})
					.on(NativeEventSlot::Blur, move |_| {
						typing.set(false);
						EventOutcome::Unhandled
					})
					.child(profile.into_view()),
			]
		}
	};

	View()
		.class("flex-col gap-6 w-full")
		.test_id("organization-settings")
		.children(body)
}

/// Who has a role on each of the organisation's projects alone, beside what
/// its own roles give them, with the way to each project's settings, where
/// they're given.
fn project_roles(console: &Console, organization: &OrganizationSummary) -> Element {
	let given = console.given;
	let projects = console.projects;
	let list = match (
		Load::of(&given, rpc_problem),
		Load::of(&projects, rpc_problem),
	) {
		(Load::Failed(error), _) | (_, Load::Failed(error)) => {
			super::load_failed("the roles on projects", &error, move || {
				drop(given.refetch());
				drop(projects.refetch());
			})
		}
		(Load::Ready(given), Load::Ready(projects)) if projects.is_empty() => {
			let _ = given;
			Text("It has no projects yet.").class(style::SECONDARY)
		}
		(Load::Ready(given), Load::Ready(projects)) => View()
			.class("flex-col gap-3 w-full")
			.role(Role::List)
			.accessibility_label("Projects")
			.children(projects.iter().enumerate().flat_map(|(index, project)| {
				let there = given
					.iter()
					.filter(|given| given.project == project.slug)
					.collect::<Vec<_>>();
				[
					(index > 0).then(|| View().class(style::RULE_ACROSS).aria_hidden(true)),
					Some(on_project(organization, project, &there)),
				]
				.into_iter()
				.flatten()
			})),
		_ => super::loading(
			"Loading the roles on projects",
			&["h-11 w-full", "h-11 w-full"],
		),
	};

	View()
		.class("flex-col gap-4 w-full")
		.test_id("organization-projects")
		.child(
			View()
				.class(style::CARD_HEAD)
				.child(Heading(2, "Roles on single projects").class(style::CARD_TITLE))
				.child(
					Text(
						"Someone can have a role on one project, beside their role here: the \
						 stronger of the two counts. Give a contributor one to let them see that \
						 project and nothing else.",
					)
					.class(style::SECONDARY),
				),
		)
		.child(list)
}

/// A project, whoever has a role on it alone, and the way to its settings.
fn on_project(
	organization: &OrganizationSummary,
	project: &ProjectSummary,
	given: &[&GivenAccess],
) -> Element {
	let people: Vec<String> = if given.is_empty() {
		vec!["Nobody has a role on it alone.".to_owned()]
	} else {
		given
			.iter()
			.map(|given| {
				format!(
					"{}, {}",
					given.email.as_deref().unwrap_or("No email address"),
					project_role_name(given.role).to_lowercase()
				)
			})
			.collect()
	};

	View()
		.class("flex-col gap-1 w-full")
		.role(Role::ListItem)
		.test_id(format!("organization-project-{}", project.slug))
		.child(Heading(3, project.name.clone()).class(style::LABEL))
		.children(
			people
				.into_iter()
				.map(|line| Text(line).class(style::SECONDARY)),
		)
		.child(crate::components::link(
			format!("People on {} →", project.name),
			format!("/{}/{}/settings", organization.slug, project.slug),
		))
}

/// The drop-in screens' words, as the console says them: "organisation",
/// and the cloud's name for the role auth calls `member`, the cloud's
/// viewer.
pub struct Words;

/// Whether the drop-in on screen is about an app's own users and
/// organisations, which keep the drop-in's own words.
fn on_an_app() -> bool {
	use_context::<Console>().is_some_and(|console| console.on_an_app())
}

/// Whether the organisation in the settings address is the person's own,
/// from the console's `whoami`; `false` before it has loaded, so the page
/// says what it always did until it knows.
fn personal_in_route() -> bool {
	if on_an_app() {
		return false;
	}

	let Some(console) = use_context::<Console>() else {
		return false;
	};
	let navigation = console.navigation();
	let Route::OrgSettings(route) = leptoskit::reactive::untrack(|| navigation.current()) else {
		return false;
	};

	personal_in(&console, &route.org)
}

/// Whether `organization` is the person's own account: their personal
/// organisation, where they're the owner. A personal organisation is
/// `personal` for everyone in it, so someone invited to Ana's is in an
/// organisation to them, and keeps its words. The summary can't tell an
/// owner added later from the person it's named for, so a co-owner reads it
/// as their own account too.
#[must_use]
pub fn is_own_account(organization: &OrganizationSummary) -> bool {
	organization.personal && organization.role == leptoskit_cloud::access::Role::Owner
}

/// Whether `slug` is the person's own account ([`is_own_account`]), as
/// `whoami` has it.
#[must_use]
pub fn personal_in(console: &Console, slug: &str) -> bool {
	console
		.whoami
		.with_data(|me| {
			me.organizations
				.iter()
				.find(|organization| organization.slug == slug)
				.is_some_and(is_own_account)
		})
		.unwrap_or(false)
}

/// The settings page's name, wherever it's named: someone's own account
/// isn't an organisation to them.
#[must_use]
pub const fn settings_title(personal: bool) -> &'static str {
	if personal {
		"Personal account settings"
	} else {
		"Organisation settings"
	}
}

/// `text` with the console's spelling of "organisation".
fn spelled(text: &str) -> String {
	text.replace("organization", "organisation")
		.replace("Organization", "Organisation")
}

impl Messages for Words {
	// Short enough to stay one line on its framed button at 320px, as every
	// other framed button does.
	fn sign_out_others(&self) -> String {
		"Sign out other devices".to_owned()
	}
	// Dates as the console writes them, the day held to its month and the
	// time to its zone, so neither is left alone at a line's end.
	fn date(&self, at: leptoskit::db::Timestamp) -> String {
		super::account::date(&at)
	}
	fn date_time(&self, at: leptoskit::db::Timestamp) -> String {
		format!(
			"{}, {}\u{a0}UTC",
			super::account::date(&at),
			at.format("%H:%M")
		)
	}
	// The server's refusals are in US spelling, as auth writes them.
	fn error(&self, error: &leptoskit::auth::ErrorResponse) -> String {
		// A wait in minutes, as sign-in and the terminal page say it, not
		// a count of seconds.
		if error.error == "rate_limited" {
			return format!(
				"Too many tries from this network. {}",
				super::sign_in::retry_sentence(error.retry_after)
			);
		}

		// A wrong code may be entered again until its tries run out; the
		// server doesn't say which it was, so the words cover both.
		if error.error == "invalid_code" {
			// Each code form offers "Send a new code" beside it.
			return "That code didn't match, or it has expired. Check it and enter it again, or \
			        send a new one."
				.to_owned();
		}

		// A username someone else has, in the words the field is labelled in.
		if error.error == "slug_taken" && personal_in_route() {
			return "Another account already has that username; choose another.".to_owned();
		}

		spelled(&English.error(error))
	}
	// One name for the page wherever it's named: the top bar, the tab's
	// title, the heading.
	fn account_title(&self) -> String {
		"Your account".to_owned()
	}
	fn account_subtitle(&self) -> String {
		"Who you are here, and how you sign in.".to_owned()
	}
	// The console never speaks as an unnamed "we": a code or a link is on
	// its way, as the sign-in sheet says it.
	fn code_sent(&self, email: &str) -> String {
		format!("A code is on its way to {email}. Enter it to add the address.")
	}
	fn new_code_sent(&self, email: &str) -> String {
		format!("A new code is on its way to {email}. Enter the newest code.")
	}
	fn email_hint(&self) -> String {
		"A code goes to this address. If you're new, this creates your account.".to_owned()
	}
	fn check_email(&self, email: &str) -> String {
		format!("A code is on its way to {email}. It works for 10 minutes.")
	}
	fn confirm_new_device(&self, email: &str) -> String {
		format!(
			"This device is new to your account, so a code is on its way to {email} to confirm \
			 it's you."
		)
	}
	fn reset_code_sent(&self, email: &str) -> String {
		format!("A code is on its way to {email}. Enter it with a new password.")
	}
	fn domain_code_sent(&self, email: &str) -> String {
		format!("A code is on its way to {email}. Enter it to verify the domain.")
	}
	fn setup_link_email_hint(&self) -> String {
		"An email takes them the link, and only someone with this address can open it. Without \
		 one, whoever opens the link first may use it."
			.to_owned()
	}
	fn setup_link_once(&self, emailed: Option<&str>) -> String {
		match emailed {
			Some(address) => format!(
				"This link is on its way to {address} by email. You'll only see it here this once."
			),
			None => English.setup_link_once(None),
		}
	}
	// What a wallet is for comes first.
	fn wallets_description(&self) -> String {
		"Link a Solana wallet to show it's yours, and to sign in with it where the sign-in page \
		 offers wallets. Linking signs a message for this site; nothing goes to the blockchain. A \
		 linked wallet stays private until you make it public."
			.to_owned()
	}
	// The console calls an organisation's short name its slug, as the New
	// project and New organisation forms and the command line do; a
	// personal account's is its username. An app's own organisations keep
	// the drop-in's words.
	fn organization_slug_label(&self) -> String {
		if on_an_app() {
			return English.organization_slug_label();
		}

		if personal_in_route() {
			return "Username".to_owned();
		}

		"Slug".to_owned()
	}

	fn organization_slug_hint(&self) -> String {
		if on_an_app() {
			return English.organization_slug_hint();
		}

		if personal_in_route() {
			return "Your address in the console and on the command line: lower-case letters, \
			        digits and hyphens. A new username changes both, so old links and scripts \
			        stop working."
				.to_owned();
		}

		"Its address in the console and on the command line: lower-case letters, digits and \
		 hyphens. A new slug changes both, so old links and scripts stop working."
			.to_owned()
	}

	// The console's slug rule, in the words New organisation says it
	// with, so a slug the server would refuse is said under its field.
	fn organization_slug_problem(&self, slug: &str) -> Option<String> {
		if on_an_app() {
			return English.organization_slug_problem(slug);
		}

		let problem = super::organizations::slug_for("", Some(slug)).1?;

		if !personal_in_route() {
			return Some(problem);
		}

		// Called a username here, up to the suggestion in backticks, which
		// is a slug as it is.
		let (words, suggestion) = problem
			.split_once('`')
			.map_or((problem.as_str(), None), |(words, rest)| {
				(words, Some(rest))
			});
		let words = words.replace("slug", "username");

		Some(match suggestion {
			Some(suggestion) => format!("{words}`{suggestion}"),
			None => words,
		})
	}
	fn organization_profile_description(&self) -> String {
		if on_an_app() {
			return English.organization_profile_description();
		}

		if personal_in_route() {
			return "Your username, name and logo. People you invite see them.".to_owned();
		}

		"Its name, slug and logo, which everyone in it sees.".to_owned()
	}

	fn organization_role(&self, role: &str) -> String {
		// The cloud keeps its viewers as auth's `member`; an app's own
		// organizations, on an environment's pages, keep their roles as
		// the app names them.
		let cloud = !on_an_app();

		match role {
			"member" if cloud => "Viewer".to_owned(),
			other => English.organization_role(other),
		}
	}
	fn operator_account_organizations_description(&self) -> String {
		spelled(&English.operator_account_organizations_description())
	}
	fn operator_all_organizations(&self) -> String {
		spelled(&English.operator_all_organizations())
	}
	fn operator_delete_organization(&self) -> String {
		spelled(&English.operator_delete_organization())
	}
	fn operator_delete_organization_prompt(&self, slug: &str) -> String {
		spelled(&English.operator_delete_organization_prompt("\u{1}")).replace('\u{1}', slug)
	}
	fn operator_make_owner_explained(&self, who: &str, organization: &str) -> String {
		spelled(&English.operator_make_owner_explained("\u{1}", "\u{2}"))
			.replace('\u{1}', who)
			.replace('\u{2}', organization)
	}
	fn operator_no_organizations(&self) -> String {
		spelled(&English.operator_no_organizations())
	}
	fn operator_organization_title(&self) -> String {
		spelled(&English.operator_organization_title())
	}
	fn operator_organizations_description(&self, searched: Option<&str>) -> String {
		match searched {
			Some(searched) => spelled(&English.operator_organizations_description(Some("\u{1}")))
				.replace('\u{1}', searched),
			None => spelled(&English.operator_organizations_description(None)),
		}
	}
	fn operator_organizations_title(&self) -> String {
		spelled(&English.operator_organizations_title())
	}
	fn operator_remove_explained(&self, who: &str, organization: &str) -> String {
		spelled(&English.operator_remove_explained("\u{1}", "\u{2}"))
			.replace('\u{1}', who)
			.replace('\u{2}', organization)
	}
	fn operator_search_organizations(&self) -> String {
		spelled(&English.operator_search_organizations())
	}
	fn operator_setup_link_description(&self) -> String {
		spelled(&English.operator_setup_link_description())
	}
	fn organization_menu(&self) -> String {
		spelled(&English.organization_menu())
	}
	fn choose_organization(&self) -> String {
		spelled(&English.choose_organization())
	}
	fn create_organization(&self) -> String {
		spelled(&English.create_organization())
	}
	fn manage_organization(&self) -> String {
		spelled(&English.manage_organization())
	}
	fn organization_title(&self) -> String {
		if on_an_app() {
			return spelled(&English.organization_title());
		}

		settings_title(personal_in_route()).to_owned()
	}

	fn no_organization(&self) -> String {
		spelled(&English.no_organization())
	}
	fn organization_profile_title(&self) -> String {
		if personal_in_route() {
			return "Personal account".to_owned();
		}

		spelled(&English.organization_profile_title())
	}
	fn leave_organization_title(&self) -> String {
		if personal_in_route() {
			return "Leave your personal account".to_owned();
		}

		spelled(&English.leave_organization_title())
	}
	fn leave_organization(&self) -> String {
		spelled(&English.leave_organization())
	}
	fn delete_organization_title(&self) -> String {
		if personal_in_route() {
			return "Delete your personal account".to_owned();
		}

		spelled(&English.delete_organization_title())
	}
	fn delete_organization_description(&self) -> String {
		spelled(&English.delete_organization_description())
	}
	fn delete_organization(&self) -> String {
		spelled(&English.delete_organization())
	}
	fn delete_organization_confirm(&self) -> String {
		spelled(&English.delete_organization_confirm())
	}
	fn members_description(&self) -> String {
		spelled(&English.members_description())
	}
	// A policy, not an action: the drop-in's "Sign in again" reads as a
	// button's.
	fn policy_hours_label(&self) -> String {
		"How often members sign in again".to_owned()
	}
	fn domain_owned_elsewhere(&self) -> String {
		spelled(&English.domain_owned_elsewhere())
	}
	fn domain_hint(&self) -> String {
		spelled(&English.domain_hint())
	}
	fn sso_description(&self) -> String {
		spelled(&English.sso_description())
	}
	fn policy_description(&self) -> String {
		spelled(&English.policy_description())
	}
	fn domain_dns_hint(&self, domain: &str, verified: bool) -> String {
		spelled(&English.domain_dns_hint(domain, verified))
	}
	fn sso_test_unverified(&self, domain: &str) -> String {
		spelled(&English.sso_test_unverified(domain))
	}
	// An organisation's own name keeps its spelling.
	fn setup_title(&self, organization: Option<&str>) -> String {
		match organization {
			Some(_) => English.setup_title(organization),
			None => spelled(&English.setup_title(None)),
		}
	}
	fn join_title(&self, organization: Option<&str>) -> String {
		match organization {
			Some(_) => English.join_title(organization),
			None => spelled(&English.join_title(None)),
		}
	}
	fn activity(&self, kind: EventKind, detail: Option<&str>) -> String {
		let words = English.activity(kind, detail);

		if detail.is_some_and(|name| name.to_lowercase().contains("organization")) {
			words
		} else {
			spelled(&words)
		}
	}
}
