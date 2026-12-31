//! The console's pages, served beside the control plane on a real port:
//! each route answers with the right status, a signed-out visit is sent to
//! sign in and back, sign-in offers only the methods the server set up,
//! every page carries the hydration loader and no other script, no site can
//! frame a page, and a terminal signs in by approving its code on `/device`.

use std::net::SocketAddr;

use leptoskit_auth::EdgeHeaders;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_cloud::operator::ClusterFacts;
use leptoskit_cloud::server::Control;
use leptoskit_cloud::server::ControlConfig;
use leptoskit_cloud::server::DEFAULT_REGION;
use leptoskit_cloud::server::DISCOVERY_PATH;
use leptoskit_cloud::server::OAuthApp;
use leptoskit_cloud::server::SharedMailer;
use leptoskit_cloud::server::ShippingSettings;
use leptoskit_cloud::server::StorageConfig;
use leptoskit_cloud::tables::NewCluster;
use leptoskit_cloud::tables::NewPlacement;
use leptoskit_cloud_app::routes::Route;
use leptoskit_cloud_app::routes::SignIn;
use leptoskit_cloud_app::server::codes;
use leptoskit_cloud_app::server::console;
use leptoskit_db::Id;
use leptoskit_db::Json;
use leptoskit_router::Routable as _;
use reqwest::redirect::Policy;
use serde_json::Value;
use serde_json::json;

/// Signing keys for tests only.
fn keys() -> Keys {
	Keys::parse(&format!("test:{}", "A".repeat(43))).expect("test keys")
}

/// The control plane and the console on one port, as `serve` runs them.
struct Console {
	origin: String,
	db: leptoskit_db::Db,
	mailbox: Mailbox,
	client: reqwest::Client,
	/// Where the control plane keeps objects; removed when the test ends.
	_storage: tempfile::TempDir,
}

/// An answer: its status, where it redirects, and its body.
#[derive(Debug)]
struct Page {
	status: u16,
	location: Option<String>,
	content_type: Option<String>,
	cache_control: Option<String>,
	content_security_policy: Option<String>,
	x_content_type_options: Option<String>,
	referrer_policy: Option<String>,
	text: String,
}

impl Page {
	/// Whether the answer is a page. A redirect has no body to frame.
	fn is_html(&self) -> bool {
		self.content_type
			.as_deref()
			.is_some_and(|content_type| content_type.starts_with("text/html"))
	}

	/// Fails unless no site can frame the answer, whichever layer of the
	/// server produced it.
	#[track_caller]
	fn refuses_to_be_framed(&self, path: &str) -> &Self {
		let refuses = self
			.content_security_policy
			.as_deref()
			.is_some_and(|policy| {
				policy
					.split(';')
					.any(|directive| directive.trim() == "frame-ancestors 'none'")
			});
		assert!(
			refuses,
			"{path} can be framed: {:?} ({} {})",
			self.content_security_policy,
			self.status,
			self.content_type.as_deref().unwrap_or("no content type")
		);
		self
	}

	/// Fails unless the answer carries the headers every console page has:
	/// no site may frame it, a browser reads it as HTML only, and it tells
	/// no other site its address.
	#[track_caller]
	fn carries_the_page_headers(&self, path: &str) -> &Self {
		assert_eq!(
			self.content_security_policy.as_deref(),
			Some("frame-ancestors 'none'"),
			"{path}"
		);
		assert_eq!(
			self.x_content_type_options.as_deref(),
			Some("nosniff"),
			"{path}"
		);
		assert_eq!(
			self.referrer_policy.as_deref(),
			Some("no-referrer"),
			"{path}"
		);
		self
	}

	#[track_caller]
	fn expect(&self, status: u16) -> &Self {
		assert_eq!(self.status, status, "{}", self.text);
		self
	}

	#[track_caller]
	fn redirects_to(&self, location: &str) {
		assert!(
			(300..400).contains(&self.status),
			"{} {}",
			self.status,
			self.text
		);
		assert_eq!(self.location.as_deref(), Some(location));
	}

	#[track_caller]
	fn shows(&self, text: &str) -> &Self {
		assert!(
			self.text.contains(text),
			"expected {text:?} in\n{}",
			self.text
		);
		self
	}

	#[track_caller]
	fn hides(&self, text: &str) -> &Self {
		assert!(
			!self.text.contains(text),
			"unexpected {text:?} in\n{}",
			self.text
		);
		self
	}

	fn json(&self) -> Value {
		serde_json::from_str(&self.text)
			.unwrap_or_else(|error| panic!("{error}: {} {}", self.status, self.text))
	}
}

impl Console {
	async fn start(github: bool) -> Self {
		Self::start_with_options(github, false).await
	}

	async fn start_with_options(github: bool, invite_only: bool) -> Self {
		Self::start_with(github, invite_only, None).await
	}

	async fn start_with(
		github: bool,
		invite_only: bool,
		location_headers: Option<EdgeHeaders>,
	) -> Self {
		let db = leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await;
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
			.await
			.expect("a free port");
		let address: SocketAddr = listener.local_addr().expect("an address");
		let origin = format!("http://{address}");
		let mailbox = Mailbox::new();
		let storage = tempfile::tempdir().expect("a storage directory");
		let control = Control::start(
			&db,
			ControlConfig {
				origin: origin.clone(),
				keys: keys(),
				vault: Keys::single("vault", [9; 32]),
				mailer: SharedMailer::new(mailbox.clone()),
				// No test here verifies a domain: nothing asks it.
				resolver: std::sync::Arc::new(
					leptoskit_cloud::server::DnsOverHttps::new("https://dns.invalid/dns-query")
						.expect("a resolver"),
				),
				apps: None,
				github: github.then(|| OAuthApp {
					client_id: "github-client".to_owned(),
					client_secret: "github-secret".to_owned(),
				}),
				google: None,
				default_region: DEFAULT_REGION.to_owned(),
				storage: StorageConfig::Local {
					directory: storage.path().to_owned(),
				},
				apps_domain: "apps.example.test".to_owned(),
				relay: None,
				registry: Some("registry.example.test/cloud".to_owned()),
				catalogue: None,
				// The console is the test's subject: it runs unpriced, as a
				// dev control plane's operator writes.
				allow_unpriced: true,
				payments: None,
				solana_payments: None,
				rate_limits: leptoskit_cloud::server::RateLimits::default(),
				distributed_throttle: false,
				client_ip_header: None,
				location_headers,
				shipping: ShippingSettings::default(),
				invite_only,
				trial: None,
				environment_variables: leptoskit_cloud::server::EnvironmentSnapshot::default(),
				dev: None,
			},
		)
		.await
		.expect("the control plane starts");
		let router = leptoskit_cloud_app::server::router(
			&control,
			console::routes(None).merge(codes::routes(db.clone())),
		);
		tokio::spawn(async move {
			leptoskit_axum::axum::serve(listener, router)
				.await
				.expect("serve");
		});

		Self {
			origin,
			db,
			mailbox,
			_storage: storage,
			client: reqwest::Client::builder()
				.redirect(Policy::none())
				.build()
				.expect("a client"),
		}
	}

	async fn send(&self, request: reqwest::RequestBuilder) -> Page {
		let response = request.send().await.expect("the server answers");
		let header = |name| {
			response
				.headers()
				.get(name)
				.and_then(|value| value.to_str().ok())
				.map(str::to_owned)
		};
		let location = header(reqwest::header::LOCATION);
		let content_type = header(reqwest::header::CONTENT_TYPE);
		let cache_control = header(reqwest::header::CACHE_CONTROL);
		let content_security_policy = header(reqwest::header::CONTENT_SECURITY_POLICY);
		let x_content_type_options = header(reqwest::header::X_CONTENT_TYPE_OPTIONS);
		let referrer_policy = header(reqwest::header::REFERRER_POLICY);

		Page {
			status: response.status().as_u16(),
			location,
			content_type,
			cache_control,
			content_security_policy,
			x_content_type_options,
			referrer_policy,
			text: response.text().await.expect("a body"),
		}
	}

	/// `GET path` as a browser asks for a page, as someone with `cookie`,
	/// or nobody. A redirect is a `302` only for a request that accepts
	/// HTML, as a browser's navigation does.
	async fn get(&self, path: &str, cookie: Option<&str>) -> Page {
		let request = self.client.get(format!("{}{path}", self.origin)).header(
			reqwest::header::ACCEPT,
			"text/html,application/xhtml+xml,*/*;q=0.8",
		);

		let request = match cookie {
			Some(cookie) => request.header("cookie", cookie),
			None => request,
		};

		self.send(request).await
	}

	async fn post_json(&self, path: &str, body: &Value, cookie: Option<&str>) -> Page {
		let request = self
			.client
			.post(format!("{}{path}", self.origin))
			.header("origin", &self.origin)
			.json(body);

		let request = match cookie {
			Some(cookie) => request.header("cookie", cookie),
			None => request,
		};

		self.send(request).await
	}

	async fn post_form(&self, path: &str, form: &[(&str, &str)]) -> Page {
		let request = self
			.client
			.post(format!("{}{path}", self.origin))
			.form(form);
		self.send(request).await
	}

	/// Signs in with an emailed code, and returns the session cookie.
	async fn sign_in(&self, email: &str) -> String {
		self.post_json("/auth/email/send", &json!({ "email": email }), None)
			.await
			.expect(204);
		let mail = self.mailbox.latest_to(email).expect("a code was mailed");
		let code = mail
			.subject
			.rsplit(' ')
			.next()
			.expect("the subject ends with the code")
			.to_owned();
		let response = self
			.client
			.post(format!("{}/auth/email/verify", self.origin))
			.header("origin", &self.origin)
			.json(&json!({ "email": email, "code": code }))
			.send()
			.await
			.expect("verify the code");
		assert_eq!(response.status().as_u16(), 200);
		response
			.headers()
			.get("set-cookie")
			.expect("a session cookie")
			.to_str()
			.expect("ASCII")
			.split(';')
			.next()
			.expect("name=value")
			.to_owned()
	}

	/// `POST /rpc/<operation>` with a bearer token.
	async fn call(&self, operation: &str, bearer: &str) -> Page {
		let request = self
			.client
			.post(format!("{}/rpc/{operation}", self.origin))
			.header("origin", &self.origin)
			.bearer_auth(bearer)
			.json(&json!({}));
		self.send(request).await
	}

	/// Starts a terminal's sign-in where the CLI does, and returns the
	/// console address it shows: `/device`, with the code to approve.
	async fn device_page(&self) -> String {
		let discovery = self.get(DISCOVERY_PATH, None).await.expect(200).json();
		let client_id = discovery["cli_client_id"].as_str().expect("a client");
		let scope = discovery["scope"].as_str().expect("scopes");
		let started = self
			.post_form(
				"/oauth/device_authorization",
				&[("client_id", client_id), ("scope", scope)],
			)
			.await
			.expect(200)
			.json();
		started["verification_uri_complete"]
			.as_str()
			.expect("a link with the code")
			.strip_prefix(&self.origin)
			.expect("a link to the console")
			.to_owned()
	}
}

/// Holds the process's one server for a test.
///
/// A page rendered on the server calls its operations in process, through
/// the server `leptoskit_rpc` last installed, and a process has one. Tests
/// that each start a control plane would otherwise render one test's page
/// against another test's database.
async fn one_server() -> tokio::sync::MutexGuard<'static, ()> {
	static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

	ONE.lock().await
}

/// The `<script` elements in `html`, each up to its closing tag.
fn scripts(html: &str) -> Vec<&str> {
	html.match_indices("<script")
		.map(|(start, _)| {
			let rest = &html[start..];
			let end = rest
				.find("</script>")
				.map_or(rest.len(), |end| end + "</script>".len());
			&rest[..end]
		})
		.collect()
}

/// Fails unless every script in `html` is leptoskit's: the module loader that
/// imports the console's Wasm from its package path and calls `hydrate`,
/// or the JSON payload it hands the hydrating page. Nothing loads a script from
/// elsewhere, and no element carries a handler.
#[track_caller]
fn only_the_framework_loader(path: &str, html: &str) {
	let scripts = scripts(html);
	let js_url = format!("/{}/{}.js", console::PKG_PATH, console::OUTPUT_NAME);
	let wasm_url = format!("/{}/{}_bg.wasm", console::PKG_PATH, console::OUTPUT_NAME);
	let is_loader = |script: &str| {
		script.contains(&js_url) && script.contains(&wasm_url) && script.contains("hydrate()")
	};
	assert_eq!(
		scripts.iter().filter(|script| is_loader(script)).count(),
		1,
		"{path} has one hydration loader:\n{html}"
	);
	assert!(
		html.contains(&format!("<link rel=\"modulepreload\" href=\"{js_url}\"")),
		"{path} preloads the console's client:\n{html}"
	);

	let hydration_marker = format!(
		"id=\"{}\" type=\"application/json\"",
		leptoskit::web::HYDRATION_SCRIPT_ID
	);

	for script in &scripts {
		let data = script.contains(&hydration_marker);
		assert!(
			is_loader(script) || data,
			"{path} runs a script that isn't leptoskit's:\n{script}"
		);
		assert!(
			!script.contains(" src="),
			"{path} loads a script:\n{script}"
		);
	}

	for handler in [
		" onclick=",
		" onload=",
		" onerror=",
		" oninput=",
		" onsubmit=",
		" onkeydown=",
	] {
		assert!(
			!html.contains(handler),
			"{path} has an inline `{handler}` handler"
		);
	}
}

/// Fails unless `location` is the sign-in page, coming back to `next`.
#[track_caller]
fn signs_in_and_returns(page: &Page, next: &str) {
	assert!(
		(300..400).contains(&page.status),
		"{} {}",
		page.status,
		page.text
	);
	let location = page.location.as_deref().expect("a location");
	assert_eq!(
		Route::parse(location).expect("a console address"),
		Route::SignIn(SignIn {
			next: Some(next.to_owned()),
			via: None,
			auth: None,
			auth_error: None,
			auth_factors: None,
		}),
		"{location}"
	);
}

#[tokio::test]
async fn signed_out_visits_are_sent_to_sign_in_and_back() {
	let _one = one_server().await;
	let app = Console::start(false).await;

	for path in [
		"/organizations",
		"/account",
		"/acme",
		"/welcome",
		"/",
		"/device?user_code=WDJB-MJHT",
	] {
		signs_in_and_returns(&app.get(path, None).await, path);
	}

	let sign_in = app.get("/sign-in?next=%2Forganizations", None).await;
	sign_in.expect(200).shows("One account for your apps");
	only_the_framework_loader("/sign-in", &sign_in.text);
	app.get("/sign-in/email?to=ana%40example.com", None)
		.await
		.expect(200)
		.shows("Check your email")
		.shows("ana@example.com");
	app.get("/sign-in/email", None)
		.await
		.redirects_to("/sign-in");
}

#[tokio::test]
async fn signed_in_pages_render_with_their_status() {
	let _one = one_server().await;
	let app = Console::start(false).await;
	let ana = app.sign_in("ana@example.com").await;
	let cookie = Some(ana.as_str());

	let welcome = app.get("/welcome", cookie).await;
	welcome.expect(200).shows("Ship your first app");
	only_the_framework_loader("/welcome", &welcome.text);
	let personal = welcome
		.text
		.split("Projects in ")
		.nth(1)
		.and_then(|rest| rest.split(['<', '"']).next())
		.expect("the welcome names the organisation")
		.to_owned();

	app.get("/", cookie)
		.await
		.redirects_to(&format!("/{personal}"));
	app.get("/sign-in", cookie).await.redirects_to("/welcome");

	for (path, heading) in [
		("/organizations", "Your organisations"),
		("/account", "Account"),
		(&format!("/{personal}"), "No projects yet"),
		("/device", "Sign in a terminal"),
		(&format!("/{personal}/settings/billing"), "Billing"),
	] {
		let page = app.get(path, cookie).await;
		page.expect(200).shows(heading);
		only_the_framework_loader(path, &page.text);
		// A page carries the person's own data: no shared cache keeps it.
		assert_eq!(
			page.cache_control.as_deref(),
			Some("private, no-store"),
			"{path}"
		);
	}

	// A project's overview and its environment's page, once there's a
	// project.
	app.post_json(
		"/rpc/create_project",
		&json!({ "organization": personal, "slug": "notes", "name": "Notes" }),
		cookie,
	)
	.await
	.expect(200);

	for (path, shows) in [
		(format!("/{personal}/notes"), "Environments"),
		(
			format!("/{personal}/notes/production"),
			"Nothing has shipped to production yet.",
		),
		(
			format!("/{personal}/notes/production/users"),
			"No app users yet",
		),
		(
			format!("/{personal}/notes/production/organizations"),
			"No app organisations yet",
		),
	] {
		let page = app.get(&path, cookie).await;
		page.expect(200).shows(shows);
		only_the_framework_loader(&path, &page.text);
	}

	for path in [
		format!("/{personal}/missing"),
		format!("/{personal}/notes/nope"),
		format!("/{personal}/notes/nope/users"),
	] {
		app.get(&path, cookie)
			.await
			.expect(404)
			.shows("Page not found");
	}

	let missing = app.get("/someone-else", cookie).await;
	missing.expect(404).shows("Page not found");
	only_the_framework_loader("/someone-else", &missing.text);
	app.get("/acme/notes/production/42", cookie)
		.await
		.expect(404)
		.shows("Page not found");
}

/// The console's queries in the order `Console::new` makes them, by the
/// start of each scope's name.
const QUERIES_IN_ORDER: &[&str] = &[
	"leptoskit_auth::client::session",
	"leptoskit_auth::client::providers",
	"leptoskit_auth::client::wallet_settings",
	"rpc:whoami",
	"rpc:organizations",
	"rpc:project",
	"rpc:environment_status",
	"leptoskit_idp::client::device_request",
	"rpc:subscription",
	"rpc:plans",
	"rpc:usage",
	"rpc:projects",
];

/// The answers a page hands the browser: each one's number and its query's
/// scope name, in number order. A failed query's answer doesn't name its
/// query, so it's left out.
fn serialized_queries(html: &str) -> Vec<(u64, String)> {
	let open = format!(
		"<script id=\"{}\" type=\"application/json\">",
		leptoskit::web::HYDRATION_SCRIPT_ID
	);
	let Some((_, rest)) = html.split_once(&open) else {
		return Vec::new();
	};
	let Some((json, _)) = rest.split_once("</script>") else {
		return Vec::new();
	};
	let map: std::collections::BTreeMap<u64, Value> =
		serde_json::from_str(json).expect("a hydration payload map");
	map.into_iter()
		.filter_map(|(number, entry)| {
			let value = match entry {
				Value::String(raw) => serde_json::from_str(&raw).ok()?,
				other => other,
			};
			let name = value.get("data")?.get("scope_name")?.as_str()?;
			Some((number, name.to_owned()))
		})
		.collect()
}

#[tokio::test]
async fn pages_number_their_queries_in_the_order_the_console_makes_them() {
	let _one = one_server().await;
	// The browser starts every query as the console makes it, and finds each
	// answer by its number, so the server must number them in that order
	// too, or hydration reads the wrong answers and fails.
	let app = Console::start(false).await;
	let ana = app.sign_in("ana@example.com").await;
	let cookie = Some(ana.as_str());
	let discovery = app.get(DISCOVERY_PATH, None).await.expect(200).json();
	let client_id = discovery["cli_client_id"]
		.as_str()
		.expect("a client")
		.to_owned();
	let scope = discovery["scope"].as_str().expect("scopes").to_owned();
	let started = app
		.post_form(
			"/oauth/device_authorization",
			&[("client_id", &client_id), ("scope", &scope)],
		)
		.await
		.expect(200)
		.json();

	let device = format!(
		"/device?user_code={}",
		started["user_code"].as_str().expect("a user code")
	);
	app.post_json(
		"/rpc/create_project",
		&json!({ "organization": "ana", "slug": "notes", "name": "Notes" }),
		cookie,
	)
	.await
	.expect(200);

	for path in [
		"/welcome",
		"/ana",
		"/ana/notes",
		"/ana/notes/production",
		"/organizations",
		"/account",
		device.as_str(),
		"/someone-else",
	] {
		let page = app.get(path, cookie).await;
		let queries = serialized_queries(&page.text);
		let places: Vec<usize> = queries
			.iter()
			.map(|(_, name)| {
				QUERIES_IN_ORDER
					.iter()
					.position(|query| {
						// `rpc:project` names one query, not `rpc:projects` too.
						name.strip_prefix(query).is_some_and(|rest| {
							!rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')
						})
					})
					.unwrap_or_else(|| panic!("{path} hands over an unknown query {name}"))
			})
			.collect();

		assert!(
			queries.iter().any(|(_, name)| name == "rpc:whoami"),
			"{path} hands over whoami: {queries:?}"
		);
		assert!(
			places.is_sorted_by(|earlier, later| earlier < later),
			"{path} numbers its queries out of the console's order: {queries:?}"
		);

		// Away from an organisation's pages the projects wait on `whoami`,
		// which the server can't promise to wait for, so only the live page
		// asks for them, and the server's page never has them. (The
		// `/someone-else` answer is a failure, which names no query.)
		assert_eq!(
			queries.iter().any(|(_, name)| name == "rpc:projects"),
			path.starts_with("/ana"),
			"{path}: {queries:?}"
		);
		assert_eq!(
			queries.iter().any(|(_, name)| name == "rpc:project"),
			path.starts_with("/ana/notes"),
			"{path}: {queries:?}"
		);
		assert_eq!(
			queries
				.iter()
				.any(|(_, name)| name == "rpc:environment_status"),
			path == "/ana/notes/production",
			"{path}: {queries:?}"
		);
	}
}

#[tokio::test]
async fn sign_in_offers_only_the_methods_the_server_set_up() {
	let _one = one_server().await;
	let without = Console::start(false).await;
	without
		.get("/sign-in", None)
		.await
		.expect(200)
		.shows("Email me a code")
		.hides("Continue with GitHub")
		.hides("Google");

	let with = Console::start(true).await;
	let page = with.get("/sign-in", None).await;
	page.expect(200)
		.shows("Continue with GitHub")
		.shows("Email me a code")
		.hides("Google")
		.hides("github-secret");
	let github = page.text.find("Continue with GitHub").expect("GitHub");
	let email = page.text.find("Email me a code").expect("email");
	assert!(github < email, "GitHub comes first");
}

#[tokio::test]
async fn sign_in_asks_whether_an_address_has_single_sign_on() {
	let _one = one_server().await;
	let console = Console::start(false).await;
	// No organisation proved this domain, so the address gets a code; a
	// server without single sign-on would answer 404, and the sheet would
	// go straight to a code too.
	let page = console
		.post_json(
			"/auth/sso/lookup",
			&json!({ "email": "ana@example.com" }),
			None,
		)
		.await;
	page.expect(200);
	assert_eq!(page.json(), Value::Null);
}

#[tokio::test]
async fn devices_show_the_place_the_edge_says_they_signed_in_from() {
	let _one = one_server().await;
	let console = Console::start_with(false, false, Some(EdgeHeaders::cloudflare())).await;
	console
		.post_json(
			"/auth/email/send",
			&json!({ "email": "ana@example.com" }),
			None,
		)
		.await
		.expect(204);
	let mail = console
		.mailbox
		.latest_to("ana@example.com")
		.expect("a code was mailed");
	let code = mail.subject.rsplit(' ').next().expect("a code").to_owned();
	let verified = console
		.client
		.post(format!("{}/auth/email/verify", console.origin))
		.header("origin", &console.origin)
		.header("cf-ipcity", "S%C3%A3o Paulo")
		.header("cf-ipcountry", "BR")
		.json(&json!({ "email": "ana@example.com", "code": code }))
		.send()
		.await
		.expect("verify the code");
	assert_eq!(verified.status().as_u16(), 200);
	let cookie = verified
		.headers()
		.get("set-cookie")
		.and_then(|value| value.to_str().ok())
		.and_then(|value| value.split(';').next())
		.expect("a session cookie")
		.to_owned();

	let devices = console
		.send(
			console
				.client
				.get(format!("{}/auth/sessions", console.origin))
				.header("cookie", &cookie),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(
		devices[0]["place"],
		json!({ "city": "São Paulo", "country": "BR" }),
		"{devices}"
	);
}

#[tokio::test]
async fn the_faces_and_the_mark_are_served_and_kept() {
	let _one = one_server().await;
	let app = Console::start(false).await;
	let font = app
		.get("/_leptoskit/fonts/skribble-mono-playful.woff2", None)
		.await;
	font.expect(200);
	assert_eq!(font.content_type.as_deref(), Some("font/woff2"));
	app.get("/_leptoskit/fonts/skribble-noto.woff2", None)
		.await
		.expect(200);

	let favicon = app.get("/_leptoskit/favicon.svg", None).await;
	favicon.expect(200);
	assert_eq!(favicon.content_type.as_deref(), Some("image/svg+xml"));
	assert!(favicon.text.starts_with("<svg"), "{}", favicon.text);
	assert_eq!(
		favicon.cache_control.as_deref(),
		Some("public, max-age=86400")
	);
	assert!(
		favicon.content_security_policy.is_none(),
		"{:?}",
		favicon.content_security_policy
	);

	let sign_in = app.get("/sign-in", None).await;
	sign_in.expect(200);
	for expected in [
		"rel=\"icon\"",
		"type=\"image/svg+xml\"",
		"href=\"/_leptoskit/favicon.svg\"",
	] {
		assert!(
			sign_in.text.contains(expected),
			"{expected} missing from /sign-in"
		);
	}
	assert!(
		!sign_in.text.contains("href=\"data:,\""),
		"/sign-in still links an empty icon"
	);
}

/// A pull request's comment shows a code for its preview, which anyone's
/// phone can open. The cloud draws one for what it serves, and for nothing
/// else.
#[tokio::test]
async fn a_code_opens_an_environment_and_nothing_else() {
	let _one = one_server().await;
	let console = Console::start(false).await;
	let system = console.db.system("test");
	let cluster = NewCluster {
		name: "eu-one".to_owned(),
		region: DEFAULT_REGION.to_owned(),
		facts: Json(ClusterFacts::default()),
		capacity_notes: String::new(),
	}
	.insert(&system)
	.await
	.expect("a cluster");

	for (hostname, removing) in [
		("pr-42-notes-acme.apps.example.test", false),
		("pr-41-notes-acme.apps.example.test", true),
	] {
		NewPlacement {
			environment_id: Id::new(),
			cluster_id: cluster.id,
			hostname: hostname.to_owned(),
			removing,
			migrations: Json(Vec::new()),
			schema_uncertain: false,
			suspended_reason: None,
		}
		.insert(&system)
		.await
		.expect("a placement");
	}

	let code = async |hostname: &str| {
		console
			.get(&format!("/_leptoskit/codes/{hostname}"), None)
			.await
	};
	let served = code("pr-42-notes-acme.apps.example.test.svg").await;
	assert_eq!(served.status, 200);
	assert_eq!(served.content_type.as_deref(), Some("image/svg+xml"));
	assert_eq!(
		served.cache_control.as_deref(),
		Some("public, max-age=3600")
	);
	let expected =
		leptoskit::auth::client::qr_code("https://pr-42-notes-acme.apps.example.test/").unwrap();
	assert_eq!(served.text, expected.svg(8));

	for other in [
		"pr-42-notes-acme.apps.example.test",
		"pr-41-notes-acme.apps.example.test.svg",
		"elsewhere.example.com.svg",
	] {
		assert_eq!(code(other).await.status, 404, "{other}");
	}
}

#[tokio::test]
async fn a_terminal_signs_in_by_approving_its_code_on_the_device_page() {
	let _one = one_server().await;
	let app = Console::start(false).await;
	let discovery = app.get(DISCOVERY_PATH, None).await;
	let discovery = discovery.expect(200).json();
	let client_id = discovery["cli_client_id"]
		.as_str()
		.expect("a client")
		.to_owned();
	let scope = discovery["scope"].as_str().expect("scopes").to_owned();

	// The CLI starts the flow and shows its code.
	let started = app
		.post_form(
			"/oauth/device_authorization",
			&[("client_id", &client_id), ("scope", &scope)],
		)
		.await;
	let started = started.expect(200).json();
	let device_code = started["device_code"]
		.as_str()
		.expect("a device code")
		.to_owned();
	let user_code = started["user_code"]
		.as_str()
		.expect("a user code")
		.to_owned();
	let link = started["verification_uri_complete"]
		.as_str()
		.expect("a link with the code");
	let path = link
		.strip_prefix(&app.origin)
		.expect("a link to the console");

	// Signed out, the link goes to sign in and comes back.
	signs_in_and_returns(&app.get(path, None).await, path);

	// Signed in, the page asks about this code, and names the terminal.
	let ana = app.sign_in("ana@example.com").await;
	let page = app.get(path, Some(&ana)).await;
	page.expect(200)
		.shows("Does your terminal show this code?")
		.shows(&user_code)
		.shows("Approve this terminal")
		.shows("Not me, deny")
		.shows("LeptosKit CLI");
	only_the_framework_loader(path, &page.text);

	// The page's Approve sends this, from the same session.
	app.post_json(
		"/oauth/device",
		&json!({ "user_code": user_code, "approve": true }),
		Some(&ana),
	)
	.await
	.expect(204);

	// The CLI exchanges its device code, and is Ana, from the CLI.
	let tokens = app
		.post_form(
			"/oauth/token",
			&[
				("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
				("device_code", &device_code),
				("client_id", &client_id),
			],
		)
		.await;
	let tokens = tokens.expect(200).json();
	let access = tokens["access_token"].as_str().expect("an access token");
	let whoami = app.call("whoami", access).await;
	let whoami = whoami.expect(200).json();
	assert_eq!(whoami["via"], "cli");
	assert_eq!(whoami["email"], "ana@example.com");

	// The code is spent: the page says so instead of asking again.
	app.get(path, Some(&ana))
		.await
		.expect(200)
		.shows("This code has expired or was already used.")
		.hides("Approve this terminal");
}

#[tokio::test]
async fn no_site_can_frame_a_console_page() {
	let _one = one_server().await;
	// A tenant's app is served on the console's own site, so a browser sends
	// the session cookie to a console page the app frames. On these pages one
	// click inside the frame changes something, so no site may frame them.
	let app = Console::start(false).await;

	for path in [
		"/sign-in",
		"/sign-in?next=%2Faccount",
		"/sign-in/email?to=ana%40example.com",
	] {
		app.get(path, None)
			.await
			.expect(200)
			.carries_the_page_headers(path);
	}

	let ana = app.sign_in("ana@example.com").await;
	let cookie = Some(ana.as_str());

	for path in ["/account", "/device", "/ana/settings/billing"] {
		app.get(path, cookie)
			.await
			.expect(200)
			.carries_the_page_headers(path);
	}

	let device = app.device_page().await;
	app.get(&device, cookie)
		.await
		.expect(200)
		.shows("Approve this terminal")
		.carries_the_page_headers(&device);

	// What isn't a page keeps its own headers.
	let font = app
		.get("/_leptoskit/fonts/skribble-mono-playful.woff2", None)
		.await;
	font.expect(200);
	assert_eq!(
		font.cache_control.as_deref(),
		Some("public, max-age=31536000, immutable")
	);
	assert!(
		font.content_security_policy.is_none(),
		"{:?}",
		font.content_security_policy
	);
}

#[tokio::test]
async fn no_page_the_console_answers_with_can_be_framed() {
	let _one = one_server().await;
	// The control plane's own pages never pass the console's layers, so the
	// policy is checked on every answer, from whichever layer it comes.
	let app = Console::start(false).await;
	let ana = app.sign_in("ana@example.com").await;

	for cookie in [None, Some(ana.as_str())] {
		for path in [
			"/",
			"/welcome",
			"/organizations",
			"/account",
			"/acme",
			"/ana",
			"/ana/settings/billing",
			"/device?user_code=WDJB-MJHT",
			"/someone-else",
			"/sign-in",
			"/sign-in?next=%2Faccount",
			"/sign-in/email?to=ana%40example.com",
		] {
			let page = app.get(path, cookie).await;

			if page.is_html() {
				page.refuses_to_be_framed(path);
			}
		}
	}

	// The control plane's own pages: a sign-in link too broken to send back
	// to an app, and the page that posts a provider's answer again.
	app.get("/oauth/authorize?client_id=a&client_id=b", None)
		.await
		.expect(400)
		.refuses_to_be_framed("/oauth/authorize");
	let repost = app
		.post_form("/auth/callback/github", &[("code", "a"), ("state", "b")])
		.await;
	repost
		.expect(200)
		.shows("Signing in")
		.refuses_to_be_framed("/auth/callback/github");
	// That page sets its own policy, which it keeps: the script that posts
	// the answer again, and the referrer that post needs.
	let policy = repost.content_security_policy.as_deref().unwrap_or("");
	assert!(
		policy.contains("script-src 'sha256-") && policy.contains("form-action 'self'"),
		"{policy}"
	);
	assert_eq!(repost.referrer_policy.as_deref(), Some("same-origin"));
}

#[tokio::test]
async fn invite_only_cloud_gates_unadmitted_accounts_to_invitations_until_redeemed() {
	let _one = one_server().await;
	let app = Console::start_with_options(false, true).await;

	// Signed out, /invitations redirects to /sign-in and comes back.
	signs_in_and_returns(&app.get("/invitations", None).await, "/invitations");

	// Promote an operator who can issue an invite code.
	let ops = app.sign_in("ops@example.com").await;
	leptoskit_cloud::server::grant_operator(&app.db, "ops@example.com")
		.await
		.expect("grant operator");
	let issued = app
		.post_json(
			"/rpc/issue_cloud_invite",
			&json!({ "note": "console test" }),
			Some(&ops),
		)
		.await
		.expect(200)
		.json();
	let code = issued["code"].as_str().expect("invite code").to_owned();

	// A new person signs in: not admitted yet.
	let guest = app.sign_in("guest@example.com").await;
	let cookie = Some(guest.as_str());

	// Every console / home / welcome route redirects them to /invitations.
	for path in ["/", "/welcome", "/organizations", "/account"] {
		app.get(path, cookie).await.redirects_to("/invitations");
	}

	// /invitations renders the redemption sheet with real HTML <label>,
	// CLI hint, sign-out escape hatch, no extra scripts, and private headers.
	let invite_page = app.get("/invitations", cookie).await;
	invite_page
		.expect(200)
		.shows("Enter your invite code")
		.shows("guest@example.com")
		.shows("lk cloud invite redeem")
		.shows("Sign out")
		.shows("<label")
		.shows("for=\"invite-code\"")
		.carries_the_page_headers("/invitations");
	only_the_framework_loader("/invitations", &invite_page.text);
	assert_eq!(
		invite_page.cache_control.as_deref(),
		Some("private, no-store")
	);

	// Redeeming the code admits them and creates their personal organisation.
	let redeemed = app
		.post_json("/rpc/redeem_cloud_invite", &json!({ "code": code }), cookie)
		.await
		.expect(200)
		.json();
	let slug = redeemed["slug"].as_str().expect("personal org slug");

	// Now /invitations redirects them into the console and /organizations
	// loads.
	app.get("/invitations", cookie)
		.await
		.redirects_to(&format!("/{slug}"));
	app.get("/organizations", cookie)
		.await
		.expect(200)
		.shows("Your organisations");
}

#[tokio::test]
async fn collection_choices_survive_a_reload() {
	let _one = one_server().await;
	let app = Console::start(false).await;
	let ana = app.sign_in("ana@example.com").await;
	let cookie = Some(ana.as_str());
	let created = app
		.post_json(
			"/rpc/create_project",
			&json!({ "organization": "ana", "slug": "notes", "name": "Notes" }),
			cookie,
		)
		.await
		.expect(200)
		.json();
	let path = "/ana/notes/settings";
	let pending = app.get(path, cookie).await;
	pending
		.expect(200)
		.shows("Confirm and start collection")
		.shows(r#"value="90""#);

	app.post_json(
		"/rpc/set_project_collection",
		&json!({
			"organization": "ana", "project": "notes", "revision": 0,
			"project_id": created["project"]["id"],
			"change": {"analytics": false, "crashes": true, "retention_days": 14}, "confirm": "notes"
		}),
		cookie,
	)
	.await
	.expect(200);
	let saved = app.get(path, cookie).await;
	saved
		.expect(200)
		.shows("Save collection settings")
		.shows(r#"value="14""#)
		.hides("Confirm and start collection");
}
