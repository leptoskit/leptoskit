//! Every screen's main states, drawn headless at a phone's width and a
//! desktop's from the console's real state and routes, with no server: the
//! query cache is filled before the console is made, as the server's
//! rendered page fills it in the browser.
//!
//! Each state's tree (with its layout) and what a screen reader hears are
//! snapshots, and so are its colours in both appearances, with every piece
//! of text checked for contrast against what it sits on.

use std::fmt::Write as _;

use insta::assert_snapshot;
use leptoskit::appearance::Appearance as AppearanceChoice;
use leptoskit::auth::ProviderInfo;
use leptoskit::auth::PublicSession;
use leptoskit::auth::SsoRoute;
use leptoskit::auth::WalletSettings;
use leptoskit::auth::client::WalletApp;
use leptoskit::idp::DeviceRequest;
use leptoskit::native::Color;
use leptoskit::native::KeyPress;
use leptoskit::native::NativeKind;
use leptoskit::prelude::*;
use leptoskit::query::QueryClient;
use leptoskit::query::QueryFilter;
use leptoskit::reactive::Owner;
use leptoskit::reactive::untrack;
use leptoskit::rpc::client::Args;
use leptoskit::rpc::client::query_scope;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::account::Organizations;
use leptoskit_cloud::account::WhoAmI;
use leptoskit_cloud::account::Whoami;
use leptoskit_cloud::deployments::EnvironmentStatus;
use leptoskit_cloud::project_access;
use leptoskit_cloud::projects;
use leptoskit_cloud::projects::EnvironmentKind;
use leptoskit_cloud::projects::EnvironmentSummary;
use leptoskit_cloud::projects::ProjectDetail;
use leptoskit_cloud::projects::ProjectSummary;
use leptoskit_cloud::projects::Projects;
use leptoskit_cloud::reviews::OpenReview;
use leptoskit_cloud::test_mcp::TestMcpMode;
use leptoskit_cloud::test_mcp::TestMcpPolicy;
use leptoskit_cloud::test_mcp::TestMcpPolicyView;
use leptoskit_cloud_app::components::CommandBlock;
use leptoskit_cloud_app::components::Connection;
use leptoskit_cloud_app::components::CostMeter;
use leptoskit_cloud_app::components::OfflineChip;
use leptoskit_cloud_app::components::QrCode;
use leptoskit_cloud_app::components::ShippingChip;
use leptoskit_cloud_app::components::Turned;
use leptoskit_cloud_app::console::AppAuth;
use leptoskit_cloud_app::console::Console;
use leptoskit_cloud_app::console::Load;
use leptoskit_cloud_app::data::InFlight;
use leptoskit_cloud_app::data::ShippingRelease;
use leptoskit_cloud_app::data::Spend;
use leptoskit_cloud_app::routes::Device;
use leptoskit_cloud_app::routes::EnvOrganizations;
use leptoskit_cloud_app::routes::EnvUser;
use leptoskit_cloud_app::routes::EnvUsers;
use leptoskit_cloud_app::routes::Invitations;
use leptoskit_cloud_app::routes::Join;
use leptoskit_cloud_app::routes::Navigation;
use leptoskit_cloud_app::routes::Org;
use leptoskit_cloud_app::routes::OrgProject;
use leptoskit_cloud_app::routes::OrgProjectEnv;
use leptoskit_cloud_app::routes::OrgProjectSettings;
use leptoskit_cloud_app::routes::OrgSettings;
use leptoskit_cloud_app::routes::Review;
use leptoskit_cloud_app::routes::Route;
use leptoskit_cloud_app::routes::Setup;
use leptoskit_cloud_app::routes::SignIn;
use leptoskit_cloud_app::routes::SignInEmail;
use leptoskit_cloud_app::screens::device::DeviceSheet;
use leptoskit_cloud_app::screens::environment;
use leptoskit_cloud_app::screens::environment::AppUsers;
use leptoskit_cloud_app::screens::environment::EnvironmentPage;
use leptoskit_cloud_app::screens::invite;
use leptoskit_cloud_app::screens::review;
use leptoskit_cloud_app::screens::username::refusal;
use leptoskit_cloud_app::screens::users;
use leptoskit_cloud_app::screens::users::Kind;
use leptoskit_cloud_app::screens::users::Section;
use leptoskit_cloud_app::style;
use leptoskit_cloud_app::style::Appearance;
use leptoskit_router::Routable as _;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;
use serde_json::json;

/// A phone.
const PHONE: f32 = 400.0;
/// A desktop.
const DESKTOP: f32 = 1280.0;
/// Tall enough that nothing the snapshots read is scrolled away.
const HEIGHT: f32 = 1600.0;

/// An executor that drops what it's given: the console's fetches never
/// run, so every screen draws from the cache the test filled.
struct Still;

impl leptoskit::reactive::LocalCustomExecutor for Still {
	fn spawn_local(&self, _task: leptoskit::reactive::PinnedLocalFuture<()>) {}
}

fn still() {
	leptoskit::reactive::Executor::init_local_custom_executor(Still);
}

fn session() -> PublicSession {
	serde_json::from_value(json!({
		"id": "00000000-0000-4000-8000-000000000001",
		"account_id": "00000000-0000-4000-8000-000000000002",
		"aal": "aal1",
		"authenticated_at": "2026-11-18T09:00:00Z",
		"mfa_at": null,
		"last_seen_at": "2026-11-18T09:00:00Z",
		"idle_expires_at": "2026-12-18T09:00:00Z",
		"expires_at": "2027-02-18T09:00:00Z",
		"device": "Firefox on macOS",
		"revoked_at": null,
		"created_at": "2026-11-18T09:00:00Z",
	}))
	.expect("a session")
}

fn organization(slug: &str, name: &str, personal: bool, role: &str) -> OrganizationSummary {
	serde_json::from_value(json!({
		"id": "00000000-0000-4000-8000-0000000000aa",
		"slug": slug,
		"name": name,
		"plan": "hobby",
		"personal": personal,
		"role": role,
	}))
	.expect("an organisation")
}

fn me(organizations: &[OrganizationSummary]) -> WhoAmI {
	serde_json::from_value(json!({
		"account": "00000000-0000-4000-8000-000000000002",
		"email": "ana@example.com",
		"via": "web",
		"operator": false,
		"organizations": organizations,
		"token": null,
	}))
	.expect("a person")
}

fn me_unadmitted() -> WhoAmI {
	serde_json::from_value(json!({
		"account": "00000000-0000-4000-8000-000000000002",
		"email": "ana@example.com",
		"via": "web",
		"operator": false,
		"admitted": false,
		"organizations": [],
		"token": null,
	}))
	.expect("an unadmitted person")
}

fn me_waitlisted() -> WhoAmI {
	WhoAmI {
		waitlisted: true,
		..me_unadmitted()
	}
}

fn project(slug: &str, name: &str) -> ProjectSummary {
	serde_json::from_value(json!({
		"id": "00000000-0000-4000-8000-0000000000bb",
		"slug": slug,
		"name": name,
		"region": "eu-central",
		"role": "admin",
		"created_at": "2026-11-02T10:00:00Z",
	}))
	.expect("a project")
}

fn providers() -> Vec<ProviderInfo> {
	vec![
		ProviderInfo {
			id: "github".to_owned(),
			name: "GitHub".to_owned(),
		},
		ProviderInfo {
			id: "google".to_owned(),
			name: "Google".to_owned(),
		},
	]
}

/// What the cache holds when a screen draws.
#[derive(Clone, Default)]
struct World {
	signed_in: bool,
	providers: Vec<ProviderInfo>,
	wallet_apps: Option<Vec<WalletApp>>,
	me: Option<WhoAmI>,
	projects: Option<(String, Vec<ProjectSummary>)>,
	/// A project with its environments, by its organisation's slug.
	project: Option<(String, ProjectDetail)>,
	/// What an environment's cluster said, by its organisation's slug and
	/// its project's.
	status: Option<(String, String, EnvironmentStatus)>,
	/// Who works on a project, by its organisation's slug and its own.
	people: Option<(String, String, serde_json::Value)>,
	/// The roles given on single projects of an organisation, by its slug.
	given: Option<(String, serde_json::Value)>,
	/// An environment's app's users and organizations, as the cloud's
	/// operator routes for it answer.
	app: Option<AppLists>,
	/// An environment's Test & Seeding MCP policy, by its organisation's slug
	/// and its project's.
	test_mcp: Option<(String, String, TestMcpPolicyView)>,
	organizations: Option<Vec<OrganizationSummary>>,
	device: Option<DeviceRequest>,
	/// Whether the account panel's lists are in the cache.
	account: bool,
	billing: Option<(
		String,
		serde_json::Value,
		serde_json::Value,
		serde_json::Value,
	)>,
	/// The operator screen's invites, waitlist, grants and plans.
	operator: Option<OperatorLists>,
	/// What the session works in, with Ana's organisation's lists for its
	/// settings page.
	settings: Option<Working>,
	/// An invitation and a setup link, as their sheets read them.
	links: bool,
}

/// What the session works in.
#[derive(Clone, Copy)]
enum Working {
	/// No organisation yet.
	InNone,
	/// Ana's, under this slug and name.
	In(&'static str, &'static str),
}

/// What an app's operator routes answer, through the cloud's.
#[derive(Clone)]
struct AppLists {
	routes: String,
	accounts: serde_json::Value,
	account: serde_json::Value,
	organizations: serde_json::Value,
	summary: serde_json::Value,
}

impl AppLists {
	fn fill(&self, client: &QueryClient) {
		use leptoskit::auth::client;

		client.set_query_data(
			&client::operator_accounts(),
			(
				self.routes.clone(),
				leptoskit::auth::AccountSearch::default(),
			),
			serde_json::from_value(self.accounts.clone()).expect("accounts"),
		);
		client.set_query_data(
			&client::operator_account(),
			(
				self.routes.clone(),
				serde_json::from_value(self.account["id"].clone()).expect("an ID"),
			),
			serde_json::from_value(self.account.clone()).expect("an account"),
		);
		client.set_query_data(
			&client::operator_organizations(),
			(
				self.routes.clone(),
				leptoskit::auth::OrganizationSearch::default(),
			),
			serde_json::from_value(self.organizations.clone()).expect("organizations"),
		);
		client.set_query_data(
			&client::operator_summary(),
			self.routes.clone(),
			serde_json::from_value(self.summary.clone()).expect("a summary"),
		);
	}
}

/// What the operator screen lists, as the server answers.
#[derive(Clone)]
struct OperatorLists {
	invites: serde_json::Value,
	waitlist: serde_json::Value,
	grants: serde_json::Value,
	plans: serde_json::Value,
}

/// The catalogue an operator edits and one organisation's limits.
fn fill_pricing(client: &QueryClient) {
	use leptoskit_cloud::operator;

	client.set_query_data(
		&query_scope::<operator::OperatorCatalogue>(),
		Args::new(operator::OperatorCatalogue {}),
		operator::CatalogueSettings {
			revision: None,
			json: Some(
				r#"{"currency":"usd","plans":[{"id":"hobby","name":"Hobby","monthly":0}]}"#
					.to_owned(),
			),
		},
	);
	client.set_query_data(
		&query_scope::<operator::OrganizationLimits>(),
		Args::new(operator::OrganizationLimits {
			organization: "ana".to_owned(),
		}),
		serde_json::from_value::<operator::OrganizationLimitSummary>(json!({
			"id": "01952083-c710-7444-9000-000000000001",
			"organization": "ana", "plan": "hobby", "personal": true,
			"overrides": {"custom_domains":{"set":3}},
			"effective":{"projects":2,"organizations":1,"custom_domains":3,"require_sleep":true}
		}))
		.expect("limits"),
	);
}

impl World {
	fn signed_out() -> Self {
		Self {
			providers: providers(),
			..Self::default()
		}
	}

	fn ana(projects: Vec<ProjectSummary>) -> Self {
		Self {
			signed_in: true,
			providers: providers(),
			me: Some(me(&[organization("ana", "ana", true, "owner")])),
			projects: Some(("ana".to_owned(), projects)),
			..Self::default()
		}
	}

	#[expect(
		clippy::too_many_lines,
		reason = "populates every Console screen query cache entry for headless snapshot tests"
	)]
	fn fill(&self, client: &QueryClient) {
		use leptoskit::auth::client;

		client.set_query_data(&client::session(), (), self.signed_in.then(session));
		client.set_query_data(&client::providers(), (), self.providers.clone());
		client.set_query_data(
			&client::wallet_settings(),
			(),
			WalletSettings {
				enabled: false,
				sign_in: false,
				chain_id: "mainnet".to_owned(),
			},
		);

		if let Some(apps) = &self.wallet_apps {
			client.set_query_data(&client::transaction_wallet_apps(), (), apps.clone());
		}

		if let Some(me) = &self.me {
			client.set_query_data(&query_scope::<Whoami>(), Args::new(Whoami {}), me.clone());
		}

		if let Some((organization, projects)) = &self.projects {
			client.set_query_data(
				&query_scope::<Projects>(),
				Args::new(Projects {
					organization: organization.clone(),
				}),
				projects.clone(),
			);
		}

		if let Some((organization, detail)) = &self.project {
			client.set_query_data(
				&query_scope::<projects::Project>(),
				Args::new(projects::Project {
					organization: organization.clone(),
					slug: detail.project.slug.clone(),
				}),
				detail.clone(),
			);
		}

		if let Some((organization, project, status)) = &self.status {
			client.set_query_data(
				&query_scope::<projects::EnvironmentStatus>(),
				Args::new(projects::EnvironmentStatus {
					organization: organization.clone(),
					project: project.clone(),
					environment: status.environment.clone(),
				}),
				status.clone(),
			);
		}

		if let Some((organization, project, people)) = &self.people {
			client.set_query_data(
				&query_scope::<project_access::ProjectAccess>(),
				Args::new(project_access::ProjectAccess {
					organization: organization.clone(),
					project: project.clone(),
				}),
				serde_json::from_value::<project_access::ProjectPeople>(people.clone())
					.expect("a project's people"),
			);
		}

		if let Some((organization, given)) = &self.given {
			client.set_query_data(
				&query_scope::<project_access::OrganizationAccess>(),
				Args::new(project_access::OrganizationAccess {
					organization: organization.clone(),
				}),
				serde_json::from_value::<Vec<project_access::GivenAccess>>(given.clone())
					.expect("the roles given"),
			);
		}

		if let Some(app) = &self.app {
			app.fill(client);
		}

		if let Some((organization, project, policy)) = &self.test_mcp {
			client.set_query_data(
				&query_scope::<TestMcpPolicy>(),
				Args::new(TestMcpPolicy {
					organization: organization.clone(),
					project: project.clone(),
					environment: policy.environment.clone(),
				}),
				policy.clone(),
			);
		}

		if let Some(organizations) = &self.organizations {
			client.set_query_data(
				&query_scope::<Organizations>(),
				Args::new(Organizations {}),
				organizations.clone(),
			);
		}

		if let Some(request) = &self.device {
			client.set_query_data(
				&leptoskit::idp::client::device_request(),
				request.user_code.clone(),
				request.clone(),
			);
		}

		if self.account {
			fill_account(client);
		}

		if let Some(working) = self.settings {
			fill_settings(client, working);
		}

		if self.links {
			fill_links(client);
		}

		if let Some((organization, subscription, plans, usage)) = &self.billing {
			use leptoskit_cloud::billing;

			client.set_query_data(
				&query_scope::<billing::Subscription>(),
				Args::new(billing::Subscription {
					organization: organization.clone(),
				}),
				serde_json::from_value::<billing::SubscriptionSummary>(subscription.clone())
					.expect("a subscription"),
			);
			client.set_query_data(
				&query_scope::<billing::Plans>(),
				Args::new(billing::Plans {}),
				serde_json::from_value::<billing::PlanList>(plans.clone()).expect("plans"),
			);
			client.set_query_data(
				&query_scope::<billing::Usage>(),
				Args::new(billing::Usage {
					organization: organization.clone(),
					period: None,
				}),
				serde_json::from_value::<billing::UsageReport>(usage.clone()).expect("usage"),
			);
		}

		if let Some(lists) = &self.operator {
			use leptoskit_cloud::billing;
			use leptoskit_cloud::operator;

			client.set_query_data(
				&query_scope::<operator::CloudInvites>(),
				Args::new(operator::CloudInvites {}),
				serde_json::from_value::<Vec<operator::CloudInviteSummary>>(lists.invites.clone())
					.expect("invites"),
			);
			client.set_query_data(
				&query_scope::<operator::Waitlist>(),
				Args::new(operator::Waitlist {}),
				serde_json::from_value::<Vec<operator::WaitlistEntrySummary>>(
					lists.waitlist.clone(),
				)
				.expect("a waitlist"),
			);
			fill_pricing(client);
			client.set_query_data(
				&query_scope::<operator::PlanGrants>(),
				Args::new(operator::PlanGrants {}),
				serde_json::from_value::<Vec<operator::PlanGrantSummary>>(lists.grants.clone())
					.expect("grants"),
			);
			client.set_query_data(
				&query_scope::<billing::Plans>(),
				Args::new(billing::Plans {}),
				serde_json::from_value::<billing::PlanList>(lists.plans.clone()).expect("plans"),
			);
		}
	}
}

/// A screen, drawn.
struct Screen {
	tester: WidgetTester,
	console: Console,
	_owner: Owner,
}

impl Screen {
	fn open(route: impl Into<Route>, world: &World, width: f32) -> Self {
		Self::open_sized(route, world, width, HEIGHT)
	}

	/// Draws `route` in a window `height` tall, for a page longer than most.
	fn open_sized(route: impl Into<Route>, world: &World, width: f32, height: f32) -> Self {
		still();
		style::install(Appearance::Light);
		let owner = Owner::new();
		let route = route.into();
		let (navigation, console) = owner.with(|| {
			let client = QueryClient::new();
			client.provide();
			world.fill(&client);
			let navigation = Navigation::new(route);
			let console = Console::new(&navigation, "cloud.example.test".to_owned()).provide();
			(navigation, console)
		});
		let drawing = owner.clone();
		let tester = WidgetTester::new(
			// The tester draws again on `pump`, rather than when a signal
			// changes, so drawing tracks nothing.
			move || drawing.with(|| untrack(|| navigation.render())),
			width,
			height,
		)
		.expect("the screen draws");

		Self {
			tester,
			console,
			_owner: owner,
		}
	}

	/// Draws with `view` in place of a route's page, for states the cache
	/// can't put a page in, such as a decision already made.
	fn view(
		world: &World,
		width: f32,
		view: impl Fn(&Console, &Navigation) -> Element + 'static,
	) -> Self {
		Self::view_on(Route::Home, world, width, view)
	}

	/// Draws with `view` in place of `route`'s page, with the queries `route`
	/// asks for, such as the account page's with what only a browser offers.
	fn view_on(
		route: Route,
		world: &World,
		width: f32,
		view: impl Fn(&Console, &Navigation) -> Element + 'static,
	) -> Self {
		still();
		style::install(Appearance::Light);
		let owner = Owner::new();
		let (navigation, console) = owner.with(|| {
			let client = QueryClient::new();
			client.provide();
			world.fill(&client);
			let navigation = Navigation::new(route);
			let console = Console::new(&navigation, "cloud.example.test".to_owned()).provide();
			(navigation, console)
		});
		let drawing = owner.clone();
		let tester = WidgetTester::new(
			move || drawing.with(|| untrack(|| view(&console, &navigation))),
			width,
			HEIGHT,
		)
		.expect("the view draws");

		Self {
			tester,
			console,
			_owner: owner,
		}
	}

	fn tree(&self) -> String {
		joined_frames(&self.tester.tree())
	}

	/// What a screen reader hears, a sentence of several runs on one line.
	fn semantics(&self) -> String {
		joined_runs(&self.tester.semantics())
	}

	/// Whether the page says `words`, whatever runs it sets them in: code
	/// on chips, figures in mono, the last two words held together.
	fn says(&self, words: &str) -> bool {
		let page = self
			.semantics()
			.lines()
			.map(|line| plain_spaces(line.trim()))
			.collect::<Vec<_>>()
			.join("\n");
		page.contains(&plain_spaces(words))
	}

	/// Asserts the page says `words`: see [`Screen::says`].
	fn shows(&self, words: &str) {
		assert!(self.says(words), "{words:?} in\n{}", self.semantics());
	}

	/// Every visible piece of text with its colour, what it sits on, and the
	/// contrast between them, in `appearance`.
	fn palette(&mut self, appearance: Appearance) -> String {
		style::install(appearance);
		self.tester.pump();
		let surface = self.tester.surface();
		let paper = Color::hex(style::TOKENS[0].value(appearance)).expect("paper is a colour");
		// Each text with the turn its parent was reached in.
		let mut found: Vec<(usize, String, Color, Color)> = Vec::new();
		let mut turn = 0;
		let mut pending = surface
			.root()
			.map(|id| (id, 0, paper))
			.into_iter()
			.collect::<Vec<_>>();

		while let Some((id, parent, behind)) = pending.pop() {
			turn += 1;
			let props = surface.props(id);

			if props.hidden == Some(true) {
				continue;
			}

			let behind = props
				.background
				.filter(|color| color.0 & 0xff == 0xff)
				.unwrap_or(behind);

			if surface.kind(id) == NativeKind::Text
				&& let (Some(text), Some(color)) = (props.text.as_deref(), props.color)
				&& !text.trim().is_empty()
			{
				match found.last_mut() {
					// A sentence's runs, in one colour, on one line.
					Some((of, words, in_color, on))
						if *of == parent && (*in_color, *on) == (color, behind) =>
					{
						words.push(' ');
						words.push_str(text);
					}
					_ => found.push((parent, text.to_owned(), color, behind)),
				}
			}

			pending.extend(
				surface
					.children(id)
					.iter()
					.rev()
					.map(|&child| (child, turn, behind)),
			);
		}

		style::install(Appearance::Light);
		let mut output = String::new();

		for (_, words, color, behind) in found {
			let _ = writeln!(
				output,
				"{:<44} {} on {} {:>5.2}",
				truncate(&words),
				hex(color),
				hex(behind),
				contrast(color, behind)
			);
		}

		output
	}
}

/// `text` with its no-break spaces, written out or as `semantics` escapes
/// them, as ordinary ones.
fn plain_spaces(text: &str) -> String {
	text.replace("\\u{a0}", " ").replace('\u{a0}', " ")
}

/// The words of a line of `semantics` that is only a run of text, and its
/// indent.
fn run_of(line: &str) -> Option<(usize, String)> {
	let indent = line.len() - line.trim_start().len();
	let words = line[indent..].strip_prefix("text \"")?.strip_suffix('"')?;
	Some((indent, words.to_owned()))
}

/// `semantics` with each sentence on one line: `components::prose` and
/// `components::figured` set every word and every space of theirs as a run
/// of its own.
fn joined_runs(semantics: &str) -> String {
	let mut output: Vec<String> = Vec::new();
	let mut sentence: Option<(usize, String)> = None;
	let mut open = false;

	for line in semantics.lines() {
		let run = run_of(line);
		let space = run
			.as_ref()
			.is_some_and(|(_, words)| plain_spaces(words).trim().is_empty() && !words.is_empty());
		// "…, such as " before its code: the sentence goes on.
		let unfinished = run
			.as_ref()
			.is_some_and(|(_, words)| plain_spaces(words).ends_with(' '));

		if let (Some((indent, words)), Some((at, so_far))) = (&run, &mut sentence)
			&& indent == at
			&& (open || space || words.starts_with([';', ',', '.', ':', ')', '?']))
		{
			so_far.push_str(words);
			open = unfinished;
			continue;
		}

		if let Some((indent, words)) = sentence.take() {
			output.push(format!("{}text \"{words}\"", " ".repeat(indent)));
		}

		open = unfinished;

		match run {
			Some(run) => sentence = Some(run),
			None => output.push(line.to_owned()),
		}
	}

	if let Some((indent, words)) = sentence {
		output.push(format!("{}text \"{words}\"", " ".repeat(indent)));
	}

	output.join("\n")
}

/// The words, indent and frame (left, top, right, bottom) of a line of
/// `tree` that is a run of text.
fn framed_run(line: &str) -> Option<(usize, String, [f32; 4])> {
	let indent = line.len() - line.trim_start().len();
	let (words, rest) = line[indent..]
		.strip_prefix("text text=Some(\"")?
		.split_once("\") label=None value=None frame=(")?;
	// Only the space where a line wraps isn't visible.
	let (frame, shown) = rest.split_once(") visible=")?;

	if shown != "true enabled=true" && !plain_spaces(words).trim().is_empty() {
		return None;
	}

	let mut sides = frame.split(',');
	let mut side = || sides.next()?.parse::<f32>().ok();
	let (x, y, width, height) = (side()?, side()?, side()?, side()?);
	Some((indent, words.to_owned(), [x, y, x + width, y + height]))
}

/// `tree` with each sentence on one line, in the frame all its runs take,
/// as [`joined_runs`] does.
fn joined_frames(tree: &str) -> String {
	let written = |(indent, words, [left, top, right, bottom]): (usize, String, [f32; 4])| {
		format!(
			"{}text text=Some(\"{words}\") label=None value=None \
			 frame=({left:.1},{top:.1},{:.1},{:.1}) visible=true enabled=true",
			" ".repeat(indent),
			right - left,
			bottom - top
		)
	};
	let mut output: Vec<String> = Vec::new();
	let mut sentence: Option<(usize, String, [f32; 4])> = None;
	let mut open = false;

	for line in tree.lines() {
		let run = framed_run(line);
		let space = run.as_ref().is_some_and(|(_, words, _)| {
			plain_spaces(words).trim().is_empty() && !words.is_empty()
		});
		let unfinished = run
			.as_ref()
			.is_some_and(|(_, words, _)| plain_spaces(words).ends_with(' '));

		if let (Some((indent, words, frame)), Some((at, so_far, whole))) = (&run, &mut sentence)
			&& indent == at
			&& (open || space || words.starts_with([';', ',', '.', ':', ')', '?']))
		{
			so_far.push_str(words);

			if !space {
				*whole = [
					whole[0].min(frame[0]),
					whole[1].min(frame[1]),
					whole[2].max(frame[2]),
					whole[3].max(frame[3]),
				];
			}

			open = unfinished;
			continue;
		}

		output.extend(sentence.take().map(written));
		open = unfinished;

		match run {
			Some(run) => sentence = Some(run),
			None => output.push(line.to_owned()),
		}
	}

	output.extend(sentence.map(written));
	output.join("\n")
}

fn truncate(text: &str) -> String {
	let text: String = text.chars().take(40).collect();
	format!("{text:?}")
}

fn hex(color: Color) -> String {
	format!("#{:06x}", color.0 >> 8)
}

fn luminance(color: Color) -> f64 {
	let channel = |shift: u32| {
		let value = f64::from((color.0 >> shift) & 0xff) / 255.0;

		if value <= 0.039_28 {
			value / 12.92
		} else {
			((value + 0.055) / 1.055).powf(2.4)
		}
	};
	0.2126 * channel(24) + 0.7152 * channel(16) + 0.0722 * channel(8)
}

fn contrast(text: Color, behind: Color) -> f64 {
	let (a, b) = (luminance(text), luminance(behind));
	let (light, dark) = if a > b { (a, b) } else { (b, a) };
	(light + 0.05) / (dark + 0.05)
}

/// Checks every line of `palette` reaches 4.5:1, WCAG 2.2's minimum for
/// text, and returns it for its snapshot.
fn readable(palette: String) -> String {
	for line in palette.lines() {
		let ratio: f64 = line
			.rsplit(' ')
			.next()
			.and_then(|ratio| ratio.trim().parse().ok())
			.expect("each line ends in its contrast");
		assert!(ratio >= 4.5, "too little contrast: {line}");
	}

	palette
}

/// A screen's snapshots: its tree at both widths, what a screen reader hears,
/// and its colours in both appearances.
fn snapshot_screen(name: &str, open: impl Fn(f32) -> Screen) {
	let mut desktop = open(DESKTOP);
	let phone = open(PHONE);
	assert_snapshot!(format!("{name}_desktop"), desktop.tree());
	assert_snapshot!(format!("{name}_phone"), phone.tree());
	assert_snapshot!(format!("{name}_semantics"), desktop.semantics());
	assert_snapshot!(
		format!("{name}_light"),
		readable(desktop.palette(Appearance::Light))
	);
	assert_snapshot!(
		format!("{name}_dark"),
		readable(desktop.palette(Appearance::Dark))
	);
}

fn sign_in(next: Option<&str>) -> SignIn {
	SignIn {
		next: next.map(str::to_owned),
		via: None,
		auth: None,
		auth_error: None,
		auth_factors: None,
	}
}

fn device_request(code: &str) -> DeviceRequest {
	serde_json::from_value(json!({
		"app": { "client_id": "cli", "name": "LeptosKit CLI" },
		"scopes": [
			{ "name": "openid", "description": "Know who you are." },
			{ "name": "email", "description": "See your email address." },
			{ "name": "cloud", "description": "See your organisations and projects, ship releases and change settings." },
		],
		"user_code": code,
	}))
	.expect("a device request")
}

#[test]
fn sign_in_offers_github_first_then_an_emailed_code_then_google() {
	snapshot_screen("sign_in", |width| {
		Screen::open(sign_in(None), &World::signed_out(), width)
	});

	let screen = Screen::open(sign_in(None), &World::signed_out(), DESKTOP);
	let semantics = screen.semantics();
	let github = semantics.find("Continue with GitHub").expect("GitHub");
	let email = semantics.find("Email me a code").expect("email");
	let google = semantics.find("Google").expect("Google");
	assert!(github < email && email < google);
	// Passkeys need the browser, and wallets need one the browser offers.
	assert!(!semantics.contains("Passkey"));
	assert!(!semantics.contains("Solana wallet"));
}

#[test]
fn sign_in_shows_only_the_providers_the_server_set_up() {
	let world = World {
		providers: Vec::new(),
		..World::signed_out()
	};
	let screen = Screen::open(sign_in(None), &world, DESKTOP);
	let semantics = screen.semantics();
	assert!(!semantics.contains("Continue with GitHub"));
	assert!(!semantics.contains("Google"));
	assert!(semantics.contains("Email me a code"));
}

#[test]
fn sign_in_from_a_terminal_says_the_terminal_is_waiting_and_names_a_failed_provider() {
	let route = SignIn {
		next: Some("/device?user_code=WDJB-MJHT".to_owned()),
		via: Some("github".to_owned()),
		auth: Some("error".to_owned()),
		auth_error: Some("cancelled".to_owned()),
		auth_factors: None,
	};
	let screen = Screen::open(route, &World::signed_out(), PHONE);
	assert_snapshot!("sign_in_from_terminal_semantics", screen.semantics());
	screen.shows("Your terminal is waiting. Sign in, then approve it.");
	screen.shows(
		"GitHub didn't sign you in: the request was cancelled. Try again, or use another \
			 way.",
	);
}

#[test]
fn an_address_with_single_sign_on_continues_with_its_organisation() {
	let mut screen = Screen::open(sign_in(None), &World::signed_out(), DESKTOP);
	let flow = screen.console.sign_in;
	flow.email.set("ana@acme.example".to_owned());
	// What the lookup answers for an address at a domain Acme proved.
	flow.sso_route.set(Some(SsoRoute {
		provider: "sso-0195f1c2-4b4e-7000-8000-0000000000aa".to_owned(),
		name: "Okta".to_owned(),
		organization: "Acme".to_owned(),
		required: false,
	}));
	screen.tester.pump();
	assert_snapshot!("sign_in_sso_semantics", screen.semantics());
	let semantics = screen.semantics();
	assert!(semantics.contains("Acme signs you in with Okta."));

	assert!(!semantics.contains("Continue with GitHub"));
	let okta = semantics.find("Continue with Okta").expect("Okta");
	let code = semantics.find("Email me a code instead").expect("a code");
	assert!(okta < code, "the organisation's way comes first");

	screen
		.tester
		.tap(&Finder::label("Use a different email"))
		.expect("pressing");
	screen.tester.pump();
	assert_eq!(flow.sso_route.get_untracked(), None);
	let semantics = screen.semantics();
	assert!(semantics.contains("Continue with GitHub"));
	assert!(semantics.contains("Email me a code"));
	assert!(!semantics.contains("Continue with Okta"));
}

#[test]
fn an_organisation_that_asks_for_its_sign_on_offers_no_code() {
	let mut screen = Screen::open(sign_in(None), &World::signed_out(), DESKTOP);
	let flow = screen.console.sign_in;
	flow.email.set("ana@acme.example".to_owned());
	flow.sso_route.set(Some(SsoRoute {
		provider: "sso-0195f1c2-4b4e-7000-8000-0000000000aa".to_owned(),
		name: "Okta".to_owned(),
		organization: "Acme".to_owned(),
		required: true,
	}));
	screen.tester.pump();
	let semantics = screen.semantics();

	assert!(semantics.contains("Continue with Okta"), "{semantics}");
	assert!(semantics.contains("Use a different email"), "{semantics}");
	assert!(!semantics.contains("Email me a code"), "{semantics}");
}

#[test]
fn a_failed_single_sign_on_is_named_as_such() {
	let route = SignIn {
		next: None,
		via: Some("sso-0195f1c2-4b4e-7000-8000-0000000000aa".to_owned()),
		auth: Some("error".to_owned()),
		auth_error: Some("access_denied".to_owned()),
		auth_factors: None,
	};
	let screen = Screen::open(route, &World::signed_out(), DESKTOP);
	screen.shows(
		"Single sign-on didn't sign you in: the request was cancelled. Try again, or use \
			 another way.",
	);
}

#[test]
fn an_address_is_checked_before_a_code_is_sent() {
	let mut screen = Screen::open(sign_in(None), &World::signed_out(), DESKTOP);
	screen
		.tester
		.enter_text(&Finder::label("Email"), "ana")
		.expect("typing");
	screen
		.tester
		.tap(&Finder::label("Email me a code"))
		.expect("pressing");
	screen.shows("That doesn't look like an email address.");
	assert!(!screen.console.sign_in.send.is_pending());
}

#[test]
fn the_code_sheet_says_where_the_code_went() {
	snapshot_screen("sign_in_email", |width| {
		Screen::open(
			SignInEmail {
				to: Some("ana@example.com".to_owned()),
				next: None,
			},
			&World::signed_out(),
			width,
		)
	});
}

#[test]
fn welcome_greets_a_new_account_and_asks_one_question() {
	snapshot_screen("welcome", |width| {
		Screen::open(Route::Welcome, &World::ana(Vec::new()), width)
	});
}

#[test]
fn device_asks_whether_the_terminal_shows_the_code() {
	let world = World {
		device: Some(device_request("WDJB-MJHT")),
		..World::ana(Vec::new())
	};
	snapshot_screen("device", |width| {
		Screen::open(
			Device {
				user_code: Some("wdjb-mjht".to_owned()),
			},
			&world,
			width,
		)
	});
	let screen = Screen::open(
		Device {
			user_code: Some("WDJBMJHT".to_owned()),
		},
		&world,
		DESKTOP,
	);
	let code = screen
		.tester
		.find(&Finder::test_id("device-code"))
		.expect("the code");
	assert_eq!(
		code.props.accessibility_label.as_deref(),
		Some("W D J B, M J H T")
	);
	screen.shows("Your account is ready.");
}

#[test]
fn device_without_a_code_asks_for_one() {
	let screen = Screen::open(Device { user_code: None }, &World::ana(Vec::new()), PHONE);
	assert_snapshot!("device_enter_semantics", screen.semantics());
}

fn shared_review(at: &str) -> Review {
	Review {
		at: Some(at.to_owned()),
		organization: Some("acme".to_owned()),
		project: Some("web".to_owned()),
		version: None,
	}
}

#[test]
fn a_shared_review_asks_before_it_opens() {
	let world = World::ana(Vec::new());
	snapshot_screen("review", |width| {
		Screen::open(shared_review("r-abcdefghij234567klmn"), &world, width)
	});
}

#[test]
fn a_shared_review_says_why_it_does_not_open() {
	let refused = Screen::view(&World::ana(Vec::new()), PHONE, |console, navigation| {
		review::view(
			console,
			navigation,
			&review::ReviewSheet {
				open: OpenReview {
					review: "r-abcdefghij234567klmn".to_owned(),
					organization: None,
					project: None,
					version: None,
				},
				email: None,
				opening: false,
				problem: Some("This cloud doesn't share reviews.".to_owned()),
			},
		)
	});
	refused.shows("This cloud doesn't share reviews.");
	refused.shows("It opens for the person who shares it.");
	refused.shows("You're signed in. The review learns that it's you.");
}

#[test]
fn an_address_that_names_no_review_opens_none() {
	for at in ["www", "r-", "https://example.com"] {
		let screen = Screen::open(shared_review(at), &World::ana(Vec::new()), PHONE);
		screen.shows("There's no review here.");
	}
}

#[test]
fn device_after_a_decision() {
	let world = World::ana(vec![project("notes", "notes")]);
	let approved = Screen::view(&world, PHONE, |console, navigation| {
		leptoskit_cloud_app::screens::device::view(
			console,
			navigation,
			&DeviceSheet::Approved {
				organization: Some("ana".to_owned()),
				has_projects: true,
			},
		)
	});
	assert_snapshot!("device_approved_semantics", approved.semantics());
	let denied = Screen::view(&world, PHONE, |console, navigation| {
		leptoskit_cloud_app::screens::device::view(console, navigation, &DeviceSheet::Denied)
	});
	assert_snapshot!("device_denied_semantics", denied.semantics());
	let expired = Screen::view(&world, PHONE, |console, navigation| {
		leptoskit_cloud_app::screens::device::view(
			console,
			navigation,
			&DeviceSheet::Expired {
				code: "WDJB-MJHT".to_owned(),
			},
		)
	});
	assert_snapshot!("device_expired_semantics", expired.semantics());
}

#[test]
fn projects_are_cards_with_workings() {
	let world = World::ana(vec![project("notes", "notes"), project("blog", "Blog")]);
	snapshot_screen("projects", |width| {
		Screen::open(
			Org {
				org: "ana".to_owned(),
			},
			&world,
			width,
		)
	});

	let mut screen = Screen::open(
		Org {
			org: "ana".to_owned(),
		},
		&world,
		DESKTOP,
	);
	assert!(
		screen
			.tester
			.find(&Finder::label("Workings: notes"))
			.is_ok(),
		"each card has its own mint tab"
	);
	screen
		.tester
		.tap(&Finder::label("Workings: Blog"))
		.expect("the mint tab turns its card");
	screen.tester.pump();
	screen.shows("heading(2) \"Workings: Blog\"");
	assert!(
		!screen.says("heading(2) \"Workings: notes\""),
		"the other card stays on its front"
	);
	screen
		.tester
		.tap(&Finder::label("Turn back: Blog"))
		.expect("the card turns back");
	screen.tester.pump();

	assert!(
		!screen.says("heading(2) \"Workings: Blog\""),
		"the card is on its front again"
	);
}

#[test]
fn an_organisation_with_no_projects_offers_three_ways_in() {
	snapshot_screen("projects_empty", |width| {
		Screen::open(
			Org {
				org: "ana".to_owned(),
			},
			&World::ana(Vec::new()),
			width,
		)
	});
}

#[test]
fn a_new_team_says_how_to_bring_a_project_that_is_already_yours() {
	const BRING: &str = "Have a project of your own already? Move it here from its Settings";

	let open = |org: &str| {
		let world = World {
			me: Some(me(&[
				organization("ana", "ana", true, "owner"),
				organization("acme", "Acme", false, "owner"),
			])),
			projects: Some((org.to_owned(), Vec::new())),
			..World::ana(Vec::new())
		};
		Screen::open(
			Org {
				org: org.to_owned(),
			},
			&world,
			DESKTOP,
		)
	};
	assert_eq!(href(&open("acme"), BRING), "/ana");
	assert!(
		!open("ana").says(BRING),
		"there's nothing to bring to your own organisation"
	);
}

#[test]
fn an_organisation_you_cannot_see_is_not_there() {
	let screen = Screen::open(
		Org {
			org: "acme".to_owned(),
		},
		&World::ana(Vec::new()),
		DESKTOP,
	);
	screen.shows("There's no organisation at /acme, or you can't see it.");
}

#[test]
fn organizations_lists_each_with_your_role_and_its_plan() {
	let organizations = vec![
		organization("ana", "ana", true, "owner"),
		organization("acme", "Acme", false, "developer"),
	];
	let world = World {
		me: Some(me(&organizations)),
		organizations: Some(organizations),
		..World::ana(Vec::new())
	};
	snapshot_screen("organizations", |width| {
		Screen::open(Route::Organizations, &world, width)
	});
}

#[test]
fn the_organisation_switch_shows_only_with_more_than_one() {
	let one = Screen::open(
		Org {
			org: "ana".to_owned(),
		},
		&World::ana(Vec::new()),
		DESKTOP,
	);
	assert!(!one.semantics().contains("Your organisations"));

	let world = World {
		me: Some(me(&[
			organization("ana", "ana", true, "owner"),
			organization("acme", "Acme", false, "developer"),
		])),
		..World::ana(Vec::new())
	};
	let two = Screen::open(
		Org {
			org: "ana".to_owned(),
		},
		&world,
		DESKTOP,
	);
	assert!(two.semantics().contains("Your organisations"));
}

#[test]
fn a_new_organisations_slug_is_checked_as_it_is_typed() {
	let world = World {
		organizations: Some(vec![organization("ana", "ana", true, "owner")]),
		..World::ana(Vec::new())
	};
	let mut screen = Screen::open(Route::Organizations, &world, DESKTOP);
	screen
		.tester
		.tap(&Finder::label("New organisation"))
		.expect("opening the form");
	screen
		.tester
		.enter_text(&Finder::label("Name"), "Acme Labs")
		.expect("naming it");
	screen.shows("its address is then /acme-labs.");
	screen
		.tester
		.enter_text(&Finder::label("Slug"), "device")
		.expect("typing a slug");
	screen.shows("That slug is one of the console's own addresses");
}

/// What the account panel lists for Ana: one address, GitHub to connect,
/// two passkeys and no authenticator app, this browser and the CLI on her
/// laptop, and her last sign-in.
fn fill_account(client: &QueryClient) {
	use leptoskit::auth::ActivityQuery;
	use leptoskit::auth::client;

	client.set_query_data(
		&client::emails(),
		(),
		serde_json::from_value(json!([{
			"id": "00000000-0000-4000-8000-0000000000a1",
			"email": "ana@example.com",
			"primary": true,
			"verified_at": "2026-11-18T09:00:00Z",
			"created_at": "2026-11-18T09:00:00Z",
		}]))
		.expect("an account fixture"),
	);
	client.set_query_data(&client::identities(), (), Vec::new());
	// The CLI, signed in with a code: it's an app that uses the account.
	client.set_query_data(
		&leptoskit::idp::client::connected_apps(),
		(),
		serde_json::from_value(json!([{
			"app": { "client_id": "lk-cli", "name": "LeptosKit CLI" },
			"scopes": [
				{ "name": "openid", "description": "Sign you in with your account." },
				{ "name": "email", "description": "See your email address." },
				{
					"name": "cloud",
					"description": "Act as you in the cloud: see and change your organisations, \
									projects, environments, and tokens.",
				},
			],
			"connected_at": "2026-11-18T09:05:00Z",
			"last_used_at": "2026-12-03T17:00:00Z",
		}]))
		.expect("an account fixture"),
	);
	client.set_query_data(&client::merge_offer(), (), None);
	client.set_query_data(&client::wallets(), (), Vec::new());
	client.set_query_data(
		&client::mfa(),
		(),
		serde_json::from_value(json!({
			"totp": false,
			"recovery_codes": 0,
			"passkeys": 2,
			"required": false,
			"password": false,
			"default_factor": "passkey",
		}))
		.expect("an account fixture"),
	);
	client.set_query_data(
		&client::password_settings(),
		(),
		serde_json::from_value(json!({ "enabled": false, "min_length": 8, "max_length": 64 }))
			.expect("an account fixture"),
	);
	client.set_query_data(
		&client::passkeys(),
		(),
		serde_json::from_value(json!([
			{
				"id": "00000000-0000-4000-8000-0000000000b1",
				"name": "iCloud Keychain",
				"backed_up": true,
				"created_at": "2026-11-18T09:00:00Z",
				"last_used_at": "2026-11-20T09:00:00Z",
			},
			{
				"id": "00000000-0000-4000-8000-0000000000b2",
				"name": "YubiKey 5",
				"backed_up": false,
				"created_at": "2026-11-19T09:00:00Z",
				"last_used_at": null,
			},
		]))
		.expect("an account fixture"),
	);

	let mut browser = serde_json::to_value(session()).expect("a session");
	browser["current"] = json!(true);
	browser["browser"] = json!("Firefox");
	browser["browser_version"] = json!("133.0");
	browser["os"] = json!("macOS");
	browser["kind"] = json!("desktop");
	let mut cli = serde_json::to_value(session()).expect("a session");
	cli["id"] = json!("00000000-0000-4000-8000-000000000003");
	cli["device"] = json!("lk cloud 0.9.0 on ana-mbp");
	cli["last_seen_at"] = json!("2026-11-20T12:00:00Z");
	cli["current"] = json!(false);
	client.set_query_data(
		&client::devices(),
		(),
		serde_json::from_value(json!([browser, cli])).expect("devices"),
	);
	client.set_query_data(
		&client::activity(),
		ActivityQuery::default(),
		serde_json::from_value(json!([{
			"id": "00000000-0000-4000-8000-0000000000e1",
			"kind": "signed_in",
			"detail": null,
			"at": "2026-11-18T09:00:00Z",
			"browser": "Firefox",
			"browser_version": "133.0",
			"os": "macOS",
			"ip_address": null,
			"place": null,
		}]))
		.expect("an account fixture"),
	);
}

fn ana_s_account() -> World {
	World {
		account: true,
		..World::ana(Vec::new())
	}
}

#[test]
fn account_is_the_drop_in_panel_in_the_console_s_look() {
	snapshot_screen("account", |width| {
		Screen::open(Route::Account, &ana_s_account(), width)
	});

	let screen = Screen::open(Route::Account, &ana_s_account(), DESKTOP);
	let semantics = screen.semantics();
	// The username comes first on Profile, then the addresses.
	let username = semantics
		.find("heading(3) \"Username\"")
		.expect("the username");
	let addresses = semantics
		.find("ana@example.com")
		.expect("the email addresses");
	assert!(username < addresses, "{semantics}");
	assert!(semantics.contains("button \"Sign out\""), "{semantics}");
}

#[test]
fn account_s_security_page_lists_passkeys_and_where_you_re_signed_in() {
	let security = |width| {
		let mut screen = Screen::open(Route::Account, &ana_s_account(), width);
		screen
			.tester
			.tap(&Finder::text("Security"))
			.expect("the Security page");
		screen
	};
	snapshot_screen("account_security", security);

	let semantics = security(DESKTOP).semantics();
	for shown in [
		"iCloud Keychain",
		"YubiKey 5",
		"lk cloud 0.9.0 on ana-mbp",
		"button \"Disconnect LeptosKit CLI\"",
		"button \"Delete account\"",
	] {
		assert!(semantics.contains(shown), "{shown} in {semantics}");
	}
}

#[test]
fn the_passkey_rename_action_has_a_44px_touch_target_on_phones() {
	let mut screen = Screen::open(Route::Account, &ana_s_account(), PHONE);
	screen
		.tester
		.tap(&Finder::text("Security"))
		.expect("the Security page");

	let frame = screen
		.tester
		.find(&Finder::role(NativeKind::Button, "Rename iCloud Keychain"))
		.expect("the passkey rename button")
		.frame;

	// The words are one line on the coral rule, and the browser's target
	// reaches 13px past them above and below (`style::document_css`).
	assert!(
		style::document_css().contains(
			r#"[class~="border-b-2"]::after{content:"";position:absolute;left:0;right:0;top:-13px;bottom:-13px}"#
		),
		"a drop-in's link reaches past its words"
	);
	assert!(
		frame.width >= 44.0 && frame.height + 26.0 >= 44.0,
		"the passkey rename target is at least 44px on each side: {frame:?}"
	);
}

/// Sends `event` to the widget labelled or reading `name`, as a backend
/// would, so it bubbles through what holds it, and pumps.
fn send(screen: &mut Screen, name: &str, event: &NativeEvent) {
	let surface = screen.tester.surface();
	let mut pending: Vec<_> = surface.root().into_iter().collect();
	let mut found = None;

	while let Some(id) = pending.pop() {
		let props = surface.props(id);

		if props.accessibility_label.as_deref() == Some(name) || props.text.as_deref() == Some(name)
		{
			found = Some(id);
			break;
		}

		pending.extend(surface.children(id).iter().copied());
	}

	let id = found.unwrap_or_else(|| panic!("no {name:?} in\n{}", screen.semantics()));
	surface.dispatch_event(id, event);
	screen.tester.pump();
}

#[test]
fn keys_pressed_in_the_account_panel_stay_in_it() {
	let mut screen = Screen::open(Route::Account, &ana_s_account(), DESKTOP);

	// Focus in the panel: "W" is the panel's, not the cards'.
	send(&mut screen, "Security", &NativeEvent::Focus);
	assert!(screen.console.typing.get_untracked());
	assert!(
		screen
			.tester
			.press_key(&Finder::text("Security"), KeyPress::new("W"))
			.is_err(),
		"nothing takes the key"
	);

	// Focus gone: the console's keys are back.
	send(&mut screen, "Security", &NativeEvent::Blur);
	assert!(!screen.console.typing.get_untracked());
}

#[test]
fn the_username_is_changed_in_place_and_says_what_moves() {
	let mut screen = Screen::open(Route::Account, &ana_s_account(), DESKTOP);
	assert!(
		screen
			.semantics()
			.contains("text \"ana\"\n    button \"Edit username\""),
		"{}",
		screen.semantics()
	);
	screen
		.tester
		.tap(&Finder::label("Edit username"))
		.expect("opening the field");
	assert_snapshot!("account_username_editing_semantics", screen.semantics());

	screen
		.tester
		.enter_text(&Finder::label("Username"), "device")
		.expect("typing a username");
	screen.shows("That slug is one of the console's own addresses");

	screen
		.tester
		.enter_text(&Finder::label("Username"), "bob")
		.expect("typing another");
	screen
		.shows("Your console address becomes cloud.example.test/bob, and commands take --org bob");
	// The server's answer to saving a username in use.
	screen.console.username.problem.set(Some(refusal(
		"bob",
		"slug_taken: `bob` is taken; choose another",
	)));
	screen.tester.pump();
	screen.shows("bob is taken; choose another.");

	screen
		.tester
		.tap(&Finder::label("Cancel"))
		.expect("closing the field");
	assert!(screen.semantics().contains("button \"Edit username\""));
	assert_eq!(screen.console.username.problem.get_untracked(), None);
}

#[test]
fn the_username_s_edit_sits_beside_it_and_its_field_has_save_and_cancel_under_it() {
	for width in [PHONE, DESKTOP] {
		let mut screen = Screen::open(Route::Account, &ana_s_account(), width);
		let edit = screen
			.tester
			.find(&Finder::label("Edit username"))
			.expect("Edit")
			.frame;
		// The top bar names the organisation too; the value is the "ana"
		// nearest Edit.
		let value = screen
			.tester
			.find_all(&Finder::text("ana"))
			.into_iter()
			.map(|widget| widget.frame)
			.min_by(|a, b| (a.y - edit.y).abs().total_cmp(&(b.y - edit.y).abs()))
			.expect("the value");
		assert!(
			value.y > edit.y && value.y + value.height < edit.y + edit.height && value.x < edit.x,
			"{value:?} on {edit:?}'s line, before it"
		);

		screen
			.tester
			.tap(&Finder::label("Edit username"))
			.expect("opening the field");
		buttons_sit_under(&screen, "Username", "Save");
	}
}

#[test]
fn a_member_sees_their_username_without_changing_it() {
	let world = World {
		me: Some(me(&[organization("ana", "ana", true, "admin")])),
		..World::ana(Vec::new())
	};
	let screen = Screen::open(Route::Account, &world, DESKTOP);
	assert!(screen.semantics().contains("text \"ana\""));
	assert!(!screen.semantics().contains("Edit username"));
}

#[test]
fn signed_out_console_pages_offer_to_sign_in_and_come_back() {
	let screen = Screen::open(Route::Account, &World::signed_out(), DESKTOP);
	assert_snapshot!("signed_out_semantics", screen.semantics());
}

#[test]
fn an_unknown_address_is_not_found() {
	let screen = Screen::open(
		Route::parse("/ana/notes/production/42").expect("any address parses"),
		&World::ana(Vec::new()),
		DESKTOP,
	);
	assert_snapshot!("not_found_semantics", screen.semantics());
}

#[test]
fn chips_say_only_what_the_console_knows() {
	let chips = Screen::view(&World::ana(Vec::new()), DESKTOP, |_, _| {
		View()
			.children(
				ShippingChip {
					in_flight: InFlight::NotAvailable,
				}
				.build(),
			)
			.children(
				ShippingChip {
					in_flight: InFlight::Releases(vec![ShippingRelease {
						project: "notes".to_owned(),
						number: 42,
						stage: "Building 1:12".to_owned(),
						href: "/ana/notes/production/42".to_owned(),
					}]),
				}
				.build(),
			)
			.child(
				CostMeter {
					plan: "hobby".to_owned(),
					spend: Spend::NotAvailable,
					href: None,
					current: false,
				}
				.build(),
			)
			.child(
				CostMeter {
					plan: "pro".to_owned(),
					spend: Spend::Known {
						spent_cents: 412,
						cap_cents: 2000,
						forecast_cents: 2400,
					},
					href: Some("/acme/settings/billing".to_owned()),
					current: false,
				}
				.build(),
			)
			.child(
				OfflineChip {
					connection: Connection::Reconnecting {
						next_in: std::time::Duration::from_secs(8),
					},
				}
				.build(),
			)
			.child(
				OfflineChip {
					connection: Connection::Fine,
				}
				.build(),
			)
	});
	assert_snapshot!("chips_semantics", chips.semantics());
}

#[test]
fn the_top_bar_switches_between_light_and_dark() {
	let mut screen = Screen::open(Route::Account, &World::ana(Vec::new()), DESKTOP);
	assert!(
		screen.semantics().contains("Switch to dark appearance"),
		"{}",
		screen.semantics()
	);

	// The device's setting is the browser's to know; here it's light, so one
	// press shows dark and the next shows light, and the name follows.
	screen
		.tester
		.tap(&Finder::label("Switch to dark appearance"))
		.expect("switching to dark");
	assert_eq!(
		leptoskit::appearance::get_untracked(),
		AppearanceChoice::Dark
	);
	screen.tester.pump();
	screen
		.tester
		.tap(&Finder::label("Switch to light appearance"))
		.expect("switching to light");
	assert_eq!(
		leptoskit::appearance::get_untracked(),
		AppearanceChoice::Light
	);
}

#[test]
fn copying_a_command_says_so_and_is_announced() {
	let mut screen = Screen::view(&World::ana(Vec::new()), DESKTOP, |console, _| {
		CommandBlock {
			commands: vec!["lk cloud login".to_owned(), "lk cloud launch".to_owned()],
		}
		.build(console.copied)
	});
	screen
		.tester
		.tap(&Finder::label("Copy lk cloud login and lk cloud launch"))
		.expect("copying");
	screen.shows("Copied");
	assert!(screen.semantics().contains("Copied to the clipboard."));
}

#[test]
fn a_qr_code_is_drawn_from_its_link_and_shows_the_link() {
	let screen = Screen::view(&World::ana(Vec::new()), PHONE, |_, _| {
		QrCode {
			url: "https://cloud.example.test/device?user_code=WDJB-MJHT".to_owned(),
			label: "QR code to approve on your phone".to_owned(),
		}
		.build()
	});
	screen
		.tester
		.find(&Finder::label("QR code to approve on your phone"))
		.expect("the code");
	screen.shows("https://cloud.example.test/device?user_code=WDJB-MJHT");
}

#[test]
fn w_turns_the_focused_card_shift_w_turns_them_all_and_escape_turns_them_back() {
	still();
	let owner = Owner::new();
	owner.with(|| {
		let turned = Turned::new();
		assert!(!turned.turn_focused(), "nothing is focused");
		turned.focus(Some("project-notes"));
		assert!(turned.turn_focused());
		assert!(turned.is_turned("project-notes"));
		assert!(!turned.is_turned("project-blog"));
		turned.turn_all();
		assert!(turned.is_turned("project-blog"));
		assert!(turned.turn_back_all());
		assert!(!turned.is_turned("project-notes"));
		assert!(!turned.is_turned("project-blog"));
		assert!(!turned.turn_back_all(), "nothing left to turn back");
	});
}

fn acme_on_pro(role: &str, usage: serde_json::Value) -> World {
	let mut acme = organization("acme", "Acme", false, role);
	"pro".clone_into(&mut acme.plan);
	World {
		signed_in: true,
		providers: providers(),
		me: Some(me(&[organization("ana", "ana", true, "owner"), acme])),
		projects: Some(("acme".to_owned(), vec![project("notes", "notes")])),
		billing: Some((
			"acme".to_owned(),
			json!({
				"plan": "pro",
				"payments": true,
				"sold": ["pro", "scale"],
				"status": "active",
				"period_end": "2026-12-01T00:00:00Z",
				"cancel_at_period_end": false,
			}),
			json!({
				"currency": "usd",
				"plans": [
					{"id": "hobby", "name": "Hobby", "monthly": 0, "included_usage": 0, "allowances": [], "limits": {"organizations": 1, "projects": 3, "custom_domains": 0}, "spend_cap": 0},
					{"id": "pro", "name": "Pro", "monthly": 2000, "included_usage": 2000, "allowances": [], "limits": {"organizations": null, "projects": null, "custom_domains": 10}, "spend_cap": 5000},
				],
				"prices": [],
			}),
			usage,
		)),
		..World::default()
	}
}

fn billing_route() -> leptoskit_cloud_app::routes::OrgBilling {
	leptoskit_cloud_app::routes::OrgBilling {
		org: "acme".to_owned(),
	}
}

#[test]
fn billing_shows_the_plan_the_cap_and_this_months_receipt() {
	let world = acme_on_pro(
		"owner",
		json!({
			"period": "2026-11",
			"plan": "pro",
			"quantities": [],
			"cost": {"kind": "bill", "currency": "usd", "plan_price": 2000, "lines": [
				{"meter": "build_minutes_linux", "quantity": 240, "allowance": 0, "billable": 240, "amount": 120},
				{"meter": "egress_gb", "quantity": 12, "allowance": 100, "billable": 0, "amount": 0},
			], "usage": 120, "included": 120, "total": 2000, "over": 0, "spend_cap": 5000, "own_spend_cap": false, "cap_reached": false, "unpriced": []},
			"projects": [],
		}),
	);
	snapshot_screen("billing", |width| {
		Screen::open(billing_route(), &world, width)
	});
	let screen = Screen::open(billing_route(), &world, DESKTOP);
	screen.shows("Pro, $20.00 a month");
	screen.shows("of usage included each month");
	screen.shows("Usage beyond the plan stops at $50.00 a month, the plan's cap.");
	screen.shows("November 2026 so far");
	screen.shows("Payment and invoices");
}

#[test]
fn billing_without_prices_says_usage_is_not_priced() {
	let world = acme_on_pro(
		"billing",
		json!({
			"period": "2026-11",
			"plan": "pro",
			"quantities": [{"meter": "build_minutes_linux", "quantity": 1140}],
			"cost": {"kind": "unpriced", "reason": "this cloud has no price catalogue."},
			"projects": [],
		}),
	);
	let screen = Screen::open(billing_route(), &world, DESKTOP);
	screen.shows("Usage isn't priced here: this cloud has no price catalogue.");
	screen.shows("1,140");
	screen.shows("This cloud has no prices for the plan, so a cap would limit nothing.");
}

#[test]
fn billing_is_for_owners_and_billing_members() {
	let world = acme_on_pro("developer", json!({}));
	let world = World {
		billing: None,
		..world
	};
	let screen = Screen::open(billing_route(), &world, DESKTOP);
	screen.shows(
		"Owners, admins and billing members see the usage; owners and billing members change the plan.",
	);
	assert!(
		!screen.says("Payment and invoices"),
		"and nothing that changes billing"
	);
	assert!(!screen.says("Spend cap"), "or reads it");
}

#[test]
fn billing_shows_solana_subscription_without_stripe_portal() {
	let mut acme = organization("acme", "Acme", false, "owner");
	"pro".clone_into(&mut acme.plan);
	let plans = json!({
		"currency": "usd",
		"plans": [
			{"id": "hobby", "name": "Hobby", "monthly": 0, "included_usage": 0, "allowances": [], "limits": {"organizations": 1, "projects": 3, "custom_domains": 0}, "spend_cap": 0},
			{"id": "pro", "name": "Pro", "monthly": 2000, "included_usage": 2000, "allowances": [], "limits": {"organizations": null, "projects": null, "custom_domains": 10}, "spend_cap": 5000},
		],
		"prices": [],
	});
	let usage = json!({
		"period": "2026-11",
		"plan": "pro",
		"quantities": [],
		"cost": {"kind": "unpriced", "reason": "no prices"},
		"projects": [],
	});
	let active_world = World {
		signed_in: true,
		providers: providers(),
		me: Some(me(&[organization("ana", "ana", true, "owner"), acme])),
		projects: Some(("acme".to_owned(), vec![project("notes", "notes")])),
		billing: Some((
			"acme".to_owned(),
			json!({
				"plan": "pro",
				"payments": true,
				"sold": ["pro"],
				"status": "active",
				"period_end": "2026-12-01T00:00:00Z",
				"cancel_at_period_end": false,
				"provider": "solana",
				"solana_payments": true,
				"solana_sold": [{
					"plan": "pro",
					"plan_pda": "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T",
					"plan_id": 1,
					"mint": "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU",
					"amount": 29_000_000,
					"period_hours": 720
				}],
				"solana": {
					"cluster": "devnet",
					"program_id": "De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44",
					"subscriber": "11111111111111111111111111111111",
					"plan_pda": "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T",
					"delegation_pda": "7EcDhSYGxXyscszYEp35KHN8vvw3svAuLKTzXwCFLtV",
					"authority_pda": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
					"mint": "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU",
				},
			}),
			plans.clone(),
			usage.clone(),
		)),
		..World::default()
	};
	let screen = Screen::open(billing_route(), &active_world, DESKTOP);
	screen.shows("Paid with Solana Subscriptions (devnet)");
	screen.shows("Subscriber");
	screen.shows("11111111111111111111111111111111");

	screen.shows("7EcDhSYGxXyscszYEp35KHN8vvw3svAuLKTzXwCFLtV");
	screen.shows("lk cloud billing solana cancel --org acme");
	assert!(
		!screen.says("Payment and invoices"),
		"never shows Stripe portal for a Solana subscription"
	);

	// A Hobby org on a Solana-enabled cloud sees the CLI onboarding hint.
	let hobby_world = World {
		signed_in: true,
		providers: providers(),
		me: Some(me(&[
			organization("ana", "ana", true, "owner"),
			organization("acme", "Acme", false, "owner"),
		])),
		projects: Some(("acme".to_owned(), vec![project("notes", "notes")])),
		billing: Some((
			"acme".to_owned(),
			json!({
				"plan": "hobby",
				"payments": false,
				"sold": [],
				"status": null,
				"period_end": null,
				"cancel_at_period_end": false,
				"solana_payments": true,
				"solana_sold": [{
					"plan": "pro",
					"plan_pda": "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T",
					"plan_id": 1,
					"mint": "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU",
					"amount": 29_000_000,
					"period_hours": 720
				}],
			}),
			plans,
			usage,
		)),
		..World::default()
	};
	let hobby = Screen::open(billing_route(), &hobby_world, DESKTOP);
	hobby.shows("Or pay on chain with Solana Subscriptions: Pro (720h)");
	hobby.shows("lk cloud billing solana prepare --plan pro --wallet <pubkey> --org acme");
	assert!(
		!hobby.says("Pay with Phantom (Solana)"),
		"no 1-click wallet button when no browser wallets are detected"
	);
}

#[test]
fn invite_redemption_screen_renders_at_phone_and_desktop_in_both_appearances() {
	let world = World {
		signed_in: true,
		providers: providers(),
		me: Some(me_unadmitted()),
		..World::default()
	};
	snapshot_screen("invite", |width| {
		Screen::open(Invitations { code: None }, &world, width)
	});

	let mut screen = Screen::open(Invitations { code: None }, &world, DESKTOP);
	screen.shows("heading(1) \"Enter your invite code\"");
	screen.shows("lk cloud invite redeem <code>");
	screen.shows("Sign out");

	// Submitting without a code shows an accessible inline error.
	screen
		.tester
		.tap(&Finder::label("Redeem invite"))
		.expect("tap redeem");
	screen.shows("Enter your invite code.");
}

#[test]
fn unadmitted_account_is_gated_to_invite_screen_on_console_and_welcome_routes() {
	let world = World {
		signed_in: true,
		providers: providers(),
		me: Some(me_unadmitted()),
		..World::default()
	};

	for route in [Route::Organizations, Route::Welcome, Route::Account] {
		let screen = Screen::open(route, &world, DESKTOP);
		screen.shows("heading(1) \"Enter your invite code\"");
		screen.shows("Sign out");
	}
}

#[test]
fn billing_offers_one_click_solana_wallet_subscribe_when_wallets_detected() {
	let plans = json!({
		"currency": "usd",
		"plans": [
			{"id": "hobby", "name": "Hobby", "monthly": 0, "included_usage": 0, "allowances": [], "limits": {"organizations": 1, "projects": 3, "custom_domains": 0}, "spend_cap": 0},
			{"id": "pro", "name": "Pro", "monthly": 2000, "included_usage": 2000, "allowances": [], "limits": {"organizations": null, "projects": null, "custom_domains": 10}, "spend_cap": 5000},
		],
		"prices": [],
	});
	let usage = json!({
		"period": "2026-11",
		"plan": "hobby",
		"quantities": [],
		"cost": {"kind": "unpriced", "reason": "no prices"},
		"projects": [],
	});
	let wallets = vec![
		WalletApp {
			name: "Phantom".to_owned(),
			icon: String::new(),
			sign_in: true,
		},
		WalletApp {
			name: "Solflare".to_owned(),
			icon: String::new(),
			sign_in: true,
		},
	];
	let world = World {
		signed_in: true,
		providers: providers(),
		wallet_apps: Some(wallets),
		me: Some(me(&[
			organization("ana", "ana", true, "owner"),
			organization("acme", "Acme", false, "owner"),
		])),
		projects: Some(("acme".to_owned(), vec![project("notes", "notes")])),
		billing: Some((
			"acme".to_owned(),
			json!({
				"plan": "hobby",
				"payments": false,
				"sold": [],
				"status": null,
				"period_end": null,
				"cancel_at_period_end": false,
				"solana_payments": true,
				"solana_sold": [{
					"plan": "pro",
					"plan_pda": "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T",
					"plan_id": 1,
					"mint": "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU",
					"amount": 29_000_000,
					"period_hours": 720
				}],
			}),
			plans,
			usage,
		)),
		..World::default()
	};

	snapshot_screen("billing_solana_wallets", |width| {
		Screen::open(billing_route(), &world, width)
	});

	let mut screen = Screen::open(billing_route(), &world, DESKTOP);
	screen.shows("Pay with Phantom (Solana)");
	screen.shows("lk cloud billing solana prepare --plan pro --wallet <pubkey> --org acme");

	// Selecting another detected wallet switches the 1-click button label.
	screen
		.tester
		.tap(&Finder::label("Solflare"))
		.expect("select Solflare");
	screen.shows("Pay with Solflare (Solana)");
}

#[test]
fn billing_offers_one_click_solana_cancel_and_resume_when_wallets_detected() {
	let mut acme = organization("acme", "Acme", false, "owner");
	"pro".clone_into(&mut acme.plan);
	let plans = json!({
		"currency": "usd",
		"plans": [
			{"id": "hobby", "name": "Hobby", "monthly": 0, "included_usage": 0, "allowances": [], "limits": {"organizations": 1, "projects": 3, "custom_domains": 0}, "spend_cap": 0},
			{"id": "pro", "name": "Pro", "monthly": 2000, "included_usage": 2000, "allowances": [], "limits": {"organizations": null, "projects": null, "custom_domains": 10}, "spend_cap": 5000},
		],
		"prices": [],
	});
	let usage = json!({
		"period": "2026-11",
		"plan": "pro",
		"quantities": [],
		"cost": {"kind": "unpriced", "reason": "no prices"},
		"projects": [],
	});
	let make_world = |cancel_at_period_end: bool| World {
		signed_in: true,
		providers: providers(),
		wallet_apps: Some(vec![WalletApp {
			name: "Phantom".to_owned(),
			icon: String::new(),
			sign_in: true,
		}]),
		me: Some(me(&[
			organization("ana", "ana", true, "owner"),
			acme.clone(),
		])),
		projects: Some(("acme".to_owned(), vec![project("notes", "notes")])),
		billing: Some((
			"acme".to_owned(),
			json!({
				"plan": "pro",
				"payments": true,
				"sold": ["pro"],
				"status": "active",
				"period_end": "2026-12-01T00:00:00Z",
				"cancel_at_period_end": cancel_at_period_end,
				"provider": "solana",
				"solana_payments": true,
				"solana_sold": [{
					"plan": "pro",
					"plan_pda": "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T",
					"plan_id": 1,
					"mint": "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU",
					"amount": 29_000_000,
					"period_hours": 720
				}],
				"solana": {
					"cluster": "devnet",
					"program_id": "De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44",
					"subscriber": "11111111111111111111111111111111",
					"plan_pda": "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T",
					"delegation_pda": "7EcDhSYGxXyscszYEp35KHN8vvw3svAuLKTzXwCFLtV",
					"authority_pda": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
					"mint": "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU",
				},
			}),
			plans.clone(),
			usage.clone(),
		)),
		..World::default()
	};

	let active = Screen::open(billing_route(), &make_world(false), DESKTOP);
	active.shows("Cancel on Solana");
	active.shows("lk cloud billing solana cancel --org acme --url https://cloud.example.test");

	let cancelling = Screen::open(billing_route(), &make_world(true), DESKTOP);
	cancelling.shows("Resume on Solana");
	cancelling.shows("lk cloud billing solana resume --org acme --url https://cloud.example.test");
}

/// Asserts a field being edited takes its row's full width, with `save` and
/// then "Cancel" on one line under it.
fn buttons_sit_under(screen: &Screen, field: &str, save: &str) {
	let find = |label: &str| {
		screen
			.tester
			.find(&Finder::label(label))
			.unwrap_or_else(|error| panic!("{label}: {error}"))
			.frame
	};
	let (field, save, cancel) = (find(field), find(save), find("Cancel"));

	assert!(
		save.y >= field.y + field.height,
		"{save:?} under the field {field:?}"
	);
	assert!(
		(save.y - cancel.y).abs() < 0.5,
		"{save:?} and {cancel:?} on one line"
	);
	assert!(save.x < cancel.x, "{save:?} before {cancel:?}");
	assert!(
		field.width > save.width + cancel.width,
		"the field {field:?} spans the row"
	);
}

fn unadmitted() -> World {
	World {
		signed_in: true,
		providers: providers(),
		me: Some(me_unadmitted()),
		..World::default()
	}
}

/// The invite sheet in `state`, for states only an answer puts it in.
fn invite_sheet(world: &World, width: f32, state: invite::InviteSheet) -> Screen {
	Screen::view_on(
		Route::Invitations(Invitations { code: None }),
		world,
		width,
		move |console, navigation| invite::view(console, navigation, &state),
	)
}

fn joined() -> leptoskit::db::Timestamp {
	serde_json::from_value(json!("2026-12-01T10:00:00Z")).expect("a time")
}

#[test]
fn the_invite_sheet_offers_the_waitlist_under_the_code() {
	let world = unadmitted();
	let mut screen = Screen::open(Invitations { code: None }, &world, DESKTOP);
	screen.shows(
		"No code? Join the waitlist, and an email goes to ana@example.com when you're let in.",
	);
	let field = screen
		.tester
		.find(&Finder::label("Invite code"))
		.expect("the field")
		.frame;
	let join = screen
		.tester
		.find(&Finder::label("Join the waitlist"))
		.expect("the button")
		.frame;
	assert!(
		join.y > field.y + field.height,
		"the waitlist sits under the code"
	);

	screen
		.tester
		.tap(&Finder::label("Join the waitlist"))
		.expect("joining");
	assert!(
		screen.console.invite.join.variables().is_some(),
		"joining asks the server"
	);
	assert!(
		screen.console.invite.redeem.variables().is_none(),
		"and redeems nothing"
	);
}

#[test]
fn someone_on_the_waitlist_sees_since_when_and_can_still_use_a_code() {
	let world = World {
		me: Some(me_waitlisted()),
		..unadmitted()
	};
	let waiting = |width| {
		invite_sheet(
			&world,
			width,
			invite::InviteSheet {
				email: Some("ana@example.com".to_owned()),
				code: String::new(),
				redeeming: false,
				signing_out: false,
				problem: None,
				plan_note: None,
				waitlist: invite::Waitlist::Waiting,
				joined_at: Some(joined()),
				join_problem: None,
			},
		)
	};
	snapshot_screen("invite_waitlisted", waiting);

	let screen = waiting(PHONE);
	screen.shows("You're on the waitlist");
	screen.shows(
		"You joined on 1 December 2026. An email goes to ana@example.com when you're let in.",
	);
	screen
		.tester
		.find(&Finder::label("Invite code"))
		.expect("a code still lets them in");
	screen
		.tester
		.find(&Finder::label("Join the waitlist"))
		.expect_err("and nothing offers to join again");

	// Straight from `whoami`, before the page knows the date.
	let screen = Screen::open(Invitations { code: None }, &world, PHONE);
	screen.shows("An email goes to ana@example.com when you're let in.");
	screen.shows("Redeem invite");
}

#[test]
fn an_invite_whose_plan_was_not_applied_is_a_note_not_an_error() {
	let world = unadmitted();
	let note = invite::plan_not_applied(
		"plan_not_applied: `ana` is already on the `pro` plan, so this invite's `staff` plan \
		 wasn't applied",
	);
	let mut screen = invite_sheet(
		&world,
		PHONE,
		invite::InviteSheet {
			email: Some("ana@example.com".to_owned()),
			code: "lki_0123abcd_00000000000000000000000000000000".to_owned(),
			redeeming: false,
			signing_out: false,
			problem: None,
			plan_note: Some(note),
			waitlist: invite::Waitlist::Open,
			joined_at: None,
			join_problem: None,
		},
	);
	assert_snapshot!("invite_plan_not_applied_semantics", screen.semantics());
	readable(screen.palette(Appearance::Light));
	readable(screen.palette(Appearance::Dark));
	screen.shows(
		"Your organisation is already on the Pro plan, so this invite's Staff plan wasn't \
			 applied. The code wasn't used up.",
	);
	assert!(
		!screen.semantics().contains('✕'),
		"nothing says it went wrong"
	);
}

fn acme_granted(subscription: serde_json::Value) -> World {
	let mut world = acme_on_pro(
		"owner",
		json!({
			"period": "2026-12",
			"plan": "pro",
			"quantities": [],
			"cost": {"kind": "bill", "currency": "usd", "plan_price": 2000, "lines": [], "usage": 0, "included": 0, "total": 2000, "over": 0, "spend_cap": 0, "own_spend_cap": false, "cap_reached": false, "unpriced": []},
			"projects": [],
		}),
	);

	if let Some((_, current, plans, _)) = world.billing.as_mut() {
		*current = subscription;
		plans["plans"].as_array_mut().expect("plans").push(json!(
			{"id": "staff", "name": "Staff", "monthly": null, "included_usage": 0, "allowances": [], "limits": {"organizations": null, "projects": null, "custom_domains": null}, "spend_cap": null}
		));
	}

	world
}

#[test]
fn billing_on_a_trial_names_it_and_offers_to_subscribe_before_it_ends() {
	let world = acme_granted(json!({
		"plan": "pro",
		"payments": true,
		"sold": ["pro", "scale"],
		"status": null,
		"period_end": null,
		"cancel_at_period_end": false,
		"grant": {"plan": "pro", "expires_at": "2027-01-03T00:00:00Z", "trial": true, "unbilled": true},
	}));
	snapshot_screen("billing_trial", |width| {
		Screen::open(billing_route(), &world, width)
	});

	let mut screen = Screen::open(billing_route(), &world, PHONE);
	for text in [
		"Pro",
		"Until 3 January 2027",
		"Usage stops at what Pro includes, and nothing is charged.",
		"When the trial ends on 3 January 2027, the organisation goes back to Hobby. To stay on Pro, subscribe now; the subscription is charged from today.",
		"Subscribe to Pro",
		"Move to Scale",
	] {
		screen.shows(text);
	}
	assert!(screen.semantics().contains("Trial"), "the stamp is read");
	assert!(
		!screen.says("Pro, $20.00 a month"),
		"a granted plan's price doesn't read as a charge"
	);
	let subscribe = screen
		.tester
		.find(&Finder::label("Subscribe to Pro"))
		.expect("subscribing")
		.frame;
	let scale = screen
		.tester
		.find(&Finder::label("Move to Scale"))
		.expect("another plan")
		.frame;
	assert!(
		subscribe.y < scale.y || subscribe.x < scale.x,
		"subscribing to the trial's plan comes first"
	);

	screen
		.tester
		.tap(&Finder::label("Subscribe to Pro"))
		.expect("subscribing");
	assert_eq!(
		screen
			.console
			.billing
			.checkout
			.variables()
			.map(|checkout| checkout.plan),
		Some("pro".to_owned())
	);
	readable(screen.palette(Appearance::Dark));
}

#[test]
fn billing_on_a_grant_without_an_end_says_so() {
	let world = acme_granted(json!({
		"plan": "staff",
		"payments": true,
		"sold": ["pro", "scale"],
		"status": null,
		"period_end": null,
		"cancel_at_period_end": false,
		"grant": {"plan": "staff", "expires_at": null, "trial": false, "unbilled": false},
	}));
	let screen = Screen::open(billing_route(), &world, DESKTOP);
	assert_snapshot!("billing_grant_without_end_semantics", screen.semantics());
	screen.shows("Until it's revoked");
	assert!(
		!screen.says("Usage stops at what Staff includes, and nothing is charged."),
		"an agreement plan keeps its own cap"
	);
	screen.shows("Move to Pro");
}

#[test]
fn billing_on_a_grant_with_a_subscription_says_the_subscription_is_still_charged() {
	let world = acme_granted(json!({
		"plan": "staff",
		"payments": true,
		"sold": ["pro", "scale"],
		"status": "active",
		"period_end": "2027-01-01T00:00:00Z",
		"cancel_at_period_end": false,
		"grant": {"plan": "staff", "expires_at": "2027-02-01T00:00:00Z", "trial": false, "unbilled": false},
	}));
	let mut screen = Screen::open(billing_route(), &world, PHONE);
	assert_snapshot!(
		"billing_grant_and_subscription_semantics",
		screen.semantics()
	);
	for text in [
		"Staff",
		"Until 1 February 2027",
		"The subscription is still charged its price each month. No usage beyond the plan is \
		 billed for a month with a grant in it.",
		"Payment and invoices",
	] {
		screen.shows(text);
	}
	assert!(
		!screen.says("Subscribe to Staff"),
		"a running subscription isn't offered again"
	);
	readable(screen.palette(Appearance::Light));
	readable(screen.palette(Appearance::Dark));
}

// The operator screen.

fn me_operator() -> WhoAmI {
	WhoAmI {
		operator: true,
		..me(&[organization("ana", "ana", true, "owner")])
	}
}

/// The catalogue: a free plan, a paid one, and one priced by agreement.
fn catalogue() -> serde_json::Value {
	json!({
		"currency": "usd",
		"plans": [
			{"id": "hobby", "name": "Hobby", "monthly": 0, "included_usage": 0, "allowances": [], "limits": {"organizations": 1, "projects": 3, "custom_domains": 0}, "spend_cap": 0},
			{"id": "pro", "name": "Pro", "monthly": 2000, "included_usage": 2000, "allowances": [], "limits": {"organizations": null, "projects": null, "custom_domains": 10}, "spend_cap": 5000},
			{"id": "staff", "name": "Staff", "monthly": null, "included_usage": 0, "allowances": [], "limits": {"organizations": null, "projects": null, "custom_domains": null}, "spend_cap": null},
		],
		"prices": [],
	})
}

const BETA_INVITE: &str = "00000000-0000-4000-8000-0000000000c1";
const EARLY_ENTRY: &str = "00000000-0000-4000-8000-0000000000e1";

fn invite_json(id: &str, prefix: &str, note: &str, rest: serde_json::Value) -> serde_json::Value {
	let mut invite = json!({
		"id": id,
		"prefix": prefix,
		"email": null,
		"note": note,
		"max_uses": 1,
		"uses": 0,
		"expires_at": null,
		"revoked_at": null,
		"issued_by": "00000000-0000-4000-8000-000000000002",
		"created_at": "2026-12-01T10:00:00Z",
		"plan": null,
		"plan_days": null,
	});

	if let serde_json::Value::Object(fields) = rest {
		for (key, value) in fields {
			invite[key] = value;
		}
	}

	invite
}

/// Five invites, one in each state, out of order; two people waiting and
/// one let in; three grants.
fn operator_world() -> World {
	World {
		me: Some(me_operator()),
		operator: Some(OperatorLists {
			invites: json!([
				invite_json(
					"00000000-0000-4000-8000-0000000000c3",
					"0d44e9aa",
					"Conference",
					json!({"max_uses": 50, "uses": 50, "created_at": "2026-11-20T10:00:00Z"})
				),
				invite_json(
					BETA_INVITE,
					"9f2c41d0",
					"Beta group",
					json!({"max_uses": 25, "uses": 3, "expires_at": "2099-01-31T00:00:00Z", "plan": "pro", "plan_days": 30, "created_at": "2026-12-02T10:00:00Z"})
				),
				invite_json(
					"00000000-0000-4000-8000-0000000000c5",
					"c0ffee12",
					"Leaked on a forum",
					json!({"max_uses": 10, "uses": 1, "revoked_at": "2026-11-12T10:00:00Z", "created_at": "2026-11-10T10:00:00Z"})
				),
				invite_json(
					"00000000-0000-4000-8000-0000000000c2",
					"5b7e0a13",
					"Mara at Fjord",
					json!({"email": "mara@fjord.example", "plan": "staff"})
				),
				invite_json(
					"00000000-0000-4000-8000-0000000000c4",
					"77a1b2c3",
					"Old link",
					json!({"expires_at": "2026-11-25T00:00:00Z", "created_at": "2026-11-15T10:00:00Z"})
				),
			]),
			waitlist: json!([
				{"id": "00000000-0000-4000-8000-0000000000e3", "account": "00000000-0000-4000-8000-0000000000f3", "email": "lee@example.com", "joined_at": "2026-11-20T10:00:00Z", "admitted_at": "2026-11-29T10:00:00Z", "admitted_by": "00000000-0000-4000-8000-000000000002", "skipped": null},
				{"id": "00000000-0000-4000-8000-0000000000e2", "account": "00000000-0000-4000-8000-0000000000f2", "email": "noor@example.com", "joined_at": "2026-11-30T10:00:00Z", "admitted_at": null, "admitted_by": null, "skipped": null},
				{"id": EARLY_ENTRY, "account": "00000000-0000-4000-8000-0000000000f1", "email": "early@example.com", "joined_at": "2026-11-28T10:00:00Z", "admitted_at": null, "admitted_by": null, "skipped": null},
			]),
			grants: json!([
				{"id": "00000000-0000-4000-8000-0000000000d2", "organization": "acme", "plan": "staff", "expires_at": null, "trial": false, "note": "Our own team", "granted_by": "00000000-0000-4000-8000-000000000002", "invite": null, "created_at": "2026-11-01T10:00:00Z"},
				{"id": "00000000-0000-4000-8000-0000000000d3", "organization": "zest", "plan": "pro", "expires_at": "2099-06-01T00:00:00Z", "trial": false, "note": "", "granted_by": "00000000-0000-4000-8000-000000000002", "invite": null, "created_at": "2026-11-05T10:00:00Z"},
				{"id": "00000000-0000-4000-8000-0000000000d1", "organization": "fjord", "plan": "pro", "expires_at": "2099-01-03T00:00:00Z", "trial": true, "note": "Beta trial", "granted_by": null, "invite": BETA_INVITE, "created_at": "2026-12-02T11:00:00Z"},
			]),
			plans: catalogue(),
		}),
		..World::ana(Vec::new())
	}
}

/// Long enough for the whole operator page at a phone's width.
const OPERATOR_HEIGHT: f32 = 6000.0;

fn operator_screen(world: &World, width: f32) -> Screen {
	Screen::open_sized(Route::Operator, world, width, OPERATOR_HEIGHT)
}

/// Asserts `labels` come in this order down the page.
fn in_order(screen: &Screen, labels: &[&str]) {
	let finders: Vec<Finder> = labels.iter().map(|label| Finder::text(*label)).collect();
	in_order_by(screen, &finders);
}

/// Asserts what `finders` find comes in this order down the page.
fn in_order_by(screen: &Screen, finders: &[Finder]) {
	let ys: Vec<f32> = finders
		.iter()
		.map(|finder| {
			screen
				.tester
				.find(finder)
				.unwrap_or_else(|error| panic!("{finder:?}: {error}"))
				.frame
				.y
		})
		.collect();
	assert!(
		ys.is_sorted_by(|above, below| above < below),
		"{finders:?} in order, at {ys:?}"
	);
}

/// Asserts each control named in `labels` is in the screen's width and at
/// least 44 pixels tall and wide.
fn reachable(screen: &Screen, width: f32, labels: &[&str]) {
	for label in labels {
		for widget in screen.tester.find_all(&Finder::label(*label)) {
			let frame = widget.frame;
			assert!(
				frame.x >= 0.0 && frame.x + frame.width <= width + 0.5,
				"{label} {frame:?} fits in {width}"
			);
			assert!(
				frame.height >= 44.0 && frame.width >= 44.0,
				"{label} {frame:?} is big enough to press"
			);
		}
	}
}

#[test]
fn the_operator_screen_has_invites_the_waitlist_and_plan_grants() {
	let world = operator_world();
	snapshot_screen("operator", |width| operator_screen(&world, width));

	for width in [PHONE, DESKTOP] {
		let screen = operator_screen(&world, width);
		let semantics = screen.semantics();
		// Newest invite first, each spent one stamped, and only live ones
		// have a bin.
		in_order(
			&screen,
			&[
				"Beta group",
				"Mara at Fjord",
				"Conference",
				"Old link",
				"Leaked on a forum",
			],
		);

		for stamp in ["Used up", "Expired", "Revoked"] {
			assert!(semantics.contains(stamp), "{stamp}");
		}

		screen.shows("expires 31 January 2099");
		screen.shows("lki_9f2c41d0…");

		assert!(semantics.contains("Revoke the invite for Beta group"));
		assert!(semantics.contains("Revoke the invite for Mara at Fjord"));
		assert!(!semantics.contains("Revoke the invite for Conference"));
		assert!(!semantics.contains("Revoke the invite for Old link"));

		// The longest waiting first, then who was let in, quieter.
		in_order(
			&screen,
			&["early@example.com", "noor@example.com", "lee@example.com"],
		);
		screen.shows("Let in 29 November 2026");
		assert!(semantics.contains("Let early@example.com in"));
		assert!(!semantics.contains("Let lee@example.com in"));

		// The soonest to end first; one that doesn't end last.
		in_order_by(
			&screen,
			&[
				Finder::label("Revoke the Pro plan granted to fjord"),
				Finder::label("Revoke the Pro plan granted to zest"),
				Finder::label("Revoke the Staff plan granted to acme"),
			],
		);
		screen.shows("Until 3 January 2099");
		screen.shows("from an invite");
		screen.shows("Until it's revoked");
		assert!(semantics.contains("Revoke the Pro plan granted to fjord"));

		reachable(
			&screen,
			width,
			&[
				"Issue invite",
				"Revoke the invite for Beta group",
				"Let early@example.com in",
				"Revoke the Pro plan granted to fjord",
				"Grant plan",
				"Usual plan",
				"Pro",
			],
		);
	}
}

#[test]
fn the_rail_offers_the_operator_screen_only_to_operators() {
	let route = || {
		Route::Org(Org {
			org: "ana".to_owned(),
		})
	};

	// A phone has no rail: its way there is on Your account.
	for (route, width) in [(route(), DESKTOP), (Route::Account, PHONE)] {
		let operator = Screen::open(route.clone(), &operator_world(), width);
		operator
			.tester
			.find(&Finder::label("Operator"))
			.expect("an operator's way there");

		let someone = Screen::open(route, &World::ana(Vec::new()), width);
		someone
			.tester
			.find(&Finder::label("Operator"))
			.expect_err("anyone else's");
	}
}

#[test]
fn someone_who_isnt_an_operator_gets_the_not_found_page_and_asks_for_nothing() {
	let world = World {
		operator: None,
		..World::ana(Vec::new())
	};
	let screen = operator_screen(&world, DESKTOP);
	screen.shows("Page not found");
	screen
		.tester
		.find(&Finder::text("Invites"))
		.expect_err("no operator cards");
	let state = screen.console.operator;
	assert!(
		!state.invites.is_fetching()
			&& !state.waitlist.is_fetching()
			&& !state.grants.is_fetching()
			&& !state.plans.is_fetching()
			&& !state.catalogue.is_fetching()
			&& !state.limits.is_fetching(),
		"nothing an operator reads is asked for"
	);

	// An operator's page with nothing in the cache asks for the lists and catalogue.
	let operator = World {
		me: Some(me_operator()),
		..World::ana(Vec::new())
	};
	let screen = operator_screen(&operator, DESKTOP);
	let state = screen.console.operator;
	assert!(state.invites.is_fetching() && state.waitlist.is_fetching());
	assert!(
		state.grants.is_fetching() && state.plans.is_fetching() && state.catalogue.is_fetching()
	);
}

#[test]
fn the_operator_screen_holds_each_list_s_place_while_it_loads() {
	let world = World {
		me: Some(me_operator()),
		..World::ana(Vec::new())
	};
	let screen = operator_screen(&world, PHONE);
	assert_snapshot!("operator_loading_semantics", screen.semantics());
	let semantics = screen.semantics();
	for what in [
		"Loading the invites",
		"Loading the waitlist",
		"Loading the plan grants",
	] {
		assert!(semantics.contains(what), "{what}");
	}
}

#[test]
fn the_operator_screen_says_when_a_list_is_empty() {
	let world = World {
		operator: Some(OperatorLists {
			invites: json!([]),
			waitlist: json!([]),
			grants: json!([]),
			plans: catalogue(),
		}),
		..operator_world()
	};
	let screen = operator_screen(&world, PHONE);
	assert_snapshot!("operator_empty_semantics", screen.semantics());
	for text in [
		"No invites yet. Issue one above, or from the command line:",
		"Nobody has joined the waitlist yet.",
		"No plan grants yet. Grant one above, or from the command line:",
	] {
		screen.shows(text);
	}

	// Everyone let in: nobody's waiting.
	let world = World {
		operator: Some(OperatorLists {
			waitlist: json!([
				{"id": "00000000-0000-4000-8000-0000000000e3", "account": "00000000-0000-4000-8000-0000000000f3", "email": "lee@example.com", "joined_at": "2026-11-20T10:00:00Z", "admitted_at": "2026-11-29T10:00:00Z", "admitted_by": null, "skipped": null},
			]),
			..world.operator.clone().expect("lists")
		}),
		..world
	};
	let screen = operator_screen(&world, PHONE);
	screen.shows("Nobody's waiting.");
	screen.shows("lee@example.com");
}

#[test]
fn issuing_an_invite_checks_the_form_then_asks_the_server() {
	use leptoskit_cloud::operator::IssueCloudInvite;

	let mut screen = operator_screen(&operator_world(), DESKTOP);
	screen
		.tester
		.tap(&Finder::label("Issue invite"))
		.expect("issuing");
	screen.shows("Say who it's for.");
	assert!(screen.console.operator.issue.variables().is_none());

	screen
		.tester
		.enter_text(&Finder::test_id("operator-invite-note"), "Beta group")
		.expect("typing");
	screen
		.tester
		.tap(&Finder::test_id("operator-invite-plan-pro"))
		.expect("choosing Pro");
	screen
		.tester
		.find(&Finder::test_id("operator-invite-days"))
		.expect("days appear once a plan is chosen");
	screen
		.tester
		.enter_text(&Finder::test_id("operator-invite-days"), "30")
		.expect("typing days");
	screen
		.tester
		.press_key(
			&Finder::test_id("operator-invite-days"),
			KeyPress::new("Enter"),
		)
		.expect("Enter submits");
	let IssueCloudInvite {
		email,
		note,
		max_uses,
		expires_in_days,
		plan,
		plan_days,
	} = screen
		.console
		.operator
		.issue
		.variables()
		.expect("asked the server");
	assert_eq!(
		(email, note.as_str(), max_uses, expires_in_days),
		(None, "Beta group", Some(1), None)
	);
	assert_eq!((plan.as_deref(), plan_days), (Some("pro"), Some(30)));
}

#[test]
fn a_new_invite_code_is_shown_once_with_a_copy_button() {
	use leptoskit_cloud::operator::IssuedCloudInvite;

	let world = operator_world();
	let issued = || {
		let invite = serde_json::from_value(invite_json(
			"00000000-0000-4000-8000-0000000000c6",
			"4e8d2b1f",
			"Design partners",
			json!({"created_at": "2026-12-03T10:00:00Z"}),
		))
		.expect("an invite");
		IssuedCloudInvite {
			invite,
			code: "lki_4e8d2b1f_6c1b0f9e2d7a43b8a5e19c04d3f7b2a1".to_owned(),
		}
	};
	let open = |width| {
		let mut screen = operator_screen(&world, width);
		screen.console.operator.issued.set(Some(issued()));
		screen.tester.pump();
		screen
	};
	let mut desktop = open(DESKTOP);
	assert_snapshot!("operator_issued_semantics", desktop.semantics());
	readable(desktop.palette(Appearance::Light));
	readable(desktop.palette(Appearance::Dark));

	for width in [PHONE, DESKTOP] {
		let mut screen = open(width);
		screen.shows("Copy it now. It won't be shown again; the cloud keeps only a hash of it.");
		reachable(
			&screen,
			width,
			&["Copy the invite code for design partners", "I've saved it"],
		);
		screen
			.tester
			.tap(&Finder::label("I've saved it"))
			.expect("putting it away");
		assert!(screen.console.operator.issued.get_untracked().is_none());
	}
}

#[test]
fn revoking_an_invite_asks_in_its_row() {
	use leptoskit_cloud::operator::RevokeCloudInvite;
	use leptoskit_cloud_app::console::OperatorControl;
	use leptoskit_cloud_app::console::OperatorEdit;

	let beta: uuid::Uuid = BETA_INVITE.parse().expect("an id");
	let mut screen = operator_screen(&operator_world(), DESKTOP);
	screen
		.tester
		.tap(&Finder::label("Revoke the invite for Beta group"))
		.expect("the bin");
	assert_snapshot!("operator_revoking_invite_semantics", screen.semantics());
	screen.shows("Revoke the invite for Beta group?");
	screen.shows("Its code stops working now.");
	assert!(
		screen.console.operator.revoke_invite.variables().is_none(),
		"nothing's revoked by asking"
	);

	screen
		.tester
		.press_key(&Finder::label("Cancel"), KeyPress::new("Escape"))
		.expect("Escape");
	let state = screen.console.operator;
	assert_eq!(state.edit.get_untracked(), OperatorEdit::Idle);
	assert_eq!(
		state.back.get_untracked(),
		Some(OperatorControl::RevokeInvite(beta)),
		"focus goes back to the bin"
	);

	screen
		.tester
		.tap(&Finder::label("Revoke the invite for Beta group"))
		.expect("the bin");
	// What the server said, in the row.
	state
		.row_problem
		.set(Some("That invite is gone.".to_owned()));
	screen.tester.pump();
	screen.shows("That invite is gone.");
	screen
		.tester
		.tap(&Finder::label("Revoke"))
		.expect("revoking");
	assert_eq!(
		state
			.revoke_invite
			.variables()
			.map(|RevokeCloudInvite { invite }| invite),
		Some(beta)
	);
}

#[test]
fn letting_someone_in_chooses_their_plan_in_their_row() {
	use leptoskit_cloud::operator::AdmitFromWaitlist;
	use leptoskit_cloud_app::console::OperatorEdit;

	let early: uuid::Uuid = EARLY_ENTRY.parse().expect("an id");

	for width in [PHONE, DESKTOP] {
		let mut screen = operator_screen(&operator_world(), width);
		screen
			.tester
			.tap(&Finder::label("Let early@example.com in"))
			.expect("Let in");

		if width == DESKTOP {
			assert_snapshot!("operator_admitting_semantics", screen.semantics());
			readable(screen.palette(Appearance::Light));
			readable(screen.palette(Appearance::Dark));
		}

		screen
			.tester
			.tap(&Finder::test_id(format!("operator-admit-{early}-plan-pro")))
			.expect("choosing Pro");

		screen
			.tester
			.enter_text(
				&Finder::test_id(format!("operator-admit-{early}-days")),
				"14",
			)
			.expect("typing days");

		// Let in and Cancel sit under the choice, on one line.
		let find = |finder: Finder| {
			screen
				.tester
				.find(&finder)
				.unwrap_or_else(|error| panic!("{finder:?}: {error}"))
				.frame
		};
		let (days, confirm, cancel) = (
			find(Finder::test_id(format!("operator-admit-{early}-days"))),
			find(Finder::label("Let early@example.com in")),
			find(Finder::label("Cancel")),
		);
		assert!(
			confirm.y > days.y + days.height,
			"{confirm:?} under {days:?}"
		);
		assert!((confirm.y - cancel.y).abs() < 0.5, "on one line");
		assert!(confirm.x < cancel.x, "Let in first");
		reachable(&screen, width, &["Let early@example.com in", "Cancel"]);

		screen
			.tester
			.tap(&Finder::label("Let early@example.com in"))
			.expect("letting them in");
		assert_eq!(
			screen
				.console
				.operator
				.admit
				.variables()
				.map(|AdmitFromWaitlist { entry, plan, days }| (entry, plan, days)),
			Some((early, Some("pro".to_owned()), Some(14)))
		);
	}

	// Escape closes it, and nobody's let in.
	let mut screen = operator_screen(&operator_world(), DESKTOP);
	screen
		.tester
		.tap(&Finder::label("Let noor@example.com in"))
		.expect("Let in");
	screen
		.tester
		.press_key(&Finder::label("Cancel"), KeyPress::new("Escape"))
		.expect("Escape");
	assert_eq!(
		screen.console.operator.edit.get_untracked(),
		OperatorEdit::Idle
	);
	assert!(screen.console.operator.admit.variables().is_none());
}

#[test]
fn letting_someone_in_says_what_happened_even_when_nothing_did() {
	use leptoskit_cloud::operator::AdmitFromWaitlist;
	use leptoskit_cloud::operator::WaitlistEntrySummary;
	use leptoskit_cloud_app::screens::operator;

	let plans = vec![
		("pro".to_owned(), "Pro".to_owned()),
		("staff".to_owned(), "Staff".to_owned()),
	];
	let entry = |skipped: serde_json::Value| -> WaitlistEntrySummary {
		serde_json::from_value(json!({
			"id": EARLY_ENTRY, "account": "00000000-0000-4000-8000-0000000000f1",
			"email": "early@example.com", "joined_at": "2026-11-28T10:00:00Z",
			"admitted_at": "2026-12-03T10:00:00Z", "admitted_by": null, "skipped": skipped,
		}))
		.expect("an entry")
	};
	let asked = |plan: Option<&str>, days: Option<u32>| AdmitFromWaitlist {
		entry: EARLY_ENTRY.parse().expect("an id"),
		plan: plan.map(str::to_owned),
		days,
	};
	let said = |skipped, plan, days| {
		operator::admitted_sentence(&entry(skipped), &asked(plan, days), &plans)
	};

	assert_eq!(
		said(json!({"reason": "already_in"}), Some("pro"), None),
		"early@example.com was already in, so nothing changed."
	);
	assert_eq!(
		said(
			json!({"reason": "plan_kept", "current_plan": "staff"}),
			Some("pro"),
			Some(30)
		),
		"Let early@example.com in and mailed them. They kept their Staff plan."
	);
	assert_eq!(
		said(json!(null), Some("pro"), Some(30)),
		"Let early@example.com in on Pro for 30 days, and mailed them."
	);
	assert_eq!(
		said(json!(null), None, None),
		"Let early@example.com in, and mailed them."
	);

	let mut screen = operator_screen(&operator_world(), PHONE);
	screen.console.operator.waitlist_notice.set(Some(said(
		json!({"reason": "already_in"}),
		None,
		None,
	)));
	screen.tester.pump();
	screen.shows("early@example.com was already in, so nothing changed.");
}

#[test]
fn taking_a_grant_away_asks_in_its_row() {
	use leptoskit_cloud::operator::RevokePlanGrant;
	use leptoskit_cloud_app::console::OperatorControl;
	use leptoskit_cloud_app::console::OperatorEdit;

	let mut screen = operator_screen(&operator_world(), PHONE);
	screen
		.tester
		.tap(&Finder::label("Revoke the Pro plan granted to fjord"))
		.expect("the bin");
	assert_snapshot!("operator_revoking_grant_semantics", screen.semantics());
	screen.shows("They go back to the plan a subscription pays for, or to Hobby.");
	reachable(&screen, PHONE, &["Revoke", "Cancel"]);

	screen
		.tester
		.press_key(&Finder::label("Revoke"), KeyPress::new("Escape"))
		.expect("Escape");
	let state = screen.console.operator;
	assert_eq!(state.edit.get_untracked(), OperatorEdit::Idle);
	assert_eq!(
		state.back.get_untracked(),
		Some(OperatorControl::RevokeGrant("fjord".to_owned()))
	);

	screen
		.tester
		.tap(&Finder::label("Revoke the Pro plan granted to fjord"))
		.expect("the bin");
	screen
		.tester
		.tap(&Finder::label("Revoke"))
		.expect("taking it away");
	assert_eq!(
		state
			.revoke_grant
			.variables()
			.map(|RevokePlanGrant { organization }| organization),
		Some("fjord".to_owned())
	);
}

#[test]
fn granting_a_plan_says_why_the_server_refused() {
	use leptoskit::rpc::FnError;
	use leptoskit_cloud::operator::GrantPlan;
	use leptoskit_cloud_app::screens::operator;

	let mut screen = operator_screen(&operator_world(), DESKTOP);
	screen
		.tester
		.tap(&Finder::label("Grant plan"))
		.expect("granting");
	screen.shows("Name the organisation by its slug, such as acme.");

	screen
		.tester
		.enter_text(&Finder::test_id("operator-grant-organization"), "acme")
		.expect("typing");
	screen
		.tester
		.tap(&Finder::test_id("operator-grant-plan-pro"))
		.expect("choosing Pro");
	screen
		.tester
		.tap(&Finder::label("Grant plan"))
		.expect("granting");
	assert_eq!(
		screen.console.operator.grant.variables().map(
			|GrantPlan {
			     organization,
			     plan,
			     days,
			     note,
			 }| (organization, plan, days, note)
		),
		Some(("acme".to_owned(), "pro".to_owned(), None, String::new()))
	);

	// The server's answers, as the form shows them once it has answered.
	screen.console.operator.grant.reset();
	let refusals = [
		(
			"organization_not_found: there is no organisation `acme`",
			"No organisation has the slug acme.",
		),
		(
			"plan_not_found: this cloud has no `gold` plan",
			"This cloud has no gold plan.",
		),
		(
			"subscribed: `acme` already pays for the Pro plan, and a plan is granted only to an \
			 organisation nothing pays for",
			"They pay for the Pro plan; a grant is not given to an organisation that pays.",
		),
	];

	for (said, shown) in refusals {
		screen
			.console
			.operator
			.grant_problem
			.set(Some(operator::refusal(&FnError::Server(said.to_owned()))));
		screen.tester.pump();
		screen.shows(shown);
	}

	assert_snapshot!("operator_grant_refused_semantics", screen.semantics());
}

// Follow-ups after the operator screen.

/// Asserts an in-row question spans its row, with `confirm` and then
/// "Cancel" together on one line under what it says will happen.
fn question_over_its_buttons(screen: &Screen, asked: &str, consequence: &str, confirm: &str) {
	let find = |finder: Finder, what: &str| {
		screen
			.tester
			.find(&finder)
			.unwrap_or_else(|error| panic!("{what}: {error}"))
			.frame
	};
	let asked = find(Finder::text(asked), asked);
	let consequence = find(Finder::text(consequence), consequence);
	let confirm = find(Finder::label(confirm), confirm);
	let cancel = find(Finder::label("Cancel"), "Cancel");

	assert!(
		consequence.y >= asked.y + asked.height - 0.5,
		"{consequence:?} under {asked:?}"
	);
	assert!(
		confirm.y >= consequence.y + consequence.height,
		"{confirm:?} under what happens {consequence:?}"
	);
	assert!(
		(confirm.y - cancel.y).abs() < 0.5,
		"{confirm:?} and {cancel:?} on one line"
	);
	assert!(confirm.x < cancel.x, "{confirm:?} before {cancel:?}");
	assert!(
		asked.x + asked.width >= cancel.x + cancel.width - 0.5,
		"the question {asked:?} spans the row, past {cancel:?}"
	);
}

#[test]
fn the_operator_s_questions_span_their_rows_with_their_buttons_under_them_at_every_width() {
	for width in [PHONE, DESKTOP] {
		let mut screen = operator_screen(&operator_world(), width);
		screen
			.tester
			.tap(&Finder::label("Revoke the invite for Beta group"))
			.expect("the invite's bin");
		screen.tester.pump();
		question_over_its_buttons(
			&screen,
			"Revoke the invite for Beta group?",
			"Its code stops working now.",
			"Revoke",
		);
		screen
			.tester
			.tap(&Finder::label("Cancel"))
			.expect("cancelling");

		screen
			.tester
			.tap(&Finder::label("Revoke the Pro plan granted to fjord"))
			.expect("the grant's bin");
		screen.tester.pump();
		question_over_its_buttons(
			&screen,
			"Revoke the Pro plan granted to fjord?",
			"They go back to the plan a subscription pays for, or to Hobby.",
			"Revoke",
		);
	}
}

#[test]
fn the_code_sheet_says_another_code_only_after_a_resend() {
	let route = SignInEmail {
		to: Some("ana@example.com".to_owned()),
		next: None,
	};
	let mut screen = Screen::open(route, &World::signed_out(), DESKTOP);
	let flow = screen.console.sign_in;
	// The first code went out from the sign-in sheet.
	flow.sent_to.set(Some("ana@example.com".to_owned()));
	flow.resend_in.set(30);
	screen.tester.pump();
	screen.shows("A code is on its way to ana@example.com.");
	assert!(
		!screen.says("A new code"),
		"one code, not another: {}",
		screen.semantics()
	);

	// Another, from this sheet.
	flow.resent.set(true);
	screen.tester.pump();
	screen.shows("A new code is on its way. Enter the newest code.");
}

#[test]
fn the_operator_screen_asks_again_for_its_lists_when_refreshed() {
	use leptoskit_cloud::operator::CloudInvites;
	use leptoskit_cloud::operator::PlanGrants;
	use leptoskit_cloud::operator::Waitlist;

	for width in [PHONE, DESKTOP] {
		let mut screen = operator_screen(&operator_world(), width);
		let client = screen.console.whoami.client().expect("a client");
		let asked_again = || {
			let invalidated =
				|meta: Option<leptoskit::query::QueryMeta>| meta.expect("cached").is_invalidated;
			[
				invalidated(
					client
						.get_query_state(
							&query_scope::<CloudInvites>(),
							&Args::new(CloudInvites {}),
						)
						.map(|state| state.meta),
				),
				invalidated(
					client
						.get_query_state(&query_scope::<Waitlist>(), &Args::new(Waitlist {}))
						.map(|state| state.meta),
				),
				invalidated(
					client
						.get_query_state(&query_scope::<PlanGrants>(), &Args::new(PlanGrants {}))
						.map(|state| state.meta),
				),
			]
		};
		assert_eq!(asked_again(), [false; 3]);
		reachable(&screen, width, &["Refresh the lists, limits and prices"]);
		screen
			.tester
			.tap(&Finder::label("Refresh the lists, limits and prices"))
			.expect("refreshing");
		assert_eq!(asked_again(), [true; 3], "every list is asked for again");
	}
}

#[test]
fn changing_a_plan_asks_again_for_the_plan_the_top_bar_and_billing_show() {
	use leptoskit_cloud::billing::Subscription;
	use leptoskit_cloud::billing::SubscriptionSummary;

	let screen = operator_screen(&operator_world(), DESKTOP);
	let client = screen.console.whoami.client().expect("a client");
	let ana = Args::new(Subscription {
		organization: "ana".to_owned(),
	});
	client.set_query_data(
		&query_scope::<Subscription>(),
		ana.clone(),
		serde_json::from_value::<SubscriptionSummary>(json!({
			"plan": "hobby",
			"payments": true,
			"sold": ["pro"],
			"status": null,
			"period_end": null,
			"cancel_at_period_end": false,
		}))
		.expect("a subscription"),
	);
	let me = || {
		client
			.get_query_state(&query_scope::<Whoami>(), &Args::new(Whoami {}))
			.expect("cached")
			.meta
			.is_invalidated
	};
	assert!(!me());

	drop(leptoskit_cloud_app::console::plans_changed(&client));

	assert!(
		me(),
		"the top bar's and the rail's plans are asked for again"
	);
	assert!(
		client
			.get_query_state(&query_scope::<Subscription>(), &ana)
			.expect("cached")
			.meta
			.is_invalidated,
		"billing asks again when it's next shown"
	);
}

#[test]
fn a_new_username_leaves_nothing_asking_for_the_old_one() {
	use leptoskit_cloud::billing;

	let world = World {
		account: true,
		billing: acme_on_pro("owner", json!({}))
			.billing
			.map(|(_, subscription, plans, _)| {
				(
					"ana".to_owned(),
					subscription,
					plans,
					json!({
						"period": "2026-12",
						"plan": "hobby",
						"quantities": [],
						"cost": {"kind": "unpriced", "reason": "this cloud has no price catalogue."},
						"projects": [],
					}),
				)
			}),
		..World::ana(Vec::new())
	};
	let screen = Screen::open(Route::Account, &world, DESKTOP);
	let console = screen.console;
	let client = console.projects.client().expect("a client");
	let projects = |slug: &str| {
		Args::new(Projects {
			organization: slug.to_owned(),
		})
	};
	assert!(client.query_exists(&query_scope::<Projects>(), &projects("ana")));

	leptoskit_cloud_app::console::organization_renamed(
		&client,
		"ana",
		&organization("newbie", "newbie", true, "owner"),
		console.billing.owner,
	);

	let named_ana = |args: &Args<Projects>| args.get().organization == "ana";
	assert_eq!(
		client.fetching_count_matching(QueryFilter::keys_where(
			&query_scope::<Projects>(),
			named_ana
		)),
		0,
		"nothing asks for the old slug's projects"
	);
	assert!(
		!client.query_exists(&query_scope::<Projects>(), &projects("ana")),
		"the old slug's projects are dropped"
	);
	assert!(
		!client.query_exists(
			&query_scope::<billing::Subscription>(),
			&Args::new(billing::Subscription {
				organization: "ana".to_owned(),
			})
		),
		"and its billing"
	);
	assert!(!client.query_exists(
		&query_scope::<billing::Usage>(),
		&Args::new(billing::Usage {
			organization: "ana".to_owned(),
			period: None,
		})
	));
	assert_eq!(
		client
			.get_query_data(&query_scope::<Whoami>(), &Args::new(Whoami {}))
			.map(|me| me.organizations[0].slug.clone()),
		Some("newbie".to_owned()),
		"the person's organisation has its new slug at once"
	);
}

/// A fixture as the server sends it.
macro_rules! from {
	($value:expr) => {
		serde_json::from_value($value).expect("a valid fixture")
	};
}

/// Ana's own organisation, as `organization` names it.
const ANA_ORGANIZATION: &str = "00000000-0000-4000-8000-0000000000aa";

/// The invitation link's token.
const INVITATION: &str = "an-invitation-token";

/// The setup link's token.
const SETUP_LINK: &str = "lksetup_a-setup-token";

/// What an owner may do.
fn owner_permissions() -> serde_json::Value {
	json!([
		"domains:manage",
		"members:manage",
		"members:read",
		"organization:update",
		"sso:manage"
	])
}

/// The organisation settings page's reads: the session works in `working`,
/// and Ana's organisation has Ben in it and an invitation to Cara.
fn fill_settings(cache: &QueryClient, working: Working) {
	use leptoskit::auth::client;

	let ana: leptoskit::db::Id<leptoskit::auth::Organization> = from!(json!(ANA_ORGANIZATION));
	cache.set_query_data(
		&client::active_organization(),
		(),
		match working {
			Working::InNone => None,
			Working::In(slug, name) => Some(from!(json!({
				"id": ANA_ORGANIZATION,
				"slug": slug,
				"name": name,
				"image_url": null,
				"role": "owner",
				"permissions": owner_permissions(),
			}))),
		},
	);
	cache.set_query_data(
		&client::members(),
		ana,
		from!(json!([
			{
				"account_id": "00000000-0000-4000-8000-000000000002",
				"email": "ana@example.com",
				"role": "owner",
				"joined_at": "2026-11-18T09:00:00Z",
				"you": true,
			},
			{
				"account_id": "00000000-0000-4000-8000-000000000003",
				"email": "ben@example.com",
				"role": "developer",
				"joined_at": "2026-11-20T09:00:00Z",
				"you": false,
			},
		])),
	);
	cache.set_query_data(
		&client::organization_invitations(),
		ana,
		from!(json!([{
			"id": "00000000-0000-4000-8000-0000000000e1",
			"email": "cara@example.com",
			"role": "member",
			"expires_at": "2026-12-11T09:00:00Z",
			"invited_by": "ana@example.com",
			"created_at": "2026-12-04T09:00:00Z",
		}])),
	);
	cache.set_query_data(
		&client::organization_roles(),
		(),
		from!(json!([
			{ "name": "owner", "permissions": owner_permissions(), "default": false },
			{ "name": "admin", "permissions": ["domains:manage", "members:manage", "members:read", "organization:update"], "default": false },
			{ "name": "billing", "permissions": ["members:read"], "default": false },
			{ "name": "developer", "permissions": ["members:read"], "default": false },
			{ "name": "member", "permissions": ["members:read"], "default": true },
		])),
	);
	cache.set_query_data(&client::organization_domains(), ana, Vec::new());
	cache.set_query_data(&client::membership_requests(), ana, Vec::new());
	cache.set_query_data(
		&client::organization_sso(),
		ana,
		from!(json!({
			"redirect_uri": format!("https://cloud.example.test/auth/callback/sso-{ANA_ORGANIZATION}"),
			"domains": [],
			"connection": null,
		})),
	);

	cache.set_query_data(
		&client::organization_directory(),
		ana,
		from!(json!({
			"base_url": format!("https://cloud.example.test/auth/scim/{ANA_ORGANIZATION}/v2"),
			"domains": [],
			"directory": null,
		})),
	);
	cache.set_query_data(
		&client::organization_policy(),
		ana,
		leptoskit::auth::OrganizationPolicy::default(),
	);
	cache.set_query_data(&client::setup_link(), ana, None);
}

/// Bill's invitation to Initech, and Grace's setup link for Acme, both for
/// Ana's address.
fn fill_links(cache: &QueryClient) {
	use leptoskit::auth::client;

	cache.set_query_data(
		&client::invitation(),
		INVITATION.to_owned(),
		from!(json!({
			"id": "00000000-0000-4000-8000-0000000000d1",
			"organization_id": "00000000-0000-4000-8000-0000000000c3",
			"organization": "Initech",
			"image_url": null,
			"email": "ana@example.com",
			"role": "developer",
			"invited_by": "bill@initech.example",
			"expires_at": "2026-12-11T09:00:00Z",
		})),
	);
	cache.set_query_data(
		&client::setup_invitation(),
		SETUP_LINK.to_owned(),
		from!(json!({
			"organization_id": "00000000-0000-4000-8000-0000000000c1",
			"organization": "Acme Corp",
			"image_url": null,
			"parts": { "domains": false, "sso": true, "directory": true },
			"email": "ana@example.com",
			"invited_by": "grace@acme.example",
			"expires_at": "2026-12-12T09:00:00Z",
			"claimed": false,
			"yours": false,
			"access": null,
		})),
	);
}

fn ana_s_settings(working: Working) -> World {
	World {
		settings: Some(working),
		..World::ana(Vec::new())
	}
}

fn settings_of(org: &str) -> Route {
	Route::OrgSettings(OrgSettings {
		org: org.to_owned(),
	})
}

#[test]
fn organisation_settings_are_the_drop_in_page_in_the_console_s_look() {
	let world = ana_s_settings(Working::In("ana", "ana"));
	snapshot_screen("organization_settings", |width| {
		Screen::open(settings_of("ana"), &world, width)
	});

	let mut screen = Screen::open(settings_of("ana"), &world, DESKTOP);
	let semantics = screen.semantics();
	for shown in [
		"link \"Settings for ana\" [current=page]",
		"heading(3) \"Single sign-on\"",
		"heading(3) \"Sign-in policy\"",
		"heading(3) \"Directory sync\"",
		"heading(3) \"IT admin setup\"",
		"heading(1) \"Personal account settings\"",
		"heading(3) \"Personal account\"",
		"Your username, name and logo. People you invite see them.",
		"Username",
		"Your address in the console and on the command line: lower-case letters, digits and \
		 hyphens. A new username changes both, so old links and scripts stop working.",
		"heading(3) \"Leave your personal account\"",
		"Your personal account stays while your account does.",
		"heading(3) \"Delete your personal account\"",
		"It goes when you delete your account, on the Account page.",
	] {
		assert!(semantics.contains(shown), "{shown} in {semantics}");
	}
	// Someone's own account isn't an organisation to them, nor its address
	// a slug. The sections about teams (single sign-on, the sign-in policy)
	// keep their words.
	assert!(!semantics.contains("rganization"), "{semantics}");
	for gone in [
		"Organisation settings",
		"Organisation profile",
		"Leave organisation",
		"Delete organisation",
		"personal organisation",
		"your own organisation",
		"slug",
		"Slug",
	] {
		assert!(!semantics.contains(gone), "{gone} in {semantics}");
	}
	assert_eq!(screen.console.settings.asked.get_untracked(), None);

	screen
		.tester
		.tap(&Finder::text("Members"))
		.expect("the Members page");
	let members = screen.semantics();
	assert_snapshot!("organization_settings_members_semantics", members);

	for shown in ["ben@example.com", "cara@example.com"] {
		assert!(members.contains(shown), "{shown} in {members}");
	}

	assert!(!members.contains("rganization"), "{members}");
}

#[test]
fn a_real_organisation_keeps_its_own_words_on_the_settings_page() {
	let world = World {
		settings: Some(Working::In("acme", "Acme")),
		me: Some(me(&[organization("acme", "Acme", false, "owner")])),
		projects: Some(("acme".to_owned(), Vec::new())),
		..World::ana(Vec::new())
	};
	let screen = Screen::open(settings_of("acme"), &world, DESKTOP);
	let semantics = screen.semantics();

	for shown in [
		"heading(1) \"Organisation settings\"",
		"heading(3) \"Organisation profile\"",
		"Its name, slug and logo, which everyone in it sees.",
		"Slug",
		"A new slug changes both, so old links and scripts stop working.",
		"heading(3) \"Delete organisation\"",
	] {
		assert!(semantics.contains(shown), "{shown} in {semantics}");
	}
	assert!(!semantics.contains("ersonal account"), "{semantics}");
	assert!(!semantics.contains("Username"), "{semantics}");
}

#[test]
fn someone_else_s_personal_organisation_is_an_organisation_to_a_guest() {
	// Bea's personal organisation is `personal` for everyone in it; Ana,
	// invited as a viewer, doesn't see "Personal account".
	let world = World {
		settings: Some(Working::In("bea", "Bea")),
		me: Some(me(&[organization("bea", "Bea", true, "viewer")])),
		projects: Some(("bea".to_owned(), Vec::new())),
		..World::ana(Vec::new())
	};
	let screen = Screen::open(settings_of("bea"), &world, DESKTOP);
	let semantics = screen.semantics();

	for shown in [
		"group \"Organisation\"",
		"heading(1) \"Organisation settings\"",
		"heading(3) \"Organisation profile\"",
		"Slug",
		"A personal organisation goes when the account it's named for is deleted.",
	] {
		assert!(semantics.contains(shown), "{shown} in {semantics}");
	}

	for gone in ["Personal account", "Username", "Your username"] {
		assert!(!semantics.contains(gone), "{gone} in {semantics}");
	}
}

#[test]
fn organisation_settings_move_the_session_to_the_organisation_first() {
	let screen = Screen::open(
		settings_of("ana"),
		&ana_s_settings(Working::InNone),
		DESKTOP,
	);
	let semantics = screen.semantics();

	assert!(semantics.contains("Opening ana"), "{semantics}");
	assert!(!semantics.contains("Directory sync"), "{semantics}");
	assert_eq!(
		screen.console.settings.asked.get_untracked(),
		Some(ANA_ORGANIZATION.parse().expect("an ID")),
		"the page asked to work in Ana's organisation"
	);
}

#[test]
fn organisation_settings_for_someone_else_s_organisation_are_not_there() {
	let screen = Screen::open(
		settings_of("globex"),
		&ana_s_settings(Working::In("ana", "ana")),
		DESKTOP,
	);
	let semantics = screen.semantics();

	assert!(
		semantics.contains("There's no organisation at /globex"),
		"{semantics}"
	);
	assert_eq!(screen.console.settings.asked.get_untracked(), None);
}

#[test]
fn a_rename_on_the_settings_page_moves_the_console_to_the_new_slug() {
	// The drop-in page renamed it: the session's organisation has its new
	// slug and name before `whoami` does.
	let screen = Screen::open(
		settings_of("ana"),
		&ana_s_settings(Working::In("ana-labs", "Ana Labs")),
		DESKTOP,
	);
	let client = screen.console.projects.client().expect("a client");

	assert_eq!(
		client
			.get_query_data(&query_scope::<Whoami>(), &Args::new(Whoami {}))
			.map(|me| (
				me.organizations[0].slug.clone(),
				me.organizations[0].name.clone()
			)),
		Some(("ana-labs".to_owned(), "Ana Labs".to_owned())),
		"the console knows the new slug at once"
	);
}

fn join(invitation: Option<&str>) -> Route {
	Route::Join(Join {
		invitation: invitation.map(str::to_owned),
	})
}

#[test]
fn an_invitation_s_link_opens_the_join_sheet() {
	let world = World {
		links: true,
		..World::ana(Vec::new())
	};
	let screen = Screen::open(join(Some(INVITATION)), &world, DESKTOP);
	let semantics = screen.semantics();

	assert_snapshot!("join_semantics", semantics);
	assert!(
		semantics.contains("bill@initech.example invited you to join Initech as a developer."),
		"{semantics}"
	);
	assert!(semantics.contains("button \"Join\""), "{semantics}");
}

#[test]
fn signed_out_the_join_sheet_goes_through_sign_in() {
	let world = World {
		links: true,
		..World::signed_out()
	};
	let screen = Screen::open(join(Some(INVITATION)), &world, DESKTOP);
	let semantics = screen.semantics();

	assert!(semantics.contains("You've been signed out"), "{semantics}");
	assert!(!semantics.contains("button \"Join\""), "{semantics}");
}

#[test]
fn a_setup_link_opens_the_setup_sheet() {
	let world = World {
		links: true,
		..World::ana(Vec::new())
	};
	let screen = Screen::open(
		Route::Setup(Setup {
			setup: Some(SETUP_LINK.to_owned()),
		}),
		&world,
		DESKTOP,
	);
	let semantics = screen.semantics();

	assert_snapshot!("organization_setup_semantics", semantics);
	assert!(
		semantics.contains(
			"grace@acme.example asked you to set up single sign-on and directory sync for Acme Corp."
		),
		"{semantics}"
	);
	assert!(semantics.contains("button \"Start\""), "{semantics}");
}

fn environment(
	id: &str,
	name: &str,
	kind: EnvironmentKind,
	created: &str,
	scale: serde_json::Value,
) -> EnvironmentSummary {
	EnvironmentSummary {
		id: format!("00000000-0000-4000-8000-0000000000{id}")
			.parse()
			.expect("an ID"),
		name: name.to_owned(),
		kind,
		scale: serde_json::from_value(scale).expect("a scale"),
		revision: 3,
		scale_differs: kind == EnvironmentKind::Staging,
		restarts: false,
		still_over: Vec::new(),
		created_at: serde_json::from_value(json!(created)).expect("a time"),
		updated_at: serde_json::from_value(json!("2026-11-20T09:30:00Z")).expect("a time"),
	}
}

/// Ana's notes, with production, staging and two previews, listed as the
/// server might: not in the console's order.
fn notes() -> ProjectDetail {
	ProjectDetail {
		collection: projects::CollectionSettings {
			pending: true,
			..Default::default()
		},
		project: project("notes", "notes"),
		environments: vec![
			environment(
				"e1",
				"pr-80",
				EnvironmentKind::Preview,
				"2026-11-10T10:00:00Z",
				json!({ "app": { "size": "xs", "min": 0, "max": 1, "sleep": "when-idle" } }),
			),
			environment(
				"e2",
				"staging",
				EnvironmentKind::Staging,
				"2026-11-03T10:00:00Z",
				json!({ "app": { "size": "s", "min": 1, "max": 1, "sleep": "never" } }),
			),
			environment(
				"e3",
				"production",
				EnvironmentKind::Production,
				"2026-11-02T10:00:00Z",
				json!({
					"app": { "size": "s", "min": 1, "max": 3, "sleep": "never" },
					"services": { "search": { "size": "m", "min": 0, "max": 2, "sleep": "when-idle" } },
				}),
			),
			environment(
				"e4",
				"pr-81",
				EnvironmentKind::Preview,
				"2026-11-12T10:00:00Z",
				json!({ "app": { "size": "xs", "min": 0, "max": 1, "sleep": "when-idle" } }),
			),
		],
		detected: serde_json::from_value(json!({ "targets": [], "variables": [] }))
			.expect("nothing detected"),
	}
}

/// What production's cluster said: the app ready, search asleep.
fn production_running() -> EnvironmentStatus {
	serde_json::from_value(json!({
		"environment": "production",
		"cluster": "eu-central-1",
		"hostname": "notes-ana.apps.example.test",
		"reported_at": "2026-11-20T14:02:00Z",
		"processes": [
			{
				"name": "app",
				"ready": 2,
				"desired": 2,
				"image": "registry.example.test/ana/notes@sha256:3f9c2e1",
				"restarts": 1,
				"last_oom_kill_at": null,
				"state": { "state": "ready" },
			},
			{
				"name": "search",
				"ready": 0,
				"desired": 0,
				"image": "registry.example.test/ana/notes-search@sha256:9b1d0a4",
				"restarts": 0,
				"last_oom_kill_at": null,
				"state": { "state": "sleeping" },
			},
		],
	}))
	.expect("a status")
}

/// Ana with her notes in the cache, and what `environment`'s cluster said.
fn ana_s_notes(status: Option<EnvironmentStatus>) -> World {
	World {
		project: Some(("ana".to_owned(), notes())),
		status: status.map(|status| ("ana".to_owned(), "notes".to_owned(), status)),
		..World::ana(vec![project("notes", "notes"), project("blog", "Blog")])
	}
}

fn notes_overview() -> OrgProject {
	OrgProject {
		org: "ana".to_owned(),
		project: "notes".to_owned(),
	}
}

fn notes_in(env: &str) -> OrgProjectEnv {
	OrgProjectEnv {
		org: "ana".to_owned(),
		project: "notes".to_owned(),
		env: env.to_owned(),
	}
}

/// Where the links labelled `label` go: every one of them, the same place.
fn href(screen: &Screen, label: &str) -> String {
	let hrefs: Vec<String> = screen
		.tester
		.find_all(&Finder::label(label))
		.into_iter()
		.map(|widget| {
			widget
				.props
				.href()
				.unwrap_or_else(|| panic!("{label} is a link"))
				.to_owned()
		})
		.collect();
	let first = hrefs
		.first()
		.unwrap_or_else(|| panic!("no link {label}"))
		.clone();
	assert!(
		hrefs.iter().all(|href| *href == first),
		"{label} goes to one place: {hrefs:?}"
	);
	first
}

#[test]
fn a_project_lists_its_environments_production_first() {
	let world = ana_s_notes(None);
	snapshot_screen("project", |width| {
		Screen::open(notes_overview(), &world, width)
	});

	let screen = Screen::open(notes_overview(), &world, DESKTOP);
	let semantics = screen.semantics();
	let order = ["production", "staging", "pr-81", "pr-80"].map(|name| {
		semantics
			.find(&format!("button \"Workings: {name}\""))
			.expect(name)
	});
	assert!(
		order.is_sorted(),
		"production, staging, then the newest preview first: {semantics}"
	);

	for name in ["production", "staging", "pr-81", "pr-80"] {
		assert_eq!(
			href(&screen, name),
			format!("/ana/notes/{name}"),
			"the card's title"
		);
	}

	assert_eq!(
		href(&screen, "notes: overview"),
		"/ana/notes",
		"the top bar names the project"
	);
	for words in [
		"s, 256 MiB",
		"1–3 instances",
		"always on",
		"m, 512 MiB",
		"up to 2 instances",
		"sleeps when idle",
		"Scale changed: the next deployment keeps it; after that leptoskit.toml sets the scale again",
	] {
		screen.shows(words);
	}
}

#[test]
fn a_project_card_opens_the_project() {
	let screen = Screen::open(
		Org {
			org: "ana".to_owned(),
		},
		&ana_s_notes(None),
		DESKTOP,
	);

	// The rail's link and the card's title.
	assert_eq!(screen.tester.find_all(&Finder::label("notes")).len(), 2);
	assert_eq!(href(&screen, "notes"), "/ana/notes");
	assert_eq!(href(&screen, "Blog"), "/ana/blog");
}

fn test_mcp_policy_view(env: &str, kind: EnvironmentKind, mode: TestMcpMode) -> TestMcpPolicyView {
	let is_prod = kind == EnvironmentKind::Production;
	TestMcpPolicyView {
		organization: "ana".to_owned(),
		project: "notes".to_owned(),
		environment: env.to_owned(),
		environment_kind: kind,
		mode,
		active: mode != TestMcpMode::Disabled,
		window_expires_at: None,
		allowed_domains: vec![if is_prod {
			"canary.invalid".to_owned()
		} else {
			"test.invalid".to_owned()
		}],
		max_active_users: if is_prod { 10 } else { 200 },
		max_ttl_minutes: if is_prod { 60 } else { 4320 },
		allow_rpc_bridge: !is_prod,
		reason: None,
		updated_at: None,
		endpoint_path: format!("/api/ana/notes/{env}/test-mcp"),
		endpoint_url: format!("https://cloud.example.test/api/ana/notes/{env}/test-mcp"),
		swept_accounts: None,
	}
}

#[test]
fn an_environment_says_what_runs_and_its_switch_keeps_the_page() {
	let world = World {
		app: Some(notes_app("production")),
		test_mcp: Some((
			"ana".to_owned(),
			"notes".to_owned(),
			test_mcp_policy_view(
				"production",
				EnvironmentKind::Production,
				TestMcpMode::Disabled,
			),
		)),
		..ana_s_notes(Some(production_running()))
	};
	snapshot_screen("environment", |width| {
		Screen::open(notes_in("production"), &world, width)
	});

	let screen = Screen::open(notes_in("production"), &world, DESKTOP);
	assert_eq!(href(&screen, "staging"), "/ana/notes/staging");
	assert_eq!(href(&screen, "pr-81"), "/ana/notes/pr-81");
	assert_eq!(
		href(&screen, "notes-ana.apps.example.test"),
		"https://notes-ana.apps.example.test"
	);
	screen.shows("ready: 2 of 2 instances (restarted once).");
	screen.shows("asleep: the next request wakes it.");
	screen.shows("Test & Seeding MCP");
	screen.shows("Open 1h break-glass window");
	screen.shows("Enable canary mode");
}

#[test]
fn an_environment_shows_test_mcp_controls_for_staging() {
	let mut staging_running = production_running();
	staging_running.environment = "staging".to_owned();
	let world = World {
		test_mcp: Some((
			"ana".to_owned(),
			"notes".to_owned(),
			test_mcp_policy_view("staging", EnvironmentKind::Staging, TestMcpMode::Disabled),
		)),
		..ana_s_notes(Some(staging_running))
	};
	let screen = Screen::open(notes_in("staging"), &world, DESKTOP);
	screen.shows("Test & Seeding MCP");
	screen.shows("Enable Test MCP");
}

#[test]
fn an_environment_sums_up_its_app_s_users_for_those_who_see_them() {
	let world = World {
		app: Some(notes_app("production")),
		..ana_s_notes(Some(production_running()))
	};
	let screen = Screen::open(notes_in("production"), &world, DESKTOP);
	for words in [
		"1,204",
		"In the last 30 days, 38 signed up and 410 were active.",
		"People sign in with emailed codes, passkeys and Google.",
		"People whose role is admin need a second step; for everyone else it's up to them.",
	] {
		screen.shows(words);
	}
	assert_eq!(href(&screen, "App users"), "/ana/notes/production/users");
	let semantics = screen.semantics();
	assert!(
		semantics.contains("button \"Workings: App users\""),
		"{semantics}"
	);

	// Until the app answers, the card waits.
	let screen = Screen::open(
		notes_in("production"),
		&ana_s_notes(Some(production_running())),
		DESKTOP,
	);
	let semantics = screen.semantics();
	assert!(semantics.contains("Loading the app's users"), "{semantics}");

	// A viewer doesn't see the app's users, so there's no card.
	let world = World {
		app: world.app,
		..notes_in_role("viewer", None, Some(production_running()))
	};
	let screen = Screen::open(notes_in("production"), &world, DESKTOP);
	let semantics = screen.semantics();
	assert!(!semantics.contains("1,204"), "{semantics}");
	assert!(!semantics.contains("app's users"), "{semantics}");
}

#[test]
fn an_environment_with_nothing_shipped_says_how_to_ship_to_it() {
	let world = ana_s_notes(Some(
		serde_json::from_value(json!({
			"environment": "staging",
			"cluster": null,
			"hostname": null,
			"reported_at": null,
			"processes": [],
		}))
		.expect("a status"),
	));
	snapshot_screen("environment_unshipped", |width| {
		Screen::open(notes_in("staging"), &world, width)
	});

	let screen = Screen::open(notes_in("staging"), &world, DESKTOP);
	screen.shows("Nothing has shipped to staging yet.");
	screen.shows("lk cloud deploy --environment staging");
}

#[test]
fn an_environment_waits_for_its_project_and_its_cluster() {
	let loading = Screen::open(notes_in("production"), &World::ana(Vec::new()), DESKTOP);
	assert!(
		loading.semantics().contains("Loading the environment"),
		"{}",
		loading.semantics()
	);

	let screen = Screen::open(notes_in("production"), &ana_s_notes(None), DESKTOP);
	let semantics = screen.semantics();
	assert!(semantics.contains("Loading what's running"), "{semantics}");
	assert!(semantics.contains("heading(2) \"Scale\""), "{semantics}");
}

#[test]
fn a_project_or_environment_that_is_not_there_says_so() {
	let screen = Screen::open(notes_in("nope"), &ana_s_notes(None), DESKTOP);
	screen.shows("notes has no environment nope.");
	assert_eq!(href(&screen, "Go to notes"), "/ana/notes");

	let screen = Screen::open(
		OrgProject {
			org: "acme".to_owned(),
			project: "notes".to_owned(),
		},
		&ana_s_notes(None),
		DESKTOP,
	);
	screen.shows("There's no organisation at /acme, or you can't see it.");
}

/// Bo, one of the notes app's users.
const BO: &str = "00000000-0000-4000-8000-0000000000b0";

/// The notes app's users and organizations in `env`, as the cloud passes
/// them on.
fn notes_app(env: &str) -> AppLists {
	AppLists {
		routes: format!("/api/ana/notes/{env}/operator"),
		accounts: json!([
			{
				"id": BO,
				"email": "bo@example.com",
				"created_at": "2026-11-21T09:00:00Z",
				"disabled": false,
				"locked": false,
			},
			{
				"id": "00000000-0000-4000-8000-0000000000b1",
				"email": "cy@example.com",
				"created_at": "2026-11-20T09:00:00Z",
				"disabled": true,
				"locked": false,
			},
		]),
		account: json!({
			"id": BO,
			"created_at": "2026-11-21T09:00:00Z",
			"disabled": null,
			"locked_until": null,
			"operator": false,
			"emails": [{
				"id": "00000000-0000-4000-8000-0000000000a1",
				"email": "bo@example.com",
				"primary": true,
				"verified_at": "2026-11-21T09:00:00Z",
				"created_at": "2026-11-21T09:00:00Z",
			}],
			"mfa": { "totp": false, "recovery_codes": 0, "passkeys": 0, "password": false },
			"passkeys": [],
			"identities": [],
			"wallets": [],
			"devices": [],
			"activity": [],
			"organizations": [{
				"id": "00000000-0000-4000-8000-0000000000c1",
				"slug": "bakery",
				"name": "Bo's Bakery",
				"role": "member",
				"joined_at": "2026-11-22T09:00:00Z",
			}],
		}),
		organizations: json!([{
			"id": "00000000-0000-4000-8000-0000000000c1",
			"slug": "bakery",
			"name": "Bo's Bakery",
			"image_url": null,
			"members": 3,
			"created_at": "2026-11-22T09:00:00Z",
		}]),
		summary: json!({
			"accounts": 1204,
			"signed_up": 38,
			"active": 410,
			"days": 30,
			"methods": ["email", "passkey"],
			"providers": [{ "id": "google", "name": "Google" }],
			"second_step_required": false,
			"second_step_roles": ["admin"],
			"organizations": true,
		}),
	}
}

/// Ana's notes in `role`, with production running and its app's users.
fn notes_users(role: &str) -> World {
	World {
		app: Some(notes_app("production")),
		..notes_in_role(role, None, Some(production_running()))
	}
}

/// Ana's notes for someone with `role` in her organisation, and `given` on
/// notes alone when it is.
fn notes_in_role(role: &str, given: Option<&str>, status: Option<EnvironmentStatus>) -> World {
	use leptoskit_cloud::access::ProjectRole;

	let organization = organization("ana", "ana", true, role);
	let given = given.map(|given| from!(json!(given)));
	let role = ProjectRole::stronger(organization.role.in_projects(), given)
		.expect("they see the project");
	let world = ana_s_notes(status);
	let mut notes = notes();
	notes.project.role = role;
	let mut projects = vec![notes.project.clone()];
	if let Some(reaches) = organization.role.in_projects() {
		let mut blog = project("blog", "Blog");
		blog.role = reaches;
		projects.push(blog);
	}

	World {
		me: Some(me(&[organization])),
		projects: Some(("ana".to_owned(), projects)),
		project: Some(("ana".to_owned(), notes)),
		..world
	}
}

fn notes_users_in(env: &str) -> EnvUsers {
	EnvUsers {
		org: "ana".to_owned(),
		project: "notes".to_owned(),
		env: env.to_owned(),
	}
}

#[test]
fn an_environment_s_users_are_the_app_s_own() {
	let world = notes_users("owner");
	snapshot_screen("environment_users", |width| {
		Screen::open(notes_users_in("production"), &world, width)
	});

	let mut screen = Screen::open(notes_users_in("production"), &world, DESKTOP);
	let semantics = screen.semantics();
	assert!(
		semantics.contains("link \"App users\" [current=page]"),
		"{semantics}"
	);
	assert_eq!(
		href(&screen, "App orgs"),
		"/ana/notes/production/organizations"
	);
	assert_eq!(
		href(&screen, "staging"),
		"/ana/notes/staging/users",
		"the switch keeps the section"
	);

	screen
		.tester
		.tap(&Finder::label("Open bo@example.com"))
		.expect("each user opens");
	assert_eq!(
		screen.console.navigation().current(),
		Route::EnvUser(EnvUser {
			org: "ana".to_owned(),
			project: "notes".to_owned(),
			env: "production".to_owned(),
			user: BO.to_owned(),
		})
	);
}

#[test]
fn signing_in_as_a_production_user_waits_for_a_reason() {
	let world = notes_users("admin");
	let route = EnvUser {
		org: "ana".to_owned(),
		project: "notes".to_owned(),
		env: "production".to_owned(),
		user: BO.to_owned(),
	};
	let mut screen = Screen::open(route.clone(), &world, DESKTOP);
	let semantics = screen.semantics();
	assert!(
		semantics.contains("link \"App users\" [current=page]"),
		"{semantics}"
	);
	screen.shows("Member");
	assert_eq!(
		href(&screen, "staging"),
		"/ana/notes/staging/users",
		"another environment's app has its own users"
	);

	screen
		.tester
		.tap(&Finder::role(NativeKind::Button, "Sign in as them"))
		.expect("ask to sign in as them");
	screen.tester.pump();
	screen.shows("Their activity and the audit log keep what you write.");
	let go = screen
		.tester
		.find(&Finder::role(NativeKind::Button, "Sign in as them"))
		.expect("the button");
	assert_eq!(go.props.enabled, Some(false), "not without a reason");
}

#[test]
fn signing_in_as_a_staging_user_asks_why_and_goes_on_without() {
	let world = World {
		app: Some(notes_app("staging")),
		status: Some((
			"ana".to_owned(),
			"notes".to_owned(),
			serde_json::from_value(json!({
				"environment": "staging",
				"cluster": "eu-central-1",
				"hostname": "notes-ana-staging.apps.example.test",
				"reported_at": null,
				"processes": [],
			}))
			.expect("a status"),
		)),
		..notes_users("developer")
	};
	let mut screen = Screen::open(
		EnvUser {
			org: "ana".to_owned(),
			project: "notes".to_owned(),
			env: "staging".to_owned(),
			user: BO.to_owned(),
		},
		&world,
		DESKTOP,
	);
	assert!(
		!screen.semantics().contains("As a developer"),
		"a developer changes users outside production"
	);
	screen
		.tester
		.tap(&Finder::role(NativeKind::Button, "Sign in as them"))
		.expect("ask to sign in as them");
	screen.tester.pump();
	screen.shows("Optional. Their activity and the audit log keep what you write.");
	let go = screen
		.tester
		.find(&Finder::role(NativeKind::Button, "Sign in as them"))
		.expect("the button");
	assert_eq!(go.props.enabled, Some(true));
}

#[test]
fn a_developer_sees_production_s_users_and_who_changes_them() {
	let screen = Screen::open(
		notes_users_in("production"),
		&notes_users("developer"),
		DESKTOP,
	);
	screen.shows(
		"As a developer, you can see production's users; the organisation's owners and admins change them.",
	);
}

#[test]
fn a_viewer_does_not_see_the_app_s_users() {
	let screen = Screen::open(
		notes_users_in("production"),
		&notes_users("viewer"),
		DESKTOP,
	);
	let semantics = screen.semantics();
	screen.shows("As a viewer on notes, you don't see the app's users.");
	assert!(!semantics.contains("button \"Users\""), "{semantics}");
	assert!(!semantics.contains("bo@example.com"), "{semantics}");
}

#[test]
fn an_environment_without_the_platform_routes_says_setup_is_optional() {
	let production = notes()
		.environments
		.into_iter()
		.find(|environment| environment.name == "production")
		.expect("production");
	let world = notes_users("owner");

	for (kind, route, search, title) in [
		(
			Kind::Users,
			Route::EnvUsers(notes_users_in("production")),
			"Search accounts",
			"App users are optional",
		),
		(
			Kind::Organisations,
			Route::EnvOrganizations(EnvOrganizations {
				org: "ana".to_owned(),
				project: "notes".to_owned(),
				env: "production".to_owned(),
			}),
			"Search organisations",
			"App organisations are optional",
		),
	] {
		let section = Section::OptionalSetup(production.clone());
		let screen = Screen::view_on(route.clone(), &world, DESKTOP, move |console, _| {
			users::view(console, &section, kind, |_| View())
		});
		let semantics = screen.semantics();
		screen.shows(title);
		screen.shows("the app keeps running as it is");
		screen.shows("[auth]");
		screen.shows("auth-platform");
		screen.shows("lk cloud deploy --org ana --project notes --url https://cloud.example.test");
		assert!(!semantics.contains("Couldn't load"), "{semantics}");
		assert!(!semantics.contains(search), "{semantics}");
		assert!(!semantics.contains("button \"Try again\""), "{semantics}");

		let section = Section::Failed("the app refused the cloud's call".to_owned());
		let screen = Screen::view_on(route, &world, DESKTOP, move |console, _| {
			users::view(console, &section, kind, |_| View())
		});
		let semantics = screen.semantics();
		screen.shows("Couldn't load the app's users.");
		screen.shows("The app refused the cloud's call.");
		screen.shows("Try again");
		assert!(!semantics.contains("optional"), "{semantics}");
		assert!(!semantics.contains(search), "{semantics}");
	}
}

#[test]
fn the_overview_keeps_optional_app_auth_apart_from_genuine_errors() {
	let production = notes()
		.environments
		.into_iter()
		.find(|environment| environment.name == "production")
		.expect("production");
	let page = |auth| EnvironmentPage {
		environment: production.clone(),
		status: Load::Ready(production_running()),
		users: Some(AppUsers {
			href: "/ana/notes/production/users".to_owned(),
			auth,
		}),
		test_mcp: None,
		project_slug: "notes".to_owned(),
		organization: organization("ana", "ana", true, "owner"),
		role: leptoskit_cloud::access::ProjectRole::Admin,
		free: Some(true),
		sells: Some(false),
		operator: false,
	};
	let world = notes_users("owner");

	let optional = page(AppAuth::OptionalSetup);
	let screen = Screen::view_on(
		Route::OrgProjectEnv(notes_in("production")),
		&world,
		DESKTOP,
		move |console, navigation| environment::view(console, navigation, Some(&optional)),
	);
	let semantics = screen.semantics();
	screen.shows("App users are optional");
	screen.shows("the app keeps running as it is");
	screen.shows("[auth]");
	screen.shows("auth-platform");
	assert!(!semantics.contains("Couldn't load"), "{semantics}");
	assert!(!semantics.contains("1,204"), "{semantics}");
	assert!(!semantics.contains("Workings: App users"), "{semantics}");

	let failed = page(AppAuth::Failed(
		"the app refused the cloud's call".to_owned(),
	));
	let screen = Screen::view_on(
		Route::OrgProjectEnv(notes_in("production")),
		&world,
		DESKTOP,
		move |console, navigation| environment::view(console, navigation, Some(&failed)),
	);
	let semantics = screen.semantics();
	screen.shows("Couldn't load the app's users.");
	screen.shows("The app refused the cloud's call.");
	screen.shows("Try again");
	assert!(!semantics.contains("optional"), "{semantics}");
	assert!(!semantics.contains("Workings: App users"), "{semantics}");
}

#[test]
fn an_environment_with_nothing_shipped_has_no_users_to_show() {
	let world = World {
		status: Some((
			"ana".to_owned(),
			"notes".to_owned(),
			serde_json::from_value(json!({
				"environment": "staging",
				"cluster": null,
				"hostname": null,
				"reported_at": null,
				"processes": [],
			}))
			.expect("a status"),
		)),
		..notes_users("owner")
	};
	let screen = Screen::open(notes_users_in("staging"), &world, DESKTOP);
	screen.shows("No app users yet");
	screen.shows("Once a deployment runs in staging, the people who sign in to its app show here");
	screen.shows("lk cloud deploy --environment staging");
}

#[test]
fn an_environment_s_organisations_are_the_app_s_own() {
	let world = notes_users("owner");
	let route = EnvOrganizations {
		org: "ana".to_owned(),
		project: "notes".to_owned(),
		env: "production".to_owned(),
	};
	snapshot_screen("environment_organizations", |width| {
		Screen::open(route.clone(), &world, width)
	});
	let screen = Screen::open(route, &world, DESKTOP);
	let semantics = screen.semantics();
	assert!(
		semantics.contains("link \"App orgs\" [current=page]"),
		"{semantics}"
	);
	assert!(semantics.contains("Bo's Bakery"), "{semantics}");
}

#[test]
fn operator_can_remove_only_the_project_limit() {
	use leptoskit_cloud::operator::Ceiling;

	for width in [PHONE, DESKTOP] {
		let mut screen = operator_screen(&operator_world(), width);
		screen
			.tester
			.enter_text(&Finder::label("Organisation slug"), "ana")
			.expect("slug");
		screen
			.tester
			.tap(&Finder::label("Look up limits"))
			.expect("load");
		screen
			.tester
			.tap(&Finder::label("Unlimited projects"))
			.expect("unlimited");
		reachable(
			&screen,
			width,
			&["Save limits", "Unlimited projects", "Clear overrides"],
		);
		screen
			.tester
			.tap(&Finder::label("Save limits"))
			.expect("save");
		let request = screen
			.console
			.operator
			.save_limits
			.variables()
			.expect("limits");

		assert_eq!(request.previous.projects, Ceiling::Inherit);
		assert_eq!(request.overrides.projects, Ceiling::Unlimited);
		assert_eq!(request.overrides.custom_domains, Ceiling::Set(3));
		assert_eq!(request.overrides.require_sleep, None);
	}
}

#[test]
fn operator_edits_the_deployment_catalogue() {
	let mut screen = operator_screen(&operator_world(), DESKTOP);
	screen
		.tester
		.tap(&Finder::label("Edit catalogue"))
		.expect("edit");
	screen
		.tester
		.enter_text(&Finder::label("Project limit (optional)"), "7")
		.expect("projects");
	screen
		.tester
		.tap(&Finder::label("Edit JSON"))
		.expect("advanced");
	let form = screen
		.console
		.operator
		.catalogue_draft
		.get_untracked()
		.expect("form");
	let changed: serde_json::Value = serde_json::from_str(&form.json.expect("JSON")).expect("json");
	assert_eq!(changed["plans"][0]["limits"]["projects"], 7);
	assert_eq!(changed["plans"][0]["monthly"], 0);

	let edited = r#"{"currency":"usd","plans":[{"id":"hobby","name":"Free","monthly":0}]}"#;
	screen
		.tester
		.enter_text(&Finder::label("Price catalogue (JSON)"), edited)
		.expect("pricing");
	screen
		.tester
		.tap(&Finder::label("Save catalogue"))
		.expect("save");
	let request = screen
		.console
		.operator
		.save_catalogue
		.variables()
		.expect("catalogue");
	assert_eq!(request.revision, None);
	assert_eq!(request.json.as_deref(), Some(edited));
}

/// Acme's storefront, in someone's role: Ana works on it for Acme, Cy and
/// Dee have a role on it alone, and Eve is invited with one.
fn storefront(organization_role: &str, role: &str) -> World {
	let mut acme = organization("acme", "Acme", false, organization_role);
	"pro".clone_into(&mut acme.plan);
	let mut storefront = notes();
	storefront.project = project("storefront", "Storefront");
	storefront.project.role = from!(json!(role));

	let mut organizations = [
		organization("ana", "ana", true, "owner"),
		acme,
		organization("labs", "Labs", false, "developer"),
		organization("globex", "Globex", false, "viewer"),
	];
	for (id, organization) in (1..).zip(&mut organizations) {
		organization.id = uuid::Uuid::from_u128(id);
	}

	World {
		me: Some(me(&organizations)),
		projects: Some(("acme".to_owned(), vec![storefront.project.clone()])),
		project: Some(("acme".to_owned(), storefront)),
		people: Some((
			"acme".to_owned(),
			"storefront".to_owned(),
			json!({
				"people": [
					{ "account": ANA, "email": "ana@example.com", "organization_role": "owner",
						"given": null, "role": "admin" },
					{ "account": CY, "email": "cy@agency.example", "organization_role": "contributor",
						"given": "developer", "role": "developer" },
					{ "account": DEE, "email": "dee@example.com", "organization_role": "viewer",
						"given": "admin", "role": "admin" },
					{ "account": BO, "email": "bo@example.com", "organization_role": "billing",
						"given": null, "role": "viewer" },
				],
				"invited": [
					{ "invitation": EVE_INVITATION, "email": "eve@agency.example",
						"organization_role": "contributor", "role": "viewer",
						"expires_at": "2026-12-30T10:00:00Z" },
				],
			}),
		)),
		..World::ana(Vec::new())
	}
}

/// The account `me` gives Ana.
const ANA: &str = "00000000-0000-4000-8000-000000000002";
const CY: &str = "01952083-c710-7000-8000-00000000000c";
const DEE: &str = "01952083-c710-7000-8000-00000000000d";
const EVE_INVITATION: &str = "01952083-c710-7000-8000-00000000000e";

fn storefront_settings() -> OrgProjectSettings {
	OrgProjectSettings {
		org: "acme".to_owned(),
		project: "storefront".to_owned(),
	}
}

fn open_settings(world: &World, width: f32) -> Screen {
	Screen::open_sized(storefront_settings(), world, width, 2_700.0)
}

#[test]
fn a_project_s_settings_say_who_works_on_it_and_where_it_can_go() {
	let world = storefront("owner", "admin");
	snapshot_screen("project_settings", |width| open_settings(&world, width));

	let screen = open_settings(&world, DESKTOP);
	for words in [
		"cy@agency.example",
		"Contributor in Acme, so sees only the projects they're given",
		"Viewer in Acme",
		"eve@agency.example",
		"Invited to Acme as a contributor, until 30 December 2026",
		"ana@example.com (you), owner",
		"bo@example.com, billing",
		"Move to another organisation",
	] {
		screen.shows(words);
	}
	// It goes where the person may make projects: not to where it is, nor
	// where they only look.
	let semantics = screen.semantics();
	for (name, there) in [("ana", true), ("Labs", true), ("Globex", false)] {
		assert_eq!(
			semantics.contains(&format!("radio \"{name}\"")),
			there,
			"{name} in {semantics}"
		);
	}
	assert_eq!(href(&screen, "Overview"), "/acme/storefront");
	assert_eq!(href(&screen, "Settings"), "/acme/storefront/settings");
}

#[test]
fn a_project_s_own_admin_chooses_who_works_on_it_and_does_not_move_it() {
	let screen = open_settings(&storefront("contributor", "admin"), DESKTOP);
	let semantics = screen.semantics();

	screen.shows("cy@agency.example");
	assert!(
		!semantics.contains("Move to another organisation"),
		"{semantics}"
	);
	assert!(
		!semantics.contains("Revoke the invitation"),
		"only who manages Acme's members takes an invitation back: {semantics}"
	);
	// A contributor has no part in the bill, and doesn't see who's in Acme.
	for hidden in ["\"Billing\"", "See the members and their roles"] {
		assert!(!semantics.contains(hidden), "{hidden} in {semantics}");
	}
}

#[test]
fn a_project_s_settings_are_its_admins() {
	for (organization_role, role, said) in [
		(
			"developer",
			"developer",
			"As a developer on Storefront, you don't choose who works on it.",
		),
		(
			"contributor",
			"viewer",
			"As a viewer on Storefront, you don't choose who works on it.",
		),
	] {
		let world = storefront(organization_role, role);
		let screen = open_settings(&world, DESKTOP);
		screen.shows("Admins only");
		screen.shows(said);
		assert!(!screen.says("cy@agency.example"));

		// Nor does the overview offer them.
		let overview = Screen::open(
			OrgProject {
				org: "acme".to_owned(),
				project: "storefront".to_owned(),
			},
			&world,
			DESKTOP,
		);
		assert!(
			overview
				.tester
				.find(&Finder::test_id("section-tabs"))
				.is_err()
		);
	}
}

#[test]
fn giving_someone_a_role_checks_the_address_then_asks_the_server() {
	use leptoskit_cloud::access::ProjectRole;

	let mut screen = open_settings(&storefront("owner", "admin"), DESKTOP);
	let state = screen.console.project_settings;
	screen
		.tester
		.tap(&Finder::label("Give role"))
		.expect("Give role");
	screen.shows("Enter their email address.");
	assert!(state.give.variables().is_none());

	state.email.set("fay".to_owned());
	screen.tester.pump();
	screen
		.tester
		.tap(&Finder::label("Give role"))
		.expect("Give role");
	screen.shows("That doesn't look like an email address.");
	assert!(state.give.variables().is_none());

	state.email.set(" fay@example.com ".to_owned());
	screen.tester.pump();
	screen
		.tester
		.tap(&Finder::test_id("project-person-role-admin"))
		.expect("Admin");
	screen.shows("Everything a developer does here, and choosing who works on it and deleting it.");
	screen
		.tester
		.tap(&Finder::label("Give role"))
		.expect("Give role");
	let sent = state.give.variables().expect("it was asked");
	assert_eq!(
		(
			sent.organization.as_str(),
			sent.project.as_str(),
			sent.person.as_str(),
			sent.role
		),
		("acme", "storefront", "fay@example.com", ProjectRole::Admin)
	);
}

#[test]
fn someone_new_is_invited_to_the_project_alone() {
	use leptoskit_cloud::access::ProjectRole;
	use leptoskit_cloud::access::Role;

	let mut screen = open_settings(&storefront("admin", "admin"), DESKTOP);
	let state = screen.console.project_settings;
	state.email.set("fay@example.com".to_owned());
	// What the server's "nobody in Acme has that address" does.
	state.stranger.set(Some("fay@example.com".to_owned()));
	screen.tester.pump();
	assert_snapshot!("project_settings_inviting_semantics", screen.semantics());
	screen.shows("Nobody in Acme has the address fay@example.com. Invite them?");
	assert!(
		state.invite.variables().is_none(),
		"nothing's sent by asking"
	);

	screen
		.tester
		.tap(&Finder::label("Send invitation"))
		.expect("Send invitation");
	let sent = state.invite.variables().expect("it was asked");
	assert_eq!(
		(sent.organization.as_str(), sent.email.as_str(), sent.role),
		("acme", "fay@example.com", Role::Contributor)
	);
	assert_eq!(
		sent.projects
			.iter()
			.map(|given| (given.project.as_str(), given.role))
			.collect::<Vec<_>>(),
		[("storefront", ProjectRole::Developer)]
	);
}

#[test]
fn a_role_is_changed_and_taken_back_in_its_row() {
	use leptoskit_cloud::access::ProjectRole;
	use leptoskit_cloud_app::console::project::PersonControl;
	use leptoskit_cloud_app::console::project::PersonEdit;

	let dee: uuid::Uuid = DEE.parse().expect("an id");
	let mut screen = open_settings(&storefront("owner", "admin"), DESKTOP);
	let state = screen.console.project_settings;
	screen
		.tester
		.tap(&Finder::label("Change role: dee@example.com"))
		.expect("Change role");
	let semantics = screen.semantics();
	assert_snapshot!("project_settings_changing_semantics", semantics);
	assert!(
		screen
			.tester
			.find(&Finder::test_id(format!(
				"project-person-{DEE}-role-viewer"
			)))
			.is_err(),
		"a viewer in Acme is one here already: {semantics}"
	);
	screen
		.tester
		.tap(&Finder::test_id(format!(
			"project-person-{DEE}-role-developer"
		)))
		.expect("Developer");
	screen.tester.tap(&Finder::label("Save")).expect("Save");
	assert_eq!(
		state
			.change
			.variables()
			.map(|sent| (sent.person, sent.role)),
		Some((DEE.to_owned(), ProjectRole::Developer))
	);

	screen
		.tester
		.press_key(&Finder::label("Cancel"), KeyPress::new("Escape"))
		.expect("Escape");
	assert_eq!(state.edit.get_untracked(), PersonEdit::Idle);
	assert_eq!(
		state.back.get_untracked(),
		Some(PersonControl::Change(dee)),
		"focus goes back to Change role"
	);

	screen
		.tester
		.tap(&Finder::label("Take back the role of dee@example.com"))
		.expect("the bin");
	screen.shows("Take back the role of dee@example.com?");
	screen.shows("As a viewer in Acme, they're still a viewer here.");
	assert!(state.remove.variables().is_none(), "asking takes nothing");
	screen
		.tester
		.tap(&Finder::label("Take back"))
		.expect("Take back");
	assert_eq!(
		state.remove.variables().map(|sent| sent.person),
		Some(DEE.to_owned())
	);
}

#[test]
fn moving_a_project_asks_where_to_and_for_its_slug() {
	let mut screen = open_settings(&storefront("owner", "admin"), DESKTOP);
	let state = screen.console.project_settings.transfer;
	let press = |screen: &mut Screen| {
		screen
			.tester
			.tap(&Finder::label("Move project"))
			.expect("Move project");
	};
	press(&mut screen);
	screen.shows("Choose the organisation it goes to.");
	screen.shows("Type storefront, its slug now.");
	assert!(state.send.variables().is_none());

	screen
		.tester
		.tap(&Finder::test_id("project-move-to-labs"))
		.expect("Labs");
	screen.shows("Labs is on the Hobby plan, and pays for Storefront once it's there.");
	state.confirm.set("notes".to_owned());
	screen.tester.pump();
	press(&mut screen);
	assert!(state.send.variables().is_none(), "another project's slug");

	state.slug.set(Some("settings".to_owned()));
	state.confirm.set("storefront".to_owned());
	screen.tester.pump();
	press(&mut screen);
	screen.shows("That slug is one of the console's own addresses; choose another.");
	assert!(state.send.variables().is_none());

	state.slug.set(Some("shop".to_owned()));
	screen.tester.pump();
	press(&mut screen);
	let sent = state.send.variables().expect("it was asked");
	assert_eq!(
		(
			sent.organization.as_str(),
			sent.project.as_str(),
			sent.to.as_str(),
			sent.slug.as_deref(),
			sent.confirm.as_str()
		),
		("acme", "storefront", "labs", Some("shop"), "storefront")
	);
}

#[test]
fn a_project_that_moved_says_so_where_it_is_now_and_is_forgotten_where_it_was() {
	use leptoskit_cloud_app::console::project::Moved;
	use leptoskit_cloud_app::console::project::project_moved;

	let screen = open_settings(&storefront("owner", "admin"), DESKTOP);
	let client = screen.console.projects.client().expect("a client");
	let here = |organization: &str, slug: &str| {
		Args::new(projects::Project {
			organization: organization.to_owned(),
			slug: slug.to_owned(),
		})
	};
	let mut there = project("shop", "Storefront");
	there.role = from!(json!("developer"));
	let went = std::cell::Cell::new(false);
	project_moved(
		&client,
		"acme",
		"storefront",
		&projects::TransferredProject {
			organization: "labs".to_owned(),
			project: there.clone(),
			revoked_tokens: 1,
			removed_roles: 2,
		},
		|| {
			went.set(true);
			assert!(
				client
					.get_query_data(&query_scope::<projects::Project>(), &here("labs", "shop"))
					.is_some_and(
						|detail| detail.project == there && !detail.environments.is_empty()
					),
				"the page it goes to has what it shows"
			);
		},
	);
	assert!(went.get());
	assert!(
		client
			.get_query_data(
				&query_scope::<projects::Project>(),
				&here("acme", "storefront")
			)
			.is_none(),
		"nothing asks for it where it was"
	);

	let mut screen = Screen::open(
		OrgProject {
			org: "acme".to_owned(),
			project: "storefront".to_owned(),
		},
		&storefront("owner", "admin"),
		DESKTOP,
	);
	screen
		.console
		.project_settings
		.transfer
		.moved
		.set(Some(Moved {
			from: "ana".to_owned(),
			organization: "acme".to_owned(),
			project: "storefront".to_owned(),
			revoked_tokens: 1,
			removed_roles: 2,
		}));
	screen.tester.pump();
	screen.shows("Moved from ana: it's Acme's now, and kept running all the while.");
	screen.shows(
		"The API token bound to it was revoked, and the 2 roles given on it were taken back.",
	);
}

#[test]
fn a_contributor_sees_what_they_may_do_on_the_project_they_were_given() {
	// Their role on the project decides, not the one in the organisation,
	// which gives them nothing.
	let screen = Screen::open(
		notes_overview(),
		&notes_in_role("contributor", Some("developer"), None),
		DESKTOP,
	);
	let semantics = screen.semantics();
	screen.shows("Ship to production");
	assert!(
		!semantics.contains("lk cloud project delete"),
		"a developer doesn't delete it: {semantics}"
	);
	assert!(!semantics.contains("\"Billing\""), "{semantics}");

	let reads = Screen::open(
		notes_overview(),
		&notes_in_role("contributor", Some("viewer"), None),
		DESKTOP,
	);
	assert!(!reads.says("Ship to production"));
	assert!(
		!reads.says("See the members and their roles"),
		"a contributor doesn't see who's in the organisation"
	);

	let users = Screen::open(
		notes_users_in("production"),
		&World {
			app: Some(notes_app("production")),
			..notes_in_role("contributor", Some("admin"), Some(production_running()))
		},
		DESKTOP,
	);
	users.shows("bo@example.com");
}

#[test]
fn a_contributor_with_no_project_yet_is_told_who_gives_them_one() {
	let world = World {
		me: Some(me(&[organization("acme", "Acme", false, "contributor")])),
		projects: Some(("acme".to_owned(), Vec::new())),
		..World::ana(Vec::new())
	};
	let screen = Screen::open(
		Org {
			org: "acme".to_owned(),
		},
		&world,
		DESKTOP,
	);
	screen.shows("As a contributor in Acme, you see the projects you're given a role on");
	assert!(!screen.says("New project"));
	assert!(!screen.says("See the members and their roles"));
}

#[test]
fn organisation_settings_list_the_roles_on_each_project() {
	let world = World {
		projects: Some((
			"ana".to_owned(),
			vec![project("notes", "Notes"), project("blog", "Blog")],
		)),
		given: Some((
			"ana".to_owned(),
			json!([{
				"account": CY,
				"email": "cy@agency.example",
				"project": "notes",
				"role": "developer",
				"given_at": "2026-12-20T10:00:00Z",
			}]),
		)),
		..ana_s_settings(Working::In("ana", "ana"))
	};
	let mut screen = Screen::open(settings_of("ana"), &world, DESKTOP);
	screen
		.tester
		.tap(&Finder::role(NativeKind::Button, "Projects"))
		.or_else(|_| screen.tester.tap(&Finder::text("Projects")))
		.expect("the Projects page");
	let page = screen.semantics();
	assert_snapshot!("organization_settings_projects_semantics", page);
	screen.shows("cy@agency.example, developer");
	screen.shows("Nobody has a role on it alone.");
	assert_eq!(href(&screen, "People on Notes"), "/ana/notes/settings");
}

/// Where a made-up picture would be served from.
const PICTURE: &str = "/_leptoskit/picture/01952083-c710-7000-8000-0000000000f1";

/// The addresses of the pictures drawn, in the order they're drawn.
fn pictures_drawn(screen: &Screen) -> Vec<String> {
	screen
		.tester
		.find_all(&Finder::test_id("avatar-picture"))
		.into_iter()
		.filter_map(|picture| picture.props.source.clone())
		.collect()
}

/// The letters drawn in place of, or behind, pictures.
fn letters_drawn(screen: &Screen) -> Vec<String> {
	screen
		.tester
		.find_all(&Finder::test_id("avatar-letter"))
		.into_iter()
		.filter_map(|letter| letter.props.text.clone())
		.collect()
}

#[test]
fn a_project_shows_its_logo_and_otherwise_its_first_letter() {
	let mut notes = project("notes", "notes");
	notes.picture = Some(PICTURE.to_owned());
	let world = World::ana(vec![notes, project("blog", "Blog")]);
	let screen = Screen::open(
		Org {
			org: "ana".to_owned(),
		},
		&world,
		DESKTOP,
	);

	// Its tile in the rail and its card.
	assert_eq!(pictures_drawn(&screen), [PICTURE, PICTURE]);
	let letters = letters_drawn(&screen);
	for letter in ["N", "B"] {
		assert!(
			letters.iter().any(|drawn| drawn == letter),
			"{letter} in {letters:?}"
		);
	}
	// The name says it: the mark is never all there is.
	let semantics = screen.semantics();
	assert!(!semantics.contains("image"), "{semantics}");
	assert!(!semantics.contains(PICTURE), "{semantics}");
}

#[test]
fn a_person_and_their_organisations_show_their_pictures() {
	let mut ana = organization("ana", "ana", true, "owner");
	ana.picture = Some(PICTURE.to_owned());
	let acme = organization("acme", "Acme", false, "developer");
	let organizations = vec![ana, acme];
	let world = World {
		me: Some(me(&organizations)),
		organizations: Some(organizations),
		..World::ana(Vec::new())
	};
	let screen = Screen::open(Route::Organizations, &world, DESKTOP);

	// The account button, the rail's heading and the list's first row.
	assert_eq!(pictures_drawn(&screen), [PICTURE, PICTURE, PICTURE]);
	assert!(
		letters_drawn(&screen).iter().any(|letter| letter == "A"),
		"Acme has its letter"
	);
	screen
		.tester
		.find(&Finder::test_id("account-avatar"))
		.expect("the account button");
}

#[test]
fn a_project_s_logo_is_changed_on_its_settings() {
	let screen = open_settings(&storefront("owner", "admin"), DESKTOP);
	screen.shows("heading(2) \"Logo\"");
	screen.shows("button \"Upload a picture\"");
	assert!(
		!screen.says("button \"Remove\""),
		"there's nothing to remove"
	);

	let mut world = storefront("owner", "admin");
	if let Some((_, detail)) = &mut world.project {
		detail.project.picture = Some(PICTURE.to_owned());
	}
	let screen = open_settings(&world, DESKTOP);
	screen.shows("button \"Change\"");
	screen.shows("button \"Remove\"");

	// A developer looks after it too, without choosing who works on it.
	let screen = open_settings(&storefront("contributor", "developer"), DESKTOP);
	screen.shows("button \"Upload a picture\"");

	let screen = open_settings(&storefront("contributor", "viewer"), DESKTOP);
	assert!(!screen.says("Logo"), "{}", screen.semantics());
}

#[test]
fn an_organisation_s_logo_is_for_its_owners() {
	let world = ana_s_settings(Working::In("ana", "ana"));
	let screen = Screen::open(settings_of("ana"), &world, DESKTOP);
	// Ana's own organisation's picture is hers.
	screen.shows("Profile picture");
	screen.shows("button \"Upload a picture\"");
	assert!(
		screen
			.tester
			.find_all(&Finder::test_id("picture-row"))
			.len() == 1,
		"one row, in place of the logo's address"
	);

	let world = World {
		me: Some(me(&[organization("ana", "ana", true, "admin")])),
		..ana_s_settings(Working::In("ana", "ana"))
	};
	let screen = Screen::open(settings_of("ana"), &world, DESKTOP);
	assert!(!screen.says("Upload a picture"), "{}", screen.semantics());
}

#[test]
fn members_show_their_pictures() {
	use leptoskit_cloud::account::Members;

	let world = ana_s_settings(Working::In("ana", "ana"));
	let mut screen = Screen::open(settings_of("ana"), &world, DESKTOP);
	let client = screen
		.console
		.pictures
		.members
		.client()
		.expect("the console's cache");
	client.set_query_data(
		&query_scope::<Members>(),
		Args::new(Members {
			organization: "ana".to_owned(),
		}),
		from!(json!([
			{ "account": ANA, "email": "ana@example.com", "role": "owner",
				"joined_at": "2026-11-18T09:00:00Z", "picture": PICTURE },
			{ "account": "00000000-0000-4000-8000-000000000003", "email": "ben@example.com",
				"role": "developer", "joined_at": "2026-11-20T09:00:00Z" },
		])),
	);
	screen.console.mounted.set(true);
	screen
		.tester
		.tap(&Finder::text("Members"))
		.expect("the Members page");
	screen.tester.pump();

	assert_eq!(pictures_drawn(&screen), [PICTURE], "Ana's, beside the name");
	assert!(
		letters_drawn(&screen).iter().any(|letter| letter == "B"),
		"Ben has a letter"
	);
}

#[test]
fn the_account_page_changes_your_profile_picture() {
	let screen = Screen::open(Route::Account, &ana_s_account(), DESKTOP);
	let semantics = screen.semantics();
	let picture = semantics
		.find("heading(3) \"Profile picture\"")
		.expect("the profile picture");
	let username = semantics
		.find("heading(3) \"Username\"")
		.expect("the username");
	assert!(picture < username, "{semantics}");
	screen.shows("button \"Upload a picture\"");
}

#[test]
fn only_the_owner_can_confirm_the_suggested_collection_choices() {
	let admin = open_settings(&storefront("admin", "admin"), DESKTOP);
	assert!(!admin.says("Confirm and start collection"));
	let mut screen = open_settings(&storefront("owner", "admin"), DESKTOP);
	let send = screen.console.project_settings.save_collection;
	screen.shows("Collection is off until you confirm");
	screen.shows("Confirm and start collection");
	screen
		.tester
		.toggle(&Finder::label("Crash reports"), false)
		.unwrap();
	screen
		.tester
		.enter_text(&Finder::label("Keep usage events for (days)"), "0")
		.unwrap();

	screen.shows("Enter a whole number");
	screen
		.tester
		.enter_text(&Finder::label("Keep usage events for (days)"), "14")
		.unwrap();
	assert!(send.variables().is_none());
	screen
		.tester
		.tap(&Finder::label("Confirm and start collection"))
		.unwrap();
	let request = send.variables().expect("explicit submission");
	assert_eq!(request.confirm.as_deref(), Some("storefront"));
	assert_eq!(request.change.analytics, Some(true));
	assert_eq!(request.change.crashes, Some(false));
	assert_eq!(request.change.retention_days, Some(14));
}

#[test]
fn collection_draft_is_discarded_when_the_same_slug_names_another_project() {
	let world = storefront("owner", "admin");
	let mut screen = open_settings(&world, DESKTOP);
	let client = screen.console.projects.client().unwrap();
	let state = screen.console.project_settings;
	screen
		.tester
		.toggle(&Finder::label("Usage analytics"), false)
		.unwrap();
	screen
		.tester
		.enter_text(&Finder::label("Keep usage events for (days)"), "14")
		.unwrap();

	let (organization, mut replacement) = world.project.unwrap();
	replacement.project.id = uuid::Uuid::from_u128(1);
	let id = replacement.project.id;
	client.set_query_data(
		&query_scope::<projects::Project>(),
		Args::new(projects::Project {
			organization,
			slug: replacement.project.slug.clone(),
		}),
		replacement,
	);
	screen.tester.pump();
	screen.shows(r#"switch "Usage analytics" [checked=true]"#);
	assert!(state.save_collection.variables().is_none());

	screen
		.tester
		.toggle(&Finder::label("Crash reports"), false)
		.unwrap();
	screen
		.tester
		.tap(&Finder::label("Confirm and start collection"))
		.unwrap();
	let request = state.save_collection.variables().unwrap();
	assert_eq!(request.project_id, id);
	assert_eq!(request.change.analytics, Some(true));
	assert_eq!(request.change.crashes, Some(false));
	assert_eq!(request.change.retention_days, Some(90));
}

#[test]
fn a_late_collection_response_only_updates_the_version_it_was_sent_for() {
	use leptoskit::query::SuccessArgs;
	use leptoskit_cloud_app::console::project::collection_saved;

	let world = storefront("owner", "admin");
	let mut screen = open_settings(&world, DESKTOP);
	let client = screen.console.projects.client().unwrap();
	screen
		.tester
		.tap(&Finder::label("Confirm and start collection"))
		.unwrap();
	let variables = screen
		.console
		.project_settings
		.save_collection
		.variables()
		.unwrap();
	let (organization, original) = world.project.unwrap();
	assert_eq!(variables.project_id, original.project.id);
	let key = Args::new(projects::Project {
		organization,
		slug: original.project.slug.clone(),
	});
	let scope = query_scope::<projects::Project>();
	let saved = projects::CollectionSettings {
		analytics: true,
		crashes: true,
		revision: 1,
		..Default::default()
	};
	let finish = || {
		collection_saved(SuccessArgs {
			data: saved,
			variables: variables.clone(),
			context: (),
			client: client.clone(),
		});
	};

	let mut replacement = original.clone();
	replacement.project.id = uuid::Uuid::from_u128(1);
	let mut newer = original.clone();
	newer.collection.revision = 2;

	for other in [replacement, newer] {
		client.set_query_data(&scope, key.clone(), other.clone());
		finish();
		assert_eq!(client.get_query_data(&scope, &key), Some(other));
	}

	client.set_query_data(&scope, key.clone(), original);
	finish();
	assert_eq!(
		client.get_query_data(&scope, &key).unwrap().collection,
		saved
	);
}
