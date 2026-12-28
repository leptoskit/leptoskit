//! An environment's users, from the console: the control plane passes each
//! call on to the app's own `/auth/operator` routes with a token it signs,
//! and here the app is a real one, trusting the cloud's issuer for its
//! environment. Who may do what follows the project's roles, a change needs
//! a recent sign-in, signing in as someone in production needs a reason,
//! and the audit log keeps each change. An API token with the `users` scope
//! reads them, and changes nothing.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::sync::Arc;
use std::sync::Mutex;

use leptoskit_auth::Account;
use leptoskit_auth::Auth;
use leptoskit_auth::Event;
use leptoskit_auth::EventKind;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::PLATFORM_HEADER;
use leptoskit_auth::Platform;
use leptoskit_auth::RequestInfo;
use leptoskit_cloud::operator::ClusterFacts;
use leptoskit_cloud::server::AppAnswer;
use leptoskit_cloud::server::AppCall;
use leptoskit_cloud::server::AppFuture;
use leptoskit_cloud::server::AppRoutes;
use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::Environment;
use leptoskit_cloud::tables::NewCluster;
use leptoskit_cloud::tables::NewPlacement;
use leptoskit_cloud::tables::Project;
use leptoskit_cloud::users::operator_routes;
use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_db::Json;
use serde_json::json;
use support::App;
use support::As;

/// Where the environment is served.
const HOSTNAME: &str = "notes-acme.apps.example.test";

/// The app the environment runs, as the control plane reaches it: the
/// calls it was sent, and, while a test sets one, what an older release
/// would answer instead.
#[derive(Clone, Debug, Default)]
struct Tenant {
	/// Where the app listens, once it does.
	at: Arc<Mutex<Option<String>>>,
	/// Each call's method and URL.
	calls: Arc<Mutex<Vec<(String, String)>>>,
	instead: Arc<Mutex<Option<AppAnswer>>>,
}

impl AppRoutes for Tenant {
	fn send(&self, call: AppCall) -> AppFuture<'_> {
		Box::pin(async move {
			self.calls
				.lock()
				.unwrap()
				.push((call.method.to_string(), call.url.clone()));

			if let Some(answer) = self.instead.lock().unwrap().clone() {
				return Ok(answer);
			}

			let at = self.at.lock().unwrap().clone().ok_or("the app isn't up")?;
			let path = call
				.url
				.strip_prefix(&format!("https://{HOSTNAME}"))
				.ok_or("another app")?;
			let mut request = reqwest::Client::new()
				.request(call.method, format!("{at}{path}"))
				.header(PLATFORM_HEADER, call.token);

			if let Some(body) = call.body {
				request = request
					.header("content-type", "application/json")
					.body(body);
			}

			let response = request.send().await.map_err(|error| error.to_string())?;
			Ok(AppAnswer {
				status: response.status().as_u16(),
				body: response
					.bytes()
					.await
					.map_err(|error| error.to_string())?
					.to_vec(),
			})
		})
	}
}

/// The cloud, Ana's organisation with its `notes` project shipped to
/// production, and the app that runs there, with Bo signed up to it.
struct Shop {
	app: App,
	tenant: Tenant,
	ana: String,
	org: String,
	/// The app's own database.
	tenant_db: Db,
	bo: Id<Account>,
}

impl Shop {
	async fn open() -> Self {
		let tenant = Tenant::default();
		let apps = Arc::new(tenant.clone());
		let app = support::app_with(
			leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await,
			move |config| config.apps = Some(apps),
		)
		.await;
		let ana = app.sign_in("ana@acme.test").await;
		let org = app.personal(As::Session(&ana)).await;
		app.project(As::Session(&ana), &org, "notes").await;
		let system = app.system();
		let production = environment(&system, "production").await;

		let cluster = NewCluster {
			name: "eu-one".to_owned(),
			region: "eu-central".to_owned(),
			facts: Json(ClusterFacts::default()),
			capacity_notes: String::new(),
		}
		.insert(&system)
		.await
		.unwrap();
		NewPlacement {
			environment_id: production.id,
			cluster_id: cluster.id,
			hostname: HOSTNAME.to_owned(),
			removing: false,
			migrations: Json(Vec::new()),
			schema_uncertain: false,
			suspended_reason: None,
		}
		.insert(&system)
		.await
		.unwrap();

		// The app, as a release gets it: the cloud's issuer, and its
		// environment's ID.
		let tenant_db = leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await;
		let mailbox = Mailbox::new();
		let auth = Auth::builder(&tenant_db, Keys::single("notes", [7; 32]))
			.mailer(mailbox.clone())
			.platform(Platform {
				issuer: app.origin.clone(),
				audience: production.id.to_string(),
				name: "LeptosKit Cloud".to_owned(),
			})
			.build()
			.unwrap();
		let router = leptoskit_axum::axum::Router::new()
			.merge(auth.router())
			.layer(auth.layer());
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let address = listener.local_addr().unwrap();
		tokio::spawn(async move {
			leptoskit_axum::axum::serve(listener, router).await.unwrap();
		});
		*tenant.at.lock().unwrap() = Some(format!("http://{address}"));

		auth.send_email_code("bo@notes.test", &RequestInfo::default())
			.await
			.unwrap();
		let mail = mailbox.latest_to("bo@notes.test").unwrap();
		let code = mail.subject.rsplit(' ').next().unwrap();
		let bo = auth
			.verify_email_code("bo@notes.test", code, &RequestInfo::default())
			.await
			.unwrap()
			.signed_in()
			.unwrap()
			.session
			.account_id;

		Self {
			app,
			tenant,
			ana,
			org,
			tenant_db,
			bo,
		}
	}

	/// `routes` under the production environment's operator routes.
	fn path(&self, routes: &str) -> String {
		format!(
			"{}/{routes}",
			operator_routes(&self.org, "notes", "production")
		)
	}

	async fn get(&self, routes: &str, caller: As<'_>) -> support::Answer {
		self.app.get(&self.path(routes), caller).await
	}

	async fn post(&self, routes: &str, body: serde_json::Value, caller: As<'_>) -> support::Answer {
		self.app.post_json(&self.path(routes), body, caller).await
	}

	/// The audit log's entries for `action`, as their targets.
	async fn audited(&self, action: &str) -> Vec<String> {
		AuditEvent::query()
			.filter(|event| event.action.eq(action))
			.all(&self.app.system())
			.await
			.unwrap()
			.into_iter()
			.filter_map(|event| event.target)
			.collect()
	}

	/// Makes every session of `email` signed in `minutes` ago.
	async fn signed_in_ago(&self, email: &str, minutes: i64) {
		let account = self.app.account_id(email).await;
		support::set_in_auth(
			&self.app.system(),
			"sessions",
			"authenticated_at",
			leptoskit_db::Value::Timestamp(
				leptoskit_db::now() - chrono::TimeDelta::minutes(minutes),
			),
			&[("account_id", leptoskit_db::Value::Uuid(account.uuid()))],
		)
		.await;
	}
}

async fn environment(db: &Db, name: &str) -> Environment {
	let project = Project::query()
		.filter(|project| project.slug.eq("notes"))
		.one(db)
		.await
		.unwrap();
	let project_id = project.id;
	Environment::query()
		.filter(|environment| environment.project_id.eq(project_id) & environment.name.eq(name))
		.one(db)
		.await
		.unwrap()
}

#[tokio::test]
async fn the_team_reaches_the_apps_users_through_its_own_auth() {
	let shop = Shop::open().await;
	let ana = As::Session(&shop.ana);
	let bo = shop.bo;

	// Reading: the app's own answers, as they are.
	let found = shop.get("accounts?q=bo", ana).await;
	found.expect(200);
	assert_eq!(found.json()[0]["id"], bo.to_string());
	let summary = shop.get("summary", ana).await;
	summary.expect(200);
	assert_eq!(summary.json()["accounts"], 1, "{}", summary.text);
	shop.get(&format!("accounts/{bo}"), ana).await.expect(200);
	// The query went on to the app; nothing else did.
	let calls = shop.tenant.calls.lock().unwrap().clone();

	assert_eq!(
		calls[0],
		(
			"GET".to_owned(),
			format!("https://{HOSTNAME}/auth/operator/accounts?q=bo")
		)
	);

	// A change, done by the app, which names Ana as the cloud does.
	shop.post(
		&format!("accounts/{bo}/disable"),
		json!({ "reason": "chargeback" }),
		ana,
	)
	.await
	.expect(204);
	let account = Account::find(&shop.tenant_db.system("test"), bo)
		.await
		.unwrap()
		.unwrap();
	assert!(account.disabled_at.is_some());
	let events = Event::query()
		.filter(|event| event.account_id.eq(Some(bo)))
		.all(&shop.tenant_db.system("test"))
		.await
		.unwrap();
	let disabled = events
		.iter()
		.find(|event| event.kind == EventKind::Disabled)
		.expect("a disabled event");
	assert_eq!(
		disabled.actor_name.as_deref(),
		Some("LeptosKit Cloud: ana@acme.test")
	);
	assert_eq!(
		shop.audited("user.disable").await,
		[format!("production: account {bo}")]
	);

	// Signing in as Bo in production needs a reason, which both keep.
	shop.post(&format!("accounts/{bo}/enable"), json!({}), ana)
		.await
		.expect(204);
	let refused = shop
		.post(&format!("accounts/{bo}/impersonate"), json!({}), ana)
		.await;
	refused.expect(400);
	assert_eq!(refused.json()["error"], "reason_required");
	assert!(shop.audited("user.impersonate").await.is_empty());
	let link = shop
		.post(
			&format!("accounts/{bo}/impersonate"),
			json!({ "reason": "ticket 42" }),
			ana,
		)
		.await;
	link.expect(200);
	let url = link.json()["url"].as_str().unwrap().to_owned();

	assert!(
		url.starts_with(&format!("https://{HOSTNAME}/auth/impersonate?token=")),
		"{url}"
	);
	assert_eq!(
		shop.audited("user.impersonate").await,
		[format!("production: account {bo}; reason: ticket 42")]
	);

	// Nothing of Bo's is kept in the cloud.
	assert!(
		shop.app
			.find_in_every_table("bo@notes.test")
			.await
			.is_empty()
	);
}

#[tokio::test]
async fn roles_decide_who_sees_and_who_changes() {
	let shop = Shop::open().await;
	let ana = As::Session(&shop.ana);
	let bo = shop.bo;
	let developer = shop
		.app
		.join(ana, &shop.org, "dev@acme.test", "developer")
		.await;
	let viewer = shop
		.app
		.join(ana, &shop.org, "viewer@acme.test", "viewer")
		.await;
	let stranger = shop.app.sign_in("eve@elsewhere.test").await;

	// A developer sees production's users, and changes them only outside
	// production.
	shop.get("accounts", As::Session(&developer))
		.await
		.expect(200);
	let refused = shop
		.post(
			&format!("accounts/{bo}/sign-out"),
			json!({}),
			As::Session(&developer),
		)
		.await;
	refused.expect(403);
	assert_eq!(refused.json()["error"], "insufficient_role");
	// Billing and viewers see nothing; nobody outside sees it's there.
	let refused = shop.get("accounts", As::Session(&viewer)).await;
	refused.expect(403);
	assert_eq!(refused.json()["error"], "insufficient_role");
	let hidden = shop.get("accounts", As::Session(&stranger)).await;

	hidden.expect(404);
	assert_eq!(hidden.json()["error"], "organization_not_found");
	shop.get("accounts", As::Nobody).await.expect(401);
	// An API token reads them only with the `users` scope, and changes
	// nothing.
	let (admin, _) = shop.app.token(ana, &shop.org, &["admin"], None).await;
	let refused = shop.get("accounts", As::Bearer(&admin)).await;
	refused.expect(403);
	assert_eq!(refused.json()["error"], "insufficient_scope");
	let (users, _) = shop.app.token(ana, &shop.org, &["users"], None).await;
	let refused = shop
		.post(
			&format!("accounts/{bo}/sign-out"),
			json!({}),
			As::Bearer(&users),
		)
		.await;
	refused.expect(403);
	assert_eq!(refused.json()["error"], "person_required");
	// The app was never asked.
	assert_eq!(shop.tenant.calls.lock().unwrap().len(), 1);

	// A route the app doesn't have isn't passed on.
	shop.post(&format!("accounts/{bo}/promote"), json!({}), ana)
		.await
		.expect(404);
	assert_eq!(shop.tenant.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_api_token_with_the_users_scope_reads_them() {
	let shop = Shop::open().await;
	let ana = As::Session(&shop.ana);
	let bo = shop.bo;
	let (token, _) = shop
		.app
		.token(ana, &shop.org, &["users"], Some("notes"))
		.await;
	let token = As::Bearer(&token);

	let found = shop.get("accounts?q=bo", token).await;
	found.expect(200);
	assert_eq!(found.json()[0]["id"], bo.to_string());
	shop.get("summary", token).await.expect(200);
	shop.get(&format!("accounts/{bo}"), token).await.expect(200);
	assert_eq!(shop.tenant.calls.lock().unwrap().len(), 3);

	// Every change is a person's, since it needs a recent sign-in.
	for action in ["disable", "unlock", "sign-out", "delete", "impersonate"] {
		let refused = shop
			.post(
				&format!("accounts/{bo}/{action}"),
				json!({ "reason": "a script" }),
				token,
			)
			.await;
		refused.expect(403);
		assert_eq!(refused.json()["error"], "person_required", "{action}");
	}

	assert_eq!(shop.tenant.calls.lock().unwrap().len(), 3);
	assert!(shop.audited("user.disable").await.is_empty());
}

#[tokio::test]
async fn a_change_needs_a_recent_sign_in() {
	let shop = Shop::open().await;
	let ana = As::Session(&shop.ana);
	let bo = shop.bo;
	shop.signed_in_ago("ana@acme.test", 10).await;

	// Reading still works.
	shop.get("accounts", ana).await.expect(200);
	let refused = shop
		.post(&format!("accounts/{bo}/unlock"), json!({}), ana)
		.await;
	refused.expect(403);
	assert_eq!(refused.json()["error"], "reauthenticate");
	assert!(shop.audited("user.unlock").await.is_empty());

	// Signed in again, she may.
	shop.signed_in_ago("ana@acme.test", 1).await;
	shop.post(&format!("accounts/{bo}/unlock"), json!({}), ana)
		.await
		.expect(204);
}

#[tokio::test]
async fn an_environment_without_a_release_that_takes_the_call_says_so() {
	let shop = Shop::open().await;
	let ana = As::Session(&shop.ana);

	// Never shipped.
	shop.app
		.call(
			"create_environment",
			json!({
				"organization": shop.org,
				"project": "notes",
				"name": "staging",
				"kind": "staging",
			}),
			ana,
		)
		.await
		.expect(200);
	let refused = shop
		.app
		.get(
			&format!(
				"{}/accounts",
				operator_routes(&shop.org, "notes", "staging")
			),
			ana,
		)
		.await;
	refused.expect(409);
	assert_eq!(refused.json()["error"], "not_shipped");

	// A release from before the platform: no session, so signed out.
	*shop.tenant.instead.lock().unwrap() = Some(AppAnswer {
		status: 401,
		body: br#"{"error":"signed_out","message":"sign in"}"#.to_vec(),
	});
	let refused = shop.get("accounts", ana).await;
	refused.expect(409);
	assert_eq!(refused.json()["error"], "platform_unavailable");

	// A release without the operator routes at all.
	*shop.tenant.instead.lock().unwrap() = Some(AppAnswer {
		status: 404,
		body: b"not found".to_vec(),
	});
	let refused = shop.get("accounts", ana).await;
	refused.expect(409);
	assert_eq!(refused.json()["error"], "platform_unavailable");

	// Genuine authorization failures stay visible, apart from the optional
	// setup: a refused platform token, another structured 401, a bare 401,
	// and a 403 from the app's own rules.
	for (answer, status, code, message) in [
		(
			AppAnswer {
				status: 401,
				body: br#"{"error":"platform_token","message":"the platform's token is for another operation"}"#.to_vec(),
			},
			409,
			"platform_token",
			"the platform's token is for another operation",
		),
		(
			AppAnswer {
				status: 401,
				body: br#"{"error":"token_expired","message":"sign in again"}"#.to_vec(),
			},
			409,
			"token_expired",
			"sign in again",
		),
		(
			AppAnswer {
				status: 401,
				body: b"unauthorized".to_vec(),
			},
			409,
			"unauthorized",
			"the app refused the cloud's call; try again",
		),
		(
			AppAnswer {
				status: 403,
				body: br#"{"error":"not_allowed","message":"you may not do that"}"#.to_vec(),
			},
			403,
			"not_allowed",
			"you may not do that",
		),
		(
			AppAnswer {
				status: 501,
				body: br#"{"error":"unsupported","message":"this app has no organizations"}"#.to_vec(),
			},
			501,
			"unsupported",
			"this app has no organizations",
		),
	] {
		*shop.tenant.instead.lock().unwrap() = Some(answer);
		let refused = shop.get("accounts", ana).await;
		refused.expect(status);
		let body = refused.json();
		assert_eq!(body["error"], code);
		assert_eq!(body["message"], message);
	}

	// An app that isn't up.
	*shop.tenant.instead.lock().unwrap() = Some(AppAnswer {
		status: 503,
		body: b"upstream connect error".to_vec(),
	});
	let refused = shop.get("accounts", ana).await;
	refused.expect(502);
	assert_eq!(refused.json()["error"], "app_unavailable");
}
