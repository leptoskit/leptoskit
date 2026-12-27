//! A main site and an admin, in one process: the main site runs
//! `leptoskit_auth` and `leptoskit_idp` with two people, one an admin; the
//! admin signs in through it, and acts on a control service over a
//! temporary project.

#![allow(dead_code, reason = "each test file uses part of the world")]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::Response;
use http_body_util::BodyExt as _;
use leptoskit_admin::Admin;
use leptoskit_admin::MainSite;
use leptoskit_auth::Account;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthContext as _;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::OnSignUp;
use leptoskit_auth::Profile;
use leptoskit_auth::ProviderFuture;
use leptoskit_auth::ProviderHttp;
use leptoskit_auth::ProviderRequest;
use leptoskit_auth::ProviderResponse;
use leptoskit_auth::Result as AuthResult;
use leptoskit_auth::Roles;
use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_db::Tx;
use leptoskit_db::policy;
use leptoskit_db::table;
use leptoskit_deploy_console::control::Project;
use leptoskit_deploy_console::control::Service;
use leptoskit_deploy_console::control::Store;
use leptoskit_idp::ClientAuth;
use leptoskit_idp::ClientCommand;
use leptoskit_idp::ClientCommandOutput;
use leptoskit_idp::Idp;
use leptoskit_idp::NewClientSpec;
use leptoskit_idp::SigningAlgorithm;
use serde_json::Value;
use serde_json::json;
use tower::ServiceExt as _;

pub const NOTES: &str = "https://notes.example";
pub const ADMIN: &str = "https://admin.example";
pub const BASE: &str = leptoskit_admin::BASE;
const OWNER: &str = "test-only-management-owner-key-0123456789";

pub const CONFIG: &str = r#"[app]
name = "notes"
render = "ssr"

[db]
dialect = "postgres"

[infra]
name = "notes-production"
domain = "app.example.com"
location = "hel1"
server_type = "cx23"
instances = 2
ssh_key_ids = [123]
ssh_cidrs = ["192.0.2.1/32"]
account_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
zone_id = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
updates_domain = "updates.example.com"
updates_bucket = "notes-releases"
backup_bucket = "notes-backups"
image = "ghcr.io/team/notes"
registry = "ghcr.io"
registry_username = "team"

[infra.services]
relay = true

[infra.backups]
enabled = true
daily = 7

[rpc.live]
relay_url_env = "NATS_URL"
"#;

/// The main site's people, and who among them keeps the place.
#[table(name = "users")]
#[policy(all, |user, cx| cx.signed_in(|me| user.id.eq(me.account)))]
pub struct User {
	#[db(on_delete = cascade)]
	pub id: Id<Account>,
	#[db(max_len = 254)]
	pub name: String,
	pub admin: bool,
}

impl OnSignUp for User {
	async fn on_sign_up(tx: &Tx, account: Id<Account>, profile: &Profile) -> AuthResult<()> {
		let name = profile
			.email
			.as_ref()
			.map(|email| email.to_string().replace("@example.com", ""))
			.unwrap_or_default();
		NewUser {
			id: account,
			name,
			admin: false,
		}
		.insert(tx)
		.await?;
		Ok(())
	}
}

impl Roles for User {
	async fn roles(db: &Db, account: Id<Account>) -> AuthResult<Vec<String>> {
		match User::find(db, account).await? {
			Some(user) if user.admin => Ok(vec!["admin".to_owned()]),
			_ => Ok(Vec::new()),
		}
	}
}

/// The main site's real routes, answering the admin's requests to it.
#[derive(Clone)]
struct InProcess(Router);

impl ProviderHttp for InProcess {
	fn send(&self, request: ProviderRequest) -> ProviderFuture<'_> {
		let router = self.0.clone();
		Box::pin(async move {
			let url = url::Url::parse(&request.url).map_err(|error| error.to_string())?;
			let path = match url.query() {
				Some(query) => format!("{}?{query}", url.path()),
				None => url.path().to_owned(),
			};
			let mut builder = if request.method == "POST" {
				Request::post(path)
			} else {
				Request::get(path)
			};

			for (name, value) in &request.headers {
				builder = builder.header(name.as_str(), value.as_str());
			}

			let response = router
				.oneshot(
					builder
						.body(Body::from(request.body.unwrap_or_default()))
						.unwrap(),
				)
				.await
				.unwrap();
			let status = response.status().as_u16();
			let body = response.into_body().collect().await.unwrap().to_bytes();
			Ok(ProviderResponse {
				status,
				body: body.to_vec(),
			})
		})
	}
}

/// A browser with a cookie jar per site.
#[derive(Default)]
pub struct Browser {
	jars: HashMap<String, HashMap<String, String>>,
}

impl Browser {
	pub async fn send(
		&mut self,
		router: &Router,
		origin: &str,
		request: axum::http::request::Builder,
		body: Body,
	) -> Response {
		let jar = self.jars.entry(origin.to_owned()).or_default();
		let cookies = jar
			.iter()
			.map(|(name, value)| format!("{name}={value}"))
			.collect::<Vec<_>>()
			.join("; ");
		let request = if cookies.is_empty() {
			request
		} else {
			request.header(header::COOKIE, cookies)
		};

		let response = router
			.clone()
			.oneshot(request.body(body).unwrap())
			.await
			.unwrap();

		for value in response.headers().get_all(header::SET_COOKIE) {
			let value = value.to_str().unwrap();
			let (pair, attributes) = value.split_once(';').unwrap_or((value, ""));
			let (name, cookie) = pair.split_once('=').unwrap();

			if cookie.is_empty() || attributes.contains("Max-Age=0") {
				jar.remove(name);
			} else {
				jar.insert(name.to_owned(), cookie.to_owned());
			}
		}

		response
	}

	/// The cookie `name` the browser keeps for `origin`.
	pub fn cookie(&self, origin: &str, name: &str) -> Option<String> {
		self.jars.get(origin)?.get(name).cloned()
	}

	pub async fn get(&mut self, router: &Router, origin: &str, path: &str) -> Response {
		self.send(router, origin, Request::get(path), Body::empty())
			.await
	}

	/// A `GET` with `headers`, such as the `Sec-Fetch-Site` a browser sends
	/// with a navigation.
	pub async fn get_with(
		&mut self,
		router: &Router,
		origin: &str,
		path: &str,
		headers: &[(&str, &str)],
	) -> Response {
		let mut request = Request::get(path);

		for (name, value) in headers {
			request = request.header(*name, *value);
		}

		self.send(router, origin, request, Body::empty()).await
	}

	/// A `GET` the way a browser sends a link followed on `origin`'s own
	/// pages: `Sec-Fetch-Site: same-origin`.
	pub async fn follow(&mut self, router: &Router, origin: &str, path: &str) -> Response {
		self.get_with(router, origin, path, &[("sec-fetch-site", "same-origin")])
			.await
	}

	pub async fn post_json(
		&mut self,
		router: &Router,
		origin: &str,
		path: &str,
		body: Value,
	) -> Response {
		let request = Request::post(path)
			.header(header::ORIGIN, origin)
			.header(header::CONTENT_TYPE, "application/json");
		self.send(router, origin, request, Body::from(body.to_string()))
			.await
	}
}

pub fn location(response: &Response) -> String {
	assert!(response.status().is_redirection(), "{response:?}");
	response.headers()[header::LOCATION]
		.to_str()
		.unwrap()
		.to_owned()
}

pub async fn text(response: Response) -> String {
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	String::from_utf8(bytes.to_vec()).unwrap()
}

pub async fn json_body(response: Response) -> Value {
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

/// Both sites, the control service, and the project.
pub struct World {
	/// The admin itself, for the questions its routes ask.
	pub handle: Admin,
	pub notes: Router,
	pub notes_db: Db,
	mailbox: Mailbox,
	pub admin: Router,
	pub admin_db: Db,
	pub store: Store,
	pub service: Service,
	pub project: PathBuf,
	_root: tempfile::TempDir,
}

pub async fn world() -> World {
	world_with(None).await
}

/// Both sites, with the admin reading `analytics` when one is given.
pub async fn world_with(analytics: Option<leptoskit_admin::AnalyticsService>) -> World {
	world_with_options(analytics, false).await
}

/// Both sites, and whether the admin says its infrastructure is simulated.
pub async fn world_with_options(
	analytics: Option<leptoskit_admin::AnalyticsService>,
	simulated: bool,
) -> World {
	world_configured(analytics, simulated, |admin| admin).await
}

/// Both sites, with the admin reading `notifications` when one is given,
/// and deciding who may do what with `roles` when they're given.
pub async fn world_with_notifications(
	notifications: Option<leptoskit_admin::NotificationsService>,
	roles: Option<leptoskit_admin::NotificationRoles>,
) -> World {
	world_configured(None, false, move |mut admin| {
		if let Some(notifications) = notifications {
			admin = admin.notifications(notifications);
		}

		if let Some(roles) = roles {
			admin = admin.notification_roles(roles);
		}

		admin
	})
	.await
}

/// Both sites, with the admin's builder finished by `configure`.
pub async fn world_configured(
	analytics: Option<leptoskit_admin::AnalyticsService>,
	simulated: bool,
	configure: impl FnOnce(leptoskit_admin::AdminBuilder) -> leptoskit_admin::AdminBuilder,
) -> World {
	world_operating(analytics, simulated, false, configure).await
}

/// Both sites, with the admin asking the main site for `operate` when
/// `operate` says so; the main site lets it ask either way.
pub async fn world_operating(
	analytics: Option<leptoskit_admin::AnalyticsService>,
	simulated: bool,
	operate: bool,
	configure: impl FnOnce(leptoskit_admin::AdminBuilder) -> leptoskit_admin::AdminBuilder,
) -> World {
	let notes_db = Db::connect("sqlite::memory:").await.unwrap();
	let admin_db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&notes_db)
		.await
		.unwrap();
	leptoskit_db::testing::create_tables(&admin_db)
		.await
		.unwrap();

	let mailbox = Mailbox::new();
	let notes_auth = Auth::builder(&notes_db, Keys::single("notes", [5; 32]))
		.app_name("Notes")
		.origin(NOTES)
		.mailer(mailbox.clone())
		.on_sign_up::<User>()
		.roles::<User>()
		.build()
		.unwrap();
	let idp = Idp::builder(&notes_db, &notes_auth)
		.sign_in_page("/sign-in")
		.consent_page("/consent")
		.build()
		.unwrap();
	let notes = Router::new()
		.merge(notes_auth.router())
		.merge(idp.router())
		.layer(notes_auth.layer())
		.layer(idp.layer());

	let output = idp
		.run_command(&ClientCommand::Add(NewClientSpec {
			name: "Notes admin".into(),
			redirect_uris: vec![format!("{ADMIN}/auth/callback/main")],
			post_logout_redirect_uris: vec![format!("{ADMIN}{BASE}/sign-in")],
			scopes: ["openid", "email", "profile", "roles", "operate"]
				.map(str::to_owned)
				.to_vec(),
			auth_method: ClientAuth::SecretPost,
			grant_types: leptoskit_idp::default_grant_types(),
			jwks: None,
			id_token_alg: SigningAlgorithm::Es256,
			first_party: true,
			introspection: false,
			dpop_bound: false,
		}))
		.await;
	let ClientCommandOutput::Added { client, secret } = output else {
		panic!("the admin should register: {output:?}");
	};

	let root = tempfile::tempdir().unwrap();
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt as _;
		std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
	}
	let project = root.path().join("notes");
	std::fs::create_dir_all(&project).unwrap();
	std::fs::write(project.join("leptoskit.toml"), CONFIG).unwrap();
	let store = Store::open(&root.path().join("console.sqlite3")).unwrap();
	store
		.register(&Project {
			id: "notes-production".into(),
			environment: "production".into(),
			root: project.canonicalize().unwrap(),
			revision: 0,
		})
		.unwrap();
	let service = Service::new(store.clone(), OWNER, "http://localhost:4700").unwrap();

	let mut admin = Admin::builder("Notes")
		.origin(ADMIN)
		.main_site(MainSite::new(NOTES, client.client_id, secret.unwrap()).operate(operate))
		.keys(Keys::single("admin", [7; 32]))
		.database(admin_db.clone())
		.control(service.clone())
		.simulated_infrastructure(simulated)
		.provider_http(InProcess(notes.clone()));

	if let Some(analytics) = analytics {
		admin = admin.analytics(analytics);
	}

	let admin = configure(admin).build().await.unwrap();

	World {
		handle: admin.clone(),
		notes,
		notes_db,
		mailbox,
		admin: admin.router(),
		admin_db,
		store,
		service,
		project,
		_root: root,
	}
}

impl World {
	/// Signs someone in to the main site with an emailed code.
	pub async fn notes_sign_in(&self, browser: &mut Browser, address: &str) {
		let sent = browser
			.post_json(
				&self.notes,
				NOTES,
				"/auth/email/send",
				json!({ "email": address }),
			)
			.await;
		assert_eq!(sent.status(), StatusCode::NO_CONTENT);
		let mail = self.mailbox.latest_to(address).unwrap();
		let code = mail.subject.rsplit(' ').next().unwrap().to_owned();
		let verified = browser
			.post_json(
				&self.notes,
				NOTES,
				"/auth/email/verify",
				json!({ "email": address, "code": code }),
			)
			.await;
		assert_eq!(verified.status(), StatusCode::OK);
	}

	/// Moves every sign-in at the main site `minutes` into the past, as
	/// time passing would.
	pub async fn notes_signed_in_ago(&self, minutes: i64) {
		use leptoskit_db::Connection as _;

		self.notes_db
			.system("test: age the main site's sign-ins")
			.execute(leptoskit_db::Statement {
				sql: "UPDATE auth_sessions SET authenticated_at = ?1".into(),
				args: vec![leptoskit_db::Value::Timestamp(
					leptoskit_db::now() - chrono::TimeDelta::minutes(minutes),
				)],
			})
			.await
			.unwrap();
	}

	/// Who the browser is signed in to the admin as.
	pub async fn signed_in(&self, browser: &Browser) -> leptoskit_auth::SignedIn {
		let token = browser
			.cookie(ADMIN, "__Host-session")
			.expect("signed in to the admin");
		self.handle
			.auth()
			.resolve(&leptoskit_auth::SessionToken::new(token.as_str()))
			.await
			.unwrap()
			.expect("a live session")
	}

	/// Makes someone an admin at the main site.
	pub async fn promote(&self, name: &str) {
		let system = self.notes_db.system("test: promote");
		let user = User::query()
			.filter(|user| user.name.eq(name.to_owned()))
			.first(&system)
			.await
			.unwrap()
			.unwrap();
		User::update()
			.filter(|row| row.id.eq(user.id))
			.set(|row| row.admin, true)
			.run(&system)
			.await
			.unwrap();
	}

	/// Presses **Continue with Notes**, signs in on the main site (already
	/// signed in there), and follows the browser back. Returns where the
	/// admin sent it last.
	pub async fn continue_with_notes(&self, browser: &mut Browser) -> String {
		let started = browser
			.post_json(
				&self.admin,
				ADMIN,
				"/auth/oauth/start",
				json!({ "provider": "main", "redirect_to": format!("{BASE}/sign-in") }),
			)
			.await;
		assert_eq!(started.status(), StatusCode::OK);
		let url = json_body(started).await["url"].as_str().unwrap().to_owned();
		let back = location(&browser.get(&self.notes, NOTES, &url).await);
		assert!(
			back.starts_with(&format!("{ADMIN}/auth/callback/main")),
			"{back}"
		);
		location(&browser.get(&self.admin, ADMIN, &back).await)
	}

	/// Ada, an admin at the main site, signed in to the admin.
	pub async fn ada(&self) -> Browser {
		let mut ada = Browser::default();
		self.notes_sign_in(&mut ada, "ada@example.com").await;
		self.promote("ada").await;
		let to = self.continue_with_notes(&mut ada).await;
		assert!(to.contains("auth=signed_in"), "{to}");
		ada
	}
}

/// The page as an outline: each element with a test id, role, or label,
/// and every piece of text, indented by nesting. Styles and scripts are
/// left out, so a snapshot shows what's on the screen and how it's named.
pub fn outline(html: &str) -> String {
	let body = html.split_once("<body>").map_or(html, |(_, body)| body);
	let mut out = String::new();
	let mut stack: Vec<bool> = Vec::new();
	let mut rest = body;
	let depth = |stack: &[bool]| stack.iter().filter(|printed| **printed).count();

	while !rest.is_empty() {
		if let Some(after) = rest.strip_prefix("<!--") {
			rest = after.split_once("-->").map_or("", |(_, after)| after);
			continue;
		}

		if let Some(after) = rest.strip_prefix('<') {
			let (tag, after) = after.split_once('>').unwrap_or((after, ""));
			rest = after;

			if let Some(closing) = tag.strip_prefix('/') {
				if closing.trim() != "body" && closing.trim() != "html" {
					stack.pop();
				}

				continue;
			}

			let name = tag.split_whitespace().next().unwrap_or("");

			if name == "style" || name == "script" {
				rest = rest
					.split_once(&format!("</{name}>"))
					.map_or("", |(_, after)| after);
				continue;
			}

			if name == "svg" {
				rest = rest.split_once("</svg>").map_or("", |(_, after)| after);
				out.push_str(&"  ".repeat(depth(&stack)));
				out.push_str("<vector>\n");
				continue;
			}

			let attribute = |key: &str| {
				let needle = format!(" {key}=\"");
				tag.split_once(&needle).map(|(_, value)| {
					value
						.split('"')
						.next()
						.unwrap_or("")
						.replace("&amp;", "&")
						.replace("&lt;", "<")
						.replace("&gt;", ">")
						.replace("&quot;", "\"")
						.replace("&#39;", "'")
						.replace("&#x27;", "'")
				})
			};
			let mut parts = Vec::new();

			if let Some(id) = attribute("data-testid") {
				parts.push(format!("[{id}]"));
			}

			if let Some(role) = attribute("role") {
				parts.push(format!("role={role}"));
			}

			if let Some(label) = attribute("aria-label") {
				parts.push(format!("label={label:?}"));
			}

			if let Some(href) = attribute("href") {
				parts.push(format!("href={href}"));
			}

			if let Some(current) = attribute("aria-current") {
				parts.push(format!("current={current}"));
			}

			let void = tag.ends_with('/')
				|| name.starts_with('!')
				|| matches!(name, "input" | "br" | "img" | "meta" | "link" | "hr");

			if name == "input"
				&& let Some(placeholder) = attribute("placeholder")
			{
				parts.push(format!("placeholder={placeholder:?}"));
			}

			let printed = !parts.is_empty();

			if printed {
				out.push_str(&"  ".repeat(depth(&stack)));
				let _ = writeln!(out, "{name} {}", parts.join(" "));
			}

			if !void {
				stack.push(printed);
			}

			continue;
		}

		let (text, after) = rest
			.split_once('<')
			.map_or((rest, ""), |(text, after)| (text, after));
		rest = if after.is_empty() && !rest.contains('<') {
			""
		} else {
			&rest[text.len()..]
		};

		let text = text
			.replace("&amp;", "&")
			.replace("&lt;", "<")
			.replace("&gt;", ">")
			.replace("&quot;", "\"")
			.replace("&#39;", "'")
			.replace("&#x27;", "'");
		let text = text.trim();

		if !text.is_empty() {
			out.push_str(&"  ".repeat(depth(&stack)));
			let _ = writeln!(out, "{text:?}");
		}
	}

	out
}

/// Only the top-level blocks of an outline whose first line names one of
/// `test_ids`, such as `main` and `drawer-aside`: the shell around a
/// screen is snapshotted once, not on every page.
pub fn regions(outline: &str, test_ids: &[&str]) -> String {
	let mut out = String::new();
	let mut keeping = false;

	for line in outline.lines() {
		if !line.starts_with(' ') {
			keeping = test_ids.iter().any(|id| line.contains(&format!("[{id}]")));
		}

		if keeping {
			out.push_str(line);
			out.push('\n');
		}
	}

	out
}

/// The token the analytics service knows the app by.
pub const ANALYTICS_TOKEN: &str = "test-only-analytics-token-0123456789";

/// Each request the service received: its path and `Authorization` header.
pub type Authorizations = std::sync::Arc<std::sync::Mutex<Vec<(String, Option<String>)>>>;

/// The real analytics service on a local port, with every request's
/// `Authorization` header written down.
pub struct AnalyticsFixture {
	pub url: String,
	pub authorizations: Authorizations,
	_data: tempfile::TempDir,
}

/// Starts the service, migrated and listening, its live stream running.
pub async fn analytics_service() -> AnalyticsFixture {
	use leptoskit_analytics::service;
	use leptoskit_rpc::server::APP_CALLER;
	use leptoskit_rpc::server::Anonymous;
	use leptoskit_rpc::server::ServiceCallers;

	let data = tempfile::tempdir().unwrap();
	let db = Db::connect(&format!(
		"sqlite://{}",
		data.path().join("analytics.sqlite3").display()
	))
	.await
	.unwrap();
	db.migrate(service::MIGRATIONS).await.unwrap();
	let (router, live) = service::routes_with(
		db,
		Some(NOTES),
		service::IngestConfig::default(),
		ServiceCallers::new(Anonymous).caller(ANALYTICS_TOKEN, APP_CALLER),
	);
	live.start().await.unwrap();
	let authorizations = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
	let seen = authorizations.clone();
	let router = router.layer(axum::middleware::from_fn(
		move |request: axum::extract::Request, next: axum::middleware::Next| {
			let seen = seen.clone();
			async move {
				let authorization = request
					.headers()
					.get(header::AUTHORIZATION)
					.and_then(|value| value.to_str().ok())
					.map(str::to_owned);
				seen.lock()
					.unwrap()
					.push((request.uri().path().to_owned(), authorization));
				next.run(request).await
			}
		},
	));

	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let url = format!("http://{}", listener.local_addr().unwrap());
	tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

	AnalyticsFixture {
		url,
		authorizations,
		_data: data,
	}
}

impl AnalyticsFixture {
	/// The admin's connection to it, signed with `token`.
	pub fn connection(&self, token: &str) -> leptoskit_admin::AnalyticsService {
		leptoskit_admin::AnalyticsService::new(self.url.clone(), token)
	}

	pub fn app(&self) -> leptoskit_rpc::client::AppCaller {
		leptoskit_rpc::client::AppCaller::new(
			leptoskit_analytics::SERVICE,
			self.url.clone(),
			ANALYTICS_TOKEN,
		)
	}

	/// Registers typed events' fields, as the app's server does.
	pub async fn register(&self, schemas: &[(&str, &[(&str, &str)])]) {
		let schemas = schemas
			.iter()
			.map(
				|(name, fields)| leptoskit_analytics::service::catalogue::SchemaInput {
					schema_id: leptoskit_analytics::schema_id(name, fields),
					name: (*name).to_owned(),
					fields: fields
						.iter()
						.map(|(field, kind)| ((*field).to_owned(), (*kind).to_owned()))
						.collect(),
				},
			)
			.collect();
		self.app()
			.call(leptoskit_analytics::service::RegisterEvents { schemas })
			.await
			.unwrap();
	}

	/// Captures events through the service's own capture action, as the
	/// app, and waits for them to be stored.
	pub async fn capture(&self, batch: Vec<leptoskit_analytics::service::JsonEvent>) {
		let result = self
			.app()
			.call(leptoskit_analytics::service::Capture {
				sent_at: None,
				batch,
			})
			.await
			.unwrap();
		assert!(result.refused.is_empty(), "{:?}", result.refused);
	}

	/// The `Authorization` headers the service saw on its rpc routes.
	pub fn rpc_authorizations(&self) -> Vec<Option<String>> {
		self.authorizations
			.lock()
			.unwrap()
			.iter()
			.filter(|(path, _)| path.contains("/rpc/"))
			.map(|(_, authorization)| authorization.clone())
			.collect()
	}
}

/// The token the notifications service knows the app by.
pub const NOTIFICATIONS_TOKEN: &str = "test-only-notifications-token-0123456789";

/// The notifications service's people, by a name the tests use.
pub fn person(name: &str) -> uuid::Uuid {
	let n: u128 = match name {
		"ada" => 1,
		"grace" => 2,
		"alan" => 3,
		"edsger" => 4,
		other => panic!("no person called {other}"),
	};

	uuid::Uuid::from_u128(0x0A0A_0000_0000_7000_8000_0000_0000_0000 | n)
}

/// The push boundary the service sends through: it accepts every push and
/// sends nothing anywhere.
struct AcceptEverything;

impl leptoskit_notifications::service::transport::Boundary for AcceptEverything {
	fn post(
		&self,
		_request: leptoskit_notifications::service::transport::WireRequest,
	) -> std::pin::Pin<
		Box<
			dyn Future<
					Output = Result<
						leptoskit_notifications::service::transport::WireResponse,
						leptoskit_notifications::service::transport::WireError,
					>,
				> + Send
				+ '_,
		>,
	> {
		Box::pin(async {
			Ok(leptoskit_notifications::service::transport::WireResponse {
				status: 200,
				headers: Vec::new(),
				body: Vec::new(),
			})
		})
	}
}

/// The real notifications service on a local port, with APNs configured
/// over a boundary that accepts everything, and every request's
/// `Authorization` header written down.
pub struct NotificationsFixture {
	pub url: String,
	pub authorizations: Authorizations,
	_data: tempfile::TempDir,
}

/// Starts the service, migrated and listening, with no workers: a send to
/// named people lands at once, and nothing here waits for a job.
pub async fn notifications_service() -> NotificationsFixture {
	use leptoskit_notifications::service::config;
	use leptoskit_notifications::service::push;
	use leptoskit_notifications::service::transport::PushRuntime;
	use leptoskit_rpc::server::APP_CALLER;
	use leptoskit_rpc::server::Anonymous;
	use leptoskit_rpc::server::ServiceCallers;

	let data = tempfile::tempdir().unwrap();
	let db = Db::connect(&format!(
		"sqlite://{}?mode=rwc",
		data.path().join("notifications.sqlite3").display()
	))
	.await
	.unwrap();
	db.migrate(leptoskit_notifications::MIGRATIONS)
		.await
		.unwrap();
	// A key made for this run: APNs takes it, and nothing ever checks it.
	let key_p8 = {
		let document = ring::signature::EcdsaKeyPair::generate_pkcs8(
			&ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING,
			&ring::rand::SystemRandom::new(),
		)
		.unwrap();
		format!(
			"-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
			base64::Engine::encode(
				&base64::engine::general_purpose::STANDARD,
				document.as_ref()
			)
		)
	};
	let config = config::PushConfig {
		apns: Some(config::ApnsConfig {
			key_p8,
			key_id: "KEY".into(),
			team_id: "TEAM".into(),
			topic: "example.notes".into(),
			environment: config::ApnsEnvironment::Sandbox,
		}),
		fcm: None,
		web: None,
	};
	let push = push::Push {
		paused: push::Paused::default(),
		runtime: Some(std::sync::Arc::new(
			PushRuntime::build_over(&config, std::sync::Arc::new(AcceptEverything)).unwrap(),
		)),
	};
	let callers = ServiceCallers::new(Anonymous)
		.caller(NOTIFICATIONS_TOKEN, APP_CALLER)
		.forwarded_identity(leptoskit_notifications::SERVICE, NOTIFICATIONS_TOKEN);
	let (router, live) =
		leptoskit_notifications::service::routes_with_push(db, Some(NOTES), callers, push);
	live.start().await.unwrap();
	let authorizations = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
	let seen = authorizations.clone();
	let router = router.layer(axum::middleware::from_fn(
		move |request: axum::extract::Request, next: axum::middleware::Next| {
			let seen = seen.clone();
			async move {
				let authorization = request
					.headers()
					.get(header::AUTHORIZATION)
					.and_then(|value| value.to_str().ok())
					.map(str::to_owned);
				seen.lock()
					.unwrap()
					.push((request.uri().path().to_owned(), authorization));
				next.run(request).await
			}
		},
	));
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let url = format!("http://{}", listener.local_addr().unwrap());
	tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

	NotificationsFixture {
		url,
		authorizations,
		_data: data,
	}
}

impl NotificationsFixture {
	/// The admin's connection to it, signed with `token`.
	pub fn connection(&self, token: &str) -> leptoskit_admin::NotificationsService {
		leptoskit_admin::NotificationsService::new(self.url.clone(), token)
	}

	pub fn app(&self) -> leptoskit_rpc::client::AppCaller {
		leptoskit_rpc::client::AppCaller::new(
			leptoskit_notifications::SERVICE,
			self.url.clone(),
			NOTIFICATIONS_TOKEN,
		)
	}

	/// Four people with attributes and topics, a device for Ada, and two
	/// sends to named people, one of whose rows Ada read: four people the
	/// service knows, one with APNs, two sends, four rows, one read.
	pub async fn seed(&self) {
		use leptoskit_notifications::SendSpec;
		use leptoskit_notifications::SendTarget;
		use leptoskit_notifications::push::ImportEndpoint;
		use leptoskit_notifications::push::PushCredential;

		let everyone = ["ada", "grace", "alan", "edsger"].map(person).to_vec();
		let app = self.app();
		app.call(leptoskit_notifications::SetPersonAttributes {
			persons: everyone[..3].to_vec(),
			set: [("plan".to_owned(), "pro".to_owned())].into(),
			remove: Vec::new(),
		})
		.await
		.unwrap();
		app.call(leptoskit_notifications::SubscribeToTopic {
			topic: "news.product".into(),
			persons: everyone.clone(),
		})
		.await
		.unwrap();
		let imported = app
			.call(leptoskit_notifications::push::ImportPushEndpoints {
				endpoints: vec![ImportEndpoint {
					person: person("ada"),
					credential: PushCredential::Apns {
						device_token: format!("{:a<64}", "ada"),
					},
					device: leptoskit_notifications::DeviceDetails::default(),
				}],
			})
			.await
			.unwrap();
		assert_eq!(imported.imported, 1, "{imported:?}");

		for (key, title, persons) in [
			("welcome", "Welcome to Notes", everyone[..3].to_vec()),
			("invoice-paid", "Invoice paid", vec![person("ada")]),
		] {
			app.call(leptoskit_notifications::Send {
				idempotency_key: key.into(),
				spec: SendSpec {
					category: "account".into(),
					title: title.into(),
					..SendSpec::default()
				},
				target: SendTarget::Recipients(persons),
				validate_only: false,
			})
			.await
			.unwrap();
		}

		// Ada reads her welcome, as her own app would, under the identity
		// the app forwards for her.
		let ada = leptoskit_rpc::server::IdentityKey::new(
			leptoskit_notifications::SERVICE,
			NOTIFICATIONS_TOKEN,
		)
		.unwrap()
		.mint(
			person("ada"),
			std::time::SystemTime::now(),
			leptoskit_rpc::server::IDENTITY_LIFETIME,
		);
		let call = |operation: &str, body: Value| {
			reqwest::Client::new()
				.post(format!(
					"{}/_leptoskit/services/notifications/rpc/{operation}",
					self.url
				))
				.bearer_auth(&ada)
				.header(header::CONTENT_TYPE, "application/json")
				.body(body.to_string())
				.send()
		};
		let inbox = call("inbox", json!({ "page": { "limit": 10 } }))
			.await
			.unwrap()
			.text()
			.await
			.unwrap();
		let inbox: Value = serde_json::from_str(&inbox).unwrap();
		let welcome = inbox["items"]
			.as_array()
			.unwrap()
			.iter()
			.find(|item| item["title"] == "Welcome to Notes")
			.unwrap_or_else(|| panic!("{inbox}"))["id"]
			.clone();
		let read = call("mark_read", json!({ "notification": welcome }))
			.await
			.unwrap();
		assert!(read.status().is_success(), "{read:?}");

		self.authorizations.lock().unwrap().clear();
	}

	/// Three campaigns, as the admin's own screens would make them later:
	/// a draft for `news.product`, one launched for three days from now to
	/// Ada and Grace, and one launched at once to Ada, Grace and Alan,
	/// which Ada read and Alan, who left `news` first, never got. Answers
	/// their ids, in that order. Call it after
	/// [`NotificationsFixture::seed`].
	pub async fn seed_campaigns(&self) -> [uuid::Uuid; 3] {
		use leptoskit_notifications::SendSpec;
		use leptoskit_notifications::SendTarget;
		use leptoskit_notifications::campaign::CampaignDraft;

		let app = self.app();
		// Alan left `news` before any of it was sent, so a campaign in it
		// that matches him skips him.
		self.opt_out("alan", "news").await;
		let draft = |name: &str, title: &str, target: SendTarget, visible_at| CampaignDraft {
			name: name.into(),
			spec: SendSpec {
				category: "news".into(),
				title: title.into(),
				body: "From the admin's tests.".into(),
				visible_at,
				..SendSpec::default()
			},
			target: Some(target),
			note: None,
		};
		let mut ids = Vec::new();

		for (name, title, target, visible_at, launched_by) in [
			(
				"Spring sale",
				"Half price today",
				SendTarget::Topic("news.product".into()),
				None,
				None,
			),
			(
				"Winter launch",
				"Notes 2 is coming",
				SendTarget::Recipients(vec![person("ada"), person("grace")]),
				Some(chrono::Utc::now() + chrono::Duration::days(3) + chrono::Duration::hours(1)),
				Some("ada@example.com"),
			),
			(
				"Release notes",
				"What's new in Notes",
				SendTarget::Recipients(vec![person("ada"), person("grace"), person("alan")]),
				None,
				Some("grace@example.com"),
			),
		] {
			let saved = app
				.call(leptoskit_notifications::campaign::CreateCampaign {
					draft: draft(name, title, target, visible_at),
					by: "ada@example.com".into(),
				})
				.await
				.unwrap();

			if let Some(by) = launched_by {
				app.call(leptoskit_notifications::campaign::LaunchCampaign {
					id: saved.id,
					revision: saved.revision,
					by: by.into(),
					broadcast: false,
				})
				.await
				.unwrap();
			}

			ids.push(saved.id);
			// A campaign's id is minted from the clock: a moment apart, so
			// they list in the order they were made.
			tokio::time::sleep(std::time::Duration::from_millis(3)).await;
		}

		self.read_everything("ada").await;
		self.authorizations.lock().unwrap().clear();

		[ids[0], ids[1], ids[2]]
	}

	/// `count` more sends from the server to Ada, keyed `bulk-1` onwards.
	pub async fn seed_bulk(&self, count: usize) {
		use leptoskit_notifications::SendSpec;
		use leptoskit_notifications::SendTarget;

		let app = self.app();

		for n in 1..=count {
			app.call(leptoskit_notifications::Send {
				idempotency_key: format!("bulk-{n}"),
				spec: SendSpec {
					category: "account".into(),
					title: format!("Bulk {n}"),
					..SendSpec::default()
				},
				target: SendTarget::Recipients(vec![person("ada")]),
				validate_only: false,
			})
			.await
			.unwrap();
			tokio::time::sleep(std::time::Duration::from_millis(2)).await;
		}

		self.authorizations.lock().unwrap().clear();
	}

	/// Marks every row `name` can see read, as their own app would.
	async fn read_everything(&self, name: &str) {
		let inbox = self
			.call_as(name, "inbox", json!({ "page": { "limit": 50 } }))
			.await;

		for item in inbox["items"].as_array().unwrap() {
			self.call_as(name, "mark_read", json!({ "notification": item["id"] }))
				.await;
		}
	}

	/// Opts `name` out of `category`, as their own app would.
	async fn opt_out(&self, name: &str, category: &str) {
		self.call_as(
			name,
			"set_category_preference",
			json!({ "category": category, "opted_out": true }),
		)
		.await;
	}

	/// Calls the service's `operation` as `name`, under the identity the
	/// app forwards for them, and answers what it answered.
	async fn call_as(&self, name: &str, operation: &str, body: Value) -> Value {
		let signed = leptoskit_rpc::server::IdentityKey::new(
			leptoskit_notifications::SERVICE,
			NOTIFICATIONS_TOKEN,
		)
		.unwrap()
		.mint(
			person(name),
			std::time::SystemTime::now(),
			leptoskit_rpc::server::IDENTITY_LIFETIME,
		);
		let response = reqwest::Client::new()
			.post(format!(
				"{}/_leptoskit/services/notifications/rpc/{operation}",
				self.url
			))
			.bearer_auth(&signed)
			.header(header::CONTENT_TYPE, "application/json")
			.body(body.to_string())
			.send()
			.await
			.unwrap();
		assert!(response.status().is_success(), "{operation}: {response:?}");
		let text = response.text().await.unwrap();

		if text.is_empty() {
			Value::Null
		} else {
			serde_json::from_str(&text).unwrap()
		}
	}

	/// The rpc operations the service answered, by name, with the
	/// `Authorization` header each carried.
	pub fn rpc_calls(&self) -> Vec<(String, Option<String>)> {
		self.authorizations
			.lock()
			.unwrap()
			.iter()
			.filter_map(|(path, authorization)| {
				path.split_once("/rpc/")
					.map(|(_, name)| (name.to_owned(), authorization.clone()))
			})
			.collect()
	}
}
