//! End-to-end and adversarial security tests for LeptosKit Cloud's
//! per-environment Test & Seeding MCP.
//!
//! Spins up a real `leptoskit_cloud` Control Plane connected via
//! `SharedAppRoutes` to real deployed tenant apps running `leptoskit_auth` +
//! `leptoskit_mcp::TestHarness` + RLS-enforced tables + `#[mcp::fixture]`, and
//! proves:
//! 1. Non-production (`staging`) full MCP `2026-07-28` lifecycle: initialize,
//!    tools/list, resources/read (`test://guide`, `test://policy`), synthetic
//!    user creation, historical backdated fixture seeding (`Id::at`), RLS
//!    `test_call_rpc`, one-time `test_sign_in_user` browser link + bearer,
//!    `test_inbox` email capture, `test_cleanup_run` + custom cleanup hook, and
//!    complete Cloud audit trail.
//! 2. Strict token least-privilege & environment isolation: anonymous 401,
//!    cross-origin 403, `test_data` token blocked from regular Cloud RPCs (403)
//!    and other environments' Test MCP (404), non-test tokens blocked from Test
//!    MCP, and complete real-user isolation (`test_list_users`,
//!    `test_sign_in_user`, `test_inbox`, `test_delete_user`, `test_call_rpc`
//!    all refuse real accounts).
//! 3. Production three-key security model: disabled by default, Developer
//!    refused, stale-MFA Owner refused, always-on `Enabled` refused, missing
//!    `reason` refused, `allow_rpc_bridge` refused in Canary Mode, app
//!    `allow_canary = false` hides mutation tools, app `allow_canary = true`
//!    exposes ONLY `canary = true` fixtures, disable `--cleanup` kill switch
//!    immediately disables & sweeps synthetic accounts, and expired break-glass
//!    windows auto-close (`403 test_mcp_window_expired`).

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use leptoskit_auth::Account;
use leptoskit_auth::Auth;
use leptoskit_auth::CreateTestAccountRequest;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::PLATFORM_HEADER;
use leptoskit_auth::Platform;
use leptoskit_auth::ProductionTestOptions;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::SignedIn;
use leptoskit_auth::TestAccountOptions;
use leptoskit_auth::TestEnvironmentKind;
use leptoskit_cloud::operator::ClusterFacts;
use leptoskit_cloud::server::AppAnswer;
use leptoskit_cloud::server::AppCall;
use leptoskit_cloud::server::AppFuture;
use leptoskit_cloud::server::AppRoutes;
use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::Environment;
use leptoskit_cloud::tables::EnvironmentTestPolicy;
use leptoskit_cloud::tables::NewCluster;
use leptoskit_cloud::tables::NewPlacement;
use leptoskit_cloud::tables::Project;
use leptoskit_db::Connection as _;
use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_db::Json;
use leptoskit_db::Timestamp;
use leptoskit_db::policy;
use leptoskit_db::table;
use leptoskit_mcp::FixtureCx;
use leptoskit_mcp::McpError;
use leptoskit_mcp::TestHarness;
use leptoskit_rpc::server::Server as RpcServer;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use support::App;
use support::As;

const STAGING_HOST: &str = "staging-notes-acme.apps.example.test";
const PROD_HOST: &str = "notes-acme.apps.example.test";

#[table(name = "uat_notes", index(owner_id))]
#[policy(select, |row, cx| row.owner_id.eq(cx.setting::<SignedIn>()))]
#[policy(insert, |row, cx| row.owner_id.eq(cx.setting::<SignedIn>()))]
pub struct UatNote {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub owner_id: Id<Account>,
	pub title: String,
	pub recorded_at: Timestamp,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NoteView {
	pub id: Id<UatNote>,
	pub title: String,
	pub recorded_at: Timestamp,
}

/// Lists the signed-in user's UAT notes newest first.
#[leptoskit_rpc::query]
pub async fn list_my_notes(cx: &leptoskit_rpc::QueryCx) -> leptoskit_rpc::Result<Vec<NoteView>> {
	let rows = UatNote::query()
		.order_by(|r| r.id.desc())
		.all(cx.db())
		.await?;
	Ok(rows
		.into_iter()
		.map(|r| NoteView {
			id: r.id,
			title: r.title,
			recorded_at: r.recorded_at,
		})
		.collect())
}

/// Creates a note for the signed-in user under RLS.
#[leptoskit_rpc::mutation]
pub async fn create_note(
	cx: &leptoskit_rpc::MutationCx,
	title: String,
) -> leptoskit_rpc::Result<Id<UatNote>> {
	let me = cx
		.context()
		.get::<SignedIn>()
		.ok_or_else(|| leptoskit_rpc::Error::unauthorized("sign in required"))?;
	let row = NewUatNote {
		owner_id: me.account,
		title,
		recorded_at: leptoskit_db::now(),
	}
	.insert(cx.tx())
	.await?;
	Ok(row.id)
}

#[derive(Debug, Serialize, Deserialize)]
struct SeedHistoryOut {
	account_id: Id<Account>,
	count: u32,
	oldest_id: Id<UatNote>,
	newest_id: Id<UatNote>,
}

/// Seeds `days` days of backdated notes for a synthetic user (non-production only).
#[leptoskit_mcp::fixture(title = "Seed historical notes")]
async fn seed_historical_notes(
	cx: &FixtureCx,
	account_id: Id<Account>,
	days: u32,
) -> leptoskit_mcp::Result<SeedHistoryOut> {
	if days == 0 || days > 30 {
		return Err(McpError::invalid_params("days must be 1..=30"));
	}
	let _ = cx.require_synthetic(account_id).await?;
	let mut rows = Vec::with_capacity(days as usize);
	for offset in (0..days).rev() {
		let ts = cx.backdate_days(i64::from(offset));
		rows.push(UatNote {
			id: Id::at(ts),
			owner_id: account_id,
			title: format!("day-minus-{offset}"),
			recorded_at: ts,
		});
	}
	let inserted = cx.insert_rows(rows).await?;
	Ok(SeedHistoryOut {
		account_id,
		count: days,
		oldest_id: inserted.first().expect("first").id,
		newest_id: inserted.last().expect("last").id,
	})
}

#[derive(Debug, Serialize, Deserialize)]
struct CanaryPingOut {
	account_id: Id<Account>,
	email: String,
	label: String,
}

/// Safe canary fixture allowed in production when opted in.
#[leptoskit_mcp::fixture(canary = true, title = "Canary ping")]
async fn canary_ping(cx: &FixtureCx, label: String) -> leptoskit_mcp::Result<CanaryPingOut> {
	let created = cx
		.create_user(CreateTestAccountRequest {
			tag: Some("canary".to_owned()),
			..CreateTestAccountRequest::default()
		})
		.await?;
	Ok(CanaryPingOut {
		account_id: created.account.account_id,
		email: created.account.email,
		label,
	})
}

#[derive(Clone, Debug, Default)]
struct MultiHostRouter {
	hosts: Arc<Mutex<HashMap<String, String>>>,
}

impl MultiHostRouter {
	fn bind(&self, hostname: &str, base_url: String) {
		self.hosts
			.lock()
			.unwrap()
			.insert(hostname.to_owned(), base_url);
	}
}

impl AppRoutes for MultiHostRouter {
	fn send(&self, call: AppCall) -> AppFuture<'_> {
		Box::pin(async move {
			let hosts = self.hosts.lock().unwrap().clone();
			let mut matched = None;
			for (host, base) in hosts {
				if let Some(path) = call.url.strip_prefix(&format!("https://{host}")) {
					matched = Some(format!("{base}{path}"));
					break;
				}
			}
			let target_url = matched.ok_or_else(|| format!("unknown host for {}", call.url))?;
			let mut req = reqwest::Client::new()
				.request(call.method, target_url)
				.header(PLATFORM_HEADER, call.token);
			if let Some(body) = call.body {
				req = req.header("content-type", "application/json").body(body);
			}
			let response = req.send().await.map_err(|e| e.to_string())?;
			Ok(AppAnswer {
				status: response.status().as_u16(),
				body: response.bytes().await.map_err(|e| e.to_string())?.to_vec(),
			})
		})
	}
}

struct DeployedTenant {
	base_url: String,
	auth: Auth,
	db: Db,
	external_mailbox: Mailbox,
	cleanup_calls: Arc<AtomicUsize>,
}

async fn spawn_tenant_app(
	cloud_origin: &str,
	env: &Environment,
	kind: TestEnvironmentKind,
	allow_canary: bool,
) -> DeployedTenant {
	let db = leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await;
	db.system("test: create uat_notes table")
		.execute(leptoskit_db::Statement::new(
			"CREATE TABLE \"uat_notes\" (\
				\"id\" TEXT PRIMARY KEY NOT NULL,\
				\"owner_id\" TEXT NOT NULL REFERENCES \"auth_accounts\"(\"id\") ON DELETE CASCADE,\
				\"title\" TEXT NOT NULL,\
				\"recorded_at\" TEXT NOT NULL\
			)",
			vec![],
		))
		.await
		.unwrap();

	let external_mailbox = Mailbox::new();
	let mut test_options = TestAccountOptions::default();
	if kind == TestEnvironmentKind::Production {
		test_options.allowed_domains = vec!["canary.invalid".to_owned()];
		test_options.production = ProductionTestOptions {
			allow_canary,
			..ProductionTestOptions::default()
		};
	}

	let auth = Auth::builder(&db, Keys::single("tenant-test", [9; 32]))
		.mailer(external_mailbox.clone())
		.environment_kind(kind)
		.environment_name(env.name.clone())
		.platform(Platform {
			issuer: cloud_origin.to_owned(),
			audience: env.id.to_string(),
			name: "LeptosKit Cloud".to_owned(),
		})
		.test_accounts(test_options)
		.build()
		.unwrap();

	let rpc = RpcServer::new(db.clone()).identify(auth.clone());
	let cleanup_calls = Arc::new(AtomicUsize::new(0));
	let counter = Arc::clone(&cleanup_calls);
	let harness = TestHarness::builder(auth.clone())
		.rpc(rpc.clone())
		.on_cleanup_run(move |_cx, _run_id| {
			let counter = Arc::clone(&counter);
			async move {
				counter.fetch_add(1, Ordering::SeqCst);
				Ok(())
			}
		})
		.build()
		.unwrap();

	let router = leptoskit_axum::axum::Router::new()
		.merge(rpc.router())
		.merge(auth.router())
		.merge(harness.router())
		.layer(auth.layer());

	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	tokio::spawn(async move {
		leptoskit_axum::axum::serve(listener, router).await.unwrap();
	});

	DeployedTenant {
		base_url: format!("http://{addr}"),
		auth,
		db,
		external_mailbox,
		cleanup_calls,
	}
}

struct CloudRig {
	app: App,
	router: MultiHostRouter,
	owner: String,
	developer: String,
	org: String,
	#[allow(dead_code)]
	staging_env: Environment,
	prod_env: Environment,
	staging: DeployedTenant,
	#[allow(dead_code)]
	prod: DeployedTenant,
}

impl CloudRig {
	async fn start(prod_allow_canary: bool) -> Self {
		let router = MultiHostRouter::default();
		let apps = Arc::new(router.clone());
		let app = support::app_with(
			leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await,
			move |config| config.apps = Some(apps),
		)
		.await;
		let owner = app.sign_in("owner@acme.test").await;
		let org = app.personal(As::Session(&owner)).await;
		let developer = app
			.join(As::Session(&owner), &org, "dev@acme.test", "developer")
			.await;
		app.project(As::Session(&owner), &org, "notes").await;
		app.call(
			"create_environment",
			json!({
				"organization": org,
				"project": "notes",
				"name": "staging",
				"kind": "staging",
			}),
			As::Session(&owner),
		)
		.await
		.expect(200);

		let system = app.system();
		let project = Project::query()
			.filter(|p| p.slug.eq("notes"))
			.one(&system)
			.await
			.unwrap();
		let project_id = project.id;
		let staging_env = Environment::query()
			.filter(|e| e.project_id.eq(project_id) & e.name.eq("staging"))
			.one(&system)
			.await
			.unwrap();
		let prod_env = Environment::query()
			.filter(|e| e.project_id.eq(project_id) & e.name.eq("production"))
			.one(&system)
			.await
			.unwrap();

		let cluster = NewCluster {
			name: "eu-one".to_owned(),
			region: "eu-central".to_owned(),
			facts: Json(ClusterFacts::default()),
			capacity_notes: String::new(),
		}
		.insert(&system)
		.await
		.unwrap();

		for (env, host) in [(&staging_env, STAGING_HOST), (&prod_env, PROD_HOST)] {
			NewPlacement {
				environment_id: env.id,
				cluster_id: cluster.id,
				hostname: host.to_owned(),
				removing: false,
				migrations: Json(Vec::new()),
				schema_uncertain: false,
				suspended_reason: None,
			}
			.insert(&system)
			.await
			.unwrap();
		}

		let staging = spawn_tenant_app(
			&app.origin,
			&staging_env,
			TestEnvironmentKind::Staging,
			false,
		)
		.await;
		let prod = spawn_tenant_app(
			&app.origin,
			&prod_env,
			TestEnvironmentKind::Production,
			prod_allow_canary,
		)
		.await;
		router.bind(STAGING_HOST, staging.base_url.clone());
		router.bind(PROD_HOST, prod.base_url.clone());

		Self {
			app,
			router,
			owner,
			developer,
			org,
			staging_env,
			prod_env,
			staging,
			prod,
		}
	}

	fn mcp_path(&self, env: &str) -> String {
		format!("/api/{}/notes/{env}/test-mcp", self.org)
	}

	async fn mcp_post(&self, env: &str, body: Value, caller: As<'_>) -> support::Answer {
		self.app.post_json(&self.mcp_path(env), body, caller).await
	}

	async fn mcp_tool(&self, env: &str, name: &str, arguments: Value, caller: As<'_>) -> Value {
		let ans = self
			.mcp_post(
				env,
				json!({
					"jsonrpc": "2.0",
					"id": 1,
					"method": "tools/call",
					"params": { "name": name, "arguments": arguments }
				}),
				caller,
			)
			.await;
		ans.expect(200);
		ans.json()["result"].clone()
	}

	async fn audited_actions(&self) -> Vec<String> {
		AuditEvent::query()
			.all(&self.app.system())
			.await
			.unwrap()
			.into_iter()
			.map(|e| e.action)
			.collect()
	}
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "end-to-end staging MCP lifecycle test covering auth, seeding, RLS RPC, sign-in, inbox, cleanup, and audit"
)]
async fn staging_full_lifecycle_and_historical_seeding_with_cleanup() {
	let rig = CloudRig::start(false).await;

	// 1. Anonymous caller gets 401 + WWW-Authenticate: Bearer.
	let anon = reqwest::Client::new()
		.post(format!("{}{}", rig.app.origin, rig.mcp_path("staging")))
		.json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}))
		.send()
		.await
		.unwrap();
	assert_eq!(anon.status(), 401);
	assert!(anon.headers().contains_key("www-authenticate"));

	// 2. Cross-origin browser request gets 403 invalid_origin.
	let cross_origin = reqwest::Client::new()
		.post(format!("{}{}", rig.app.origin, rig.mcp_path("staging")))
		.header("origin", "https://evil.example")
		.json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}))
		.send()
		.await
		.unwrap();
	assert_eq!(cross_origin.status(), 403);

	// 3. Disabled by default: developer session gets 403 test_mcp_disabled.
	let disabled = rig
		.mcp_post(
			"staging",
			json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}),
			As::Session(&rig.developer),
		)
		.await;
	assert_eq!(disabled.status, 403);
	assert_eq!(disabled.json()["error"], "test_mcp_disabled");

	// 4. Developer enables staging Test MCP and mints an environment-bound test_data token.
	let policy = rig
		.app
		.call(
			"configure_test_mcp",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "staging",
				"input": { "mode": "enabled" }
			}),
			As::Session(&rig.developer),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(policy["mode"], "enabled");
	assert_eq!(policy["active"], true);
	assert_eq!(policy["environment_kind"], "staging");

	let created_token = rig
		.app
		.call(
			"create_test_mcp_token",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "staging",
				"name": "staging-agent",
				"expires_in_hours": 12
			}),
			As::Session(&rig.developer),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(created_token["token"]["environment"], "staging");
	assert_eq!(created_token["token"]["scopes"], json!(["test_data"]));
	let staging_token = created_token["value"].as_str().unwrap().to_owned();

	// 5. Least privilege: test_data token CANNOT read Cloud projects/variables or hit production MCP.
	rig.app
		.call(
			"projects",
			json!({"organization": rig.org}),
			As::Bearer(&staging_token),
		)
		.await
		.refused(403, "insufficient_scope");
	rig.app
		.call(
			"variables",
			json!({"organization": rig.org, "project": "notes", "environment": "staging"}),
			As::Bearer(&staging_token),
		)
		.await
		.refused(403, "insufficient_scope");
	let pivot = rig
		.mcp_post(
			"production",
			json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}),
			As::Bearer(&staging_token),
		)
		.await;
	assert_eq!(pivot.status, 404);
	assert_eq!(pivot.json()["error"], "environment_not_found");

	// Ordinary admin API token CANNOT reach Test MCP either.
	let (admin_tok, _) = rig
		.app
		.token(As::Session(&rig.owner), &rig.org, &["admin"], Some("notes"))
		.await;
	let wrong_tok = rig
		.mcp_post(
			"staging",
			json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}),
			As::Bearer(&admin_tok),
		)
		.await;
	assert_eq!(wrong_tok.status, 404);

	// 6. MCP 2026-07-28 initialize + resources/read + tools/list.
	let init = rig
		.mcp_post(
			"staging",
			json!({
				"jsonrpc": "2.0",
				"id": 1,
				"method": "initialize",
				"params": {
					"protocolVersion": "2026-07-28",
					"capabilities": {},
					"clientInfo": { "name": "test-client", "version": "1.0" }
				}
			}),
			As::Bearer(&staging_token),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(init["result"]["protocolVersion"], "2026-07-28");
	assert!(
		init["result"]["instructions"]
			.as_str()
			.unwrap()
			.contains("test_cleanup_run")
	);

	let guide = rig
		.mcp_post(
			"staging",
			json!({
				"jsonrpc": "2.0",
				"id": 2,
				"method": "resources/read",
				"params": { "uri": "test://guide" }
			}),
			As::Bearer(&staging_token),
		)
		.await
		.expect(200)
		.json();
	assert!(
		guide["result"]["contents"][0]["text"]
			.as_str()
			.unwrap()
			.contains("fixture_seed_historical_notes")
	);

	let tools_res = rig
		.mcp_post(
			"staging",
			json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
			As::Bearer(&staging_token),
		)
		.await
		.expect(200)
		.json();
	let tool_names: Vec<&str> = tools_res["result"]["tools"]
		.as_array()
		.unwrap()
		.iter()
		.map(|t| t["name"].as_str().unwrap())
		.collect();
	for expected in [
		"test_policy",
		"test_create_user",
		"test_sign_in_user",
		"test_list_users",
		"test_inbox",
		"test_delete_user",
		"test_cleanup_run",
		"fixture_seed_historical_notes",
		"fixture_canary_ping",
		"test_call_rpc",
	] {
		assert!(
			tool_names.contains(&expected),
			"missing tool {expected}: {tool_names:?}"
		);
	}

	// 7. Create synthetic user with run_id = "uat-42".
	let created_user = rig
		.mcp_tool(
			"staging",
			"test_create_user",
			json!({
				"email": "alice@test.invalid",
				"name": "Alice UAT",
				"run_id": "uat-42"
			}),
			As::Bearer(&staging_token),
		)
		.await;
	assert_eq!(created_user["isError"], false, "{created_user}");
	let account_id = created_user["structuredContent"]["account"]["account_id"]
		.as_str()
		.unwrap()
		.to_owned();

	// 8. Seed 7 days of historical backdated notes via fixture_seed_historical_notes.
	let seeded = rig
		.mcp_tool(
			"staging",
			"fixture_seed_historical_notes",
			json!({
				"account_id": account_id,
				"days": 7,
				"run_id": "uat-42"
			}),
			As::Bearer(&staging_token),
		)
		.await;
	assert_eq!(seeded["isError"], false, "{seeded}");
	assert_eq!(seeded["structuredContent"]["output"]["count"], 7);

	// 9. Call app RPC `list_my_notes` under real RLS as the synthetic user.
	let rpc_notes = rig
		.mcp_tool(
			"staging",
			"test_call_rpc",
			json!({
				"account_id": account_id,
				"operation": "list_my_notes",
				"arguments": {}
			}),
			As::Bearer(&staging_token),
		)
		.await;
	assert_eq!(rpc_notes["isError"], false, "{rpc_notes}");
	let notes = rpc_notes["structuredContent"]["output"].as_array().unwrap();
	assert_eq!(notes.len(), 7);
	assert_eq!(notes[0]["title"], "day-minus-0");
	assert_eq!(notes[6]["title"], "day-minus-6");

	// 10. Mint browser sign-in link + bearer token and verify one-time redemption.
	let sign_in = rig
		.mcp_tool(
			"staging",
			"test_sign_in_user",
			json!({
				"account_id": account_id,
				"mode": "both",
				"return_to": "/dashboard"
			}),
			As::Bearer(&staging_token),
		)
		.await;
	assert_eq!(sign_in["isError"], false, "{sign_in}");
	let sign_in_url = sign_in["structuredContent"]["sign_in_url"]
		.as_str()
		.unwrap();
	assert!(sign_in_url.starts_with(&format!("https://{STAGING_HOST}/auth/test-sign-in?token=")));
	assert!(sign_in_url.contains("return_to=%2Fdashboard"));
	assert!(
		sign_in["structuredContent"]["bearer_token"]
			.as_str()
			.is_some_and(|t| !t.is_empty())
	);

	// Redeem the one-time browser link against the live tenant app (no redirects).
	let rel_path = sign_in_url
		.strip_prefix(&format!("https://{STAGING_HOST}"))
		.unwrap();
	let http_no_redir = reqwest::Client::builder()
		.redirect(reqwest::redirect::Policy::none())
		.build()
		.unwrap();
	let redeemed = http_no_redir
		.get(format!("{}{rel_path}", rig.staging.base_url))
		.send()
		.await
		.unwrap();
	assert_eq!(redeemed.status(), 303);
	assert_eq!(redeemed.headers().get("location").unwrap(), "/dashboard");
	assert!(redeemed.headers().contains_key("set-cookie"));

	// Replaying the same one-time link fails (token already consumed -> 400 InvalidToken)!
	let replay = http_no_redir
		.get(format!("{}{rel_path}", rig.staging.base_url))
		.send()
		.await
		.unwrap();
	assert_eq!(replay.status(), 400);

	// 11. Verification email sent to the synthetic user is intercepted & readable via test_inbox.
	rig.staging
		.auth
		.send_email_code("alice@test.invalid", &RequestInfo::default())
		.await
		.unwrap();
	assert!(
		rig.staging
			.external_mailbox
			.latest_to("alice@test.invalid")
			.is_none(),
		"synthetic email must NEVER leave to the external mailer"
	);
	let inbox = rig
		.mcp_tool(
			"staging",
			"test_inbox",
			json!({ "account_id": account_id }),
			As::Bearer(&staging_token),
		)
		.await;
	assert_eq!(inbox["isError"], false, "{inbox}");
	assert_eq!(inbox["structuredContent"].as_array().unwrap().len(), 1);

	// 12. Clean up the entire run and confirm zero synthetic accounts remain.
	let cleaned = rig
		.mcp_tool(
			"staging",
			"test_cleanup_run",
			json!({ "run_id": "uat-42" }),
			As::Bearer(&staging_token),
		)
		.await;
	assert_eq!(cleaned["isError"], false, "{cleaned}");
	assert_eq!(cleaned["structuredContent"]["custom_cleanup_ran"], true);
	assert_eq!(rig.staging.cleanup_calls.load(Ordering::SeqCst), 1);

	let remaining = rig
		.mcp_tool(
			"staging",
			"test_list_users",
			json!({}),
			As::Bearer(&staging_token),
		)
		.await;
	assert_eq!(remaining["structuredContent"].as_array().unwrap().len(), 0);

	// 13. Verify Cloud audit trail captured every control & write action.
	let actions = rig.audited_actions().await;
	for expected_action in [
		"test_mcp.configure",
		"test_mcp.token.create",
		"test_mcp.create_user",
		"test_mcp.run_fixture",
		"test_mcp.call_rpc",
		"test_mcp.sign_in_user",
		"test_mcp.cleanup_run",
	] {
		assert!(
			actions.iter().any(|a| a == expected_action),
			"missing audit action `{expected_action}` in {actions:?}"
		);
	}
}

#[tokio::test]
async fn real_user_isolation_and_adversarial_defenses() {
	let rig = CloudRig::start(false).await;

	// Create a real customer account + note in staging.
	rig.staging
		.auth
		.send_email_code("real@customer.example", &RequestInfo::default())
		.await
		.unwrap();
	let mail = rig
		.staging
		.external_mailbox
		.latest_to("real@customer.example")
		.unwrap();
	let code = mail.subject.rsplit(' ').next().unwrap();
	let real_id = rig
		.staging
		.auth
		.verify_email_code("real@customer.example", code, &RequestInfo::default())
		.await
		.unwrap()
		.signed_in()
		.unwrap()
		.session
		.account_id;

	NewUatNote {
		owner_id: real_id,
		title: "top-secret-customer-note".to_owned(),
		recorded_at: leptoskit_db::now(),
	}
	.insert(&rig.staging.db.system("seed real customer note"))
	.await
	.unwrap();

	// Enable staging and mint test_data token.
	rig.app
		.call(
			"configure_test_mcp",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "staging",
				"input": { "mode": "enabled" }
			}),
			As::Session(&rig.developer),
		)
		.await
		.expect(200);
	let tok = rig
		.app
		.call(
			"create_test_mcp_token",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "staging",
				"name": "adv-staging"
			}),
			As::Session(&rig.developer),
		)
		.await
		.expect(200)
		.json()["value"]
		.as_str()
		.unwrap()
		.to_owned();

	// Real user is NEVER returned by test_list_users.
	let listed = rig
		.mcp_tool("staging", "test_list_users", json!({}), As::Bearer(&tok))
		.await;
	assert_eq!(listed["structuredContent"].as_array().unwrap().len(), 0);

	// Signing in, reading inbox, calling RPC, seeding fixture, or deleting a REAL user MUST fail.
	for (tool, args) in [
		(
			"test_sign_in_user",
			json!({"account_id": real_id, "mode": "both"}),
		),
		("test_inbox", json!({"account_id": real_id})),
		("test_delete_user", json!({"account_id": real_id})),
		(
			"test_call_rpc",
			json!({"account_id": real_id, "operation": "list_my_notes", "arguments": {}}),
		),
		(
			"fixture_seed_historical_notes",
			json!({"account_id": real_id, "days": 3}),
		),
	] {
		let res = rig.mcp_tool("staging", tool, args, As::Bearer(&tok)).await;
		assert_eq!(
			res["isError"], true,
			"{tool} must refuse real customer account: {res}"
		);
	}

	// Spoofing a non-allowed domain or operator role MUST fail.
	let bad_domain = rig
		.mcp_tool(
			"staging",
			"test_create_user",
			json!({"email": "spoof@customer.example"}),
			As::Bearer(&tok),
		)
		.await;
	assert_eq!(bad_domain["isError"], true, "{bad_domain}");

	let bad_role = rig
		.mcp_tool(
			"staging",
			"test_create_user",
			json!({"email": "op@test.invalid", "roles": ["operator"]}),
			As::Bearer(&tok),
		)
		.await;
	assert_eq!(bad_role["isError"], true, "{bad_role}");

	// Confirm the real customer account and note are completely untouched.
	let real_still_exists = Account::query()
		.filter(|a| a.id.eq(real_id))
		.exists(&rig.staging.db.system("verify real account"))
		.await
		.unwrap();
	assert!(real_still_exists);
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "end-to-end production test covering three-key lock, fresh MFA, window expiry, canary mode, and kill switch"
)]
async fn production_three_key_lock_window_expiry_canary_and_kill_switch() {
	// Part A: Production app with default allow_canary = false.
	let rig = CloudRig::start(false).await;

	// Developer cannot configure or mint tokens on production.
	rig.app
		.call(
			"configure_test_mcp",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "production",
				"input": { "mode": "canary", "reason": "dev attempt" }
			}),
			As::Session(&rig.developer),
		)
		.await
		.refused(403, "insufficient_role");
	rig.app
		.call(
			"create_test_mcp_token",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "production",
				"name": "dev-prod-tok"
			}),
			As::Session(&rig.developer),
		)
		.await
		.refused(403, "insufficient_role");

	// Owner cannot set production to always-on `enabled` or omit `reason` or enable RPC bridge in canary.
	rig.app
		.call(
			"configure_test_mcp",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "production",
				"input": { "mode": "enabled" }
			}),
			As::Session(&rig.owner),
		)
		.await
		.refused(400, "production_requires_window_or_canary");

	rig.app
		.call(
			"configure_test_mcp",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "production",
				"input": { "mode": "canary" }
			}),
			As::Session(&rig.owner),
		)
		.await
		.refused(400, "reason_required");

	rig.app
		.call(
			"configure_test_mcp",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "production",
				"input": { "mode": "canary", "allow_rpc_bridge": true, "reason": "canary" }
			}),
			As::Session(&rig.owner),
		)
		.await
		.refused(400, "invalid_policy");

	// Stale owner session (>5m old) is refused on production configure & token creation.
	let owner_id = rig.app.account_id("owner@acme.test").await;
	support::set_in_auth(
		&rig.app.system(),
		"sessions",
		"authenticated_at",
		leptoskit_db::Value::Timestamp(leptoskit_db::now() - chrono::TimeDelta::minutes(10)),
		&[("account_id", leptoskit_db::Value::Uuid(owner_id.uuid()))],
	)
	.await;
	rig.app
		.call(
			"configure_test_mcp",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "production",
				"input": { "mode": "canary", "reason": "stale session" }
			}),
			As::Session(&rig.owner),
		)
		.await
		.refused(403, "reauthenticate");

	// Fresh owner sign-in succeeds for Canary Mode & test_canary token.
	let fresh_owner = rig.app.sign_in("owner@acme.test").await;
	rig.app
		.call(
			"configure_test_mcp",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "production",
				"input": { "mode": "canary", "reason": "synthetic health check" }
			}),
			As::Session(&fresh_owner),
		)
		.await
		.expect(200);
	let prod_token = rig
		.app
		.call(
			"create_test_mcp_token",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "production",
				"name": "prod-canary"
			}),
			As::Session(&fresh_owner),
		)
		.await
		.expect(200)
		.json()["value"]
		.as_str()
		.unwrap()
		.to_owned();

	// Because the deployed app has allow_canary = false, tools/list exposes ONLY test_policy!
	let locked_tools = rig
		.mcp_post(
			"production",
			json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
			As::Bearer(&prod_token),
		)
		.await
		.expect(200)
		.json();
	let names: Vec<&str> = locked_tools["result"]["tools"]
		.as_array()
		.unwrap()
		.iter()
		.map(|t| t["name"].as_str().unwrap())
		.collect();
	assert_eq!(names, vec!["test_policy"]);

	// Direct attempt to call test_create_user is refused by the app.
	let blocked = rig
		.mcp_tool(
			"production",
			"test_create_user",
			json!({"email": "c1@canary.invalid", "reason": "bypass attempt"}),
			As::Bearer(&prod_token),
		)
		.await;
	assert_eq!(blocked["isError"], true, "{blocked}");

	// Part B: Redeploy production app WITH allow_canary = true (Key 1 + Key 2 + Key 3).
	let opted_in_prod = spawn_tenant_app(
		&rig.app.origin,
		&rig.prod_env,
		TestEnvironmentKind::Production,
		true,
	)
	.await;
	rig.router.bind(PROD_HOST, opted_in_prod.base_url.clone());

	let canary_tools = rig
		.mcp_post(
			"production",
			json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
			As::Bearer(&prod_token),
		)
		.await
		.expect(200)
		.json();
	let names: Vec<&str> = canary_tools["result"]["tools"]
		.as_array()
		.unwrap()
		.iter()
		.map(|t| t["name"].as_str().unwrap())
		.collect();
	assert!(names.contains(&"fixture_canary_ping"), "{names:?}");
	assert!(
		!names.contains(&"fixture_seed_historical_notes"),
		"non-canary fixture must NOT be listed on production: {names:?}"
	);
	assert!(
		!names.contains(&"test_call_rpc"),
		"test_call_rpc must NOT be listed in production canary mode: {names:?}"
	);

	// Direct call to non-canary fixture or test_call_rpc on production MUST be refused.
	let non_canary = rig
		.mcp_tool(
			"production",
			"fixture_seed_historical_notes",
			json!({"account_id": uuid::Uuid::now_v7(), "days": 2}),
			As::Bearer(&prod_token),
		)
		.await;
	assert_eq!(non_canary["isError"], true, "{non_canary}");

	let rpc_blocked = rig
		.mcp_tool(
			"production",
			"test_call_rpc",
			json!({"account_id": uuid::Uuid::now_v7(), "operation": "list_my_notes", "arguments": {}}),
			As::Bearer(&prod_token),
		)
		.await;
	assert_eq!(rpc_blocked["isError"], true, "{rpc_blocked}");

	// Canary fixture succeeds and creates a synthetic canary user!
	let ping_res = rig
		.mcp_tool(
			"production",
			"fixture_canary_ping",
			json!({"label": "release-42", "run_id": "canary-42"}),
			As::Bearer(&prod_token),
		)
		.await;
	assert_eq!(ping_res["isError"], false, "{ping_res}");
	assert!(
		ping_res["structuredContent"]["output"]["email"]
			.as_str()
			.unwrap()
			.ends_with("@canary.invalid")
	);

	// Kill switch: disable with cleanup = true disables immediately AND sweeps the canary account!
	let disabled = rig
		.app
		.call(
			"configure_test_mcp",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "production",
				"input": { "mode": "disabled", "cleanup": true, "reason": "done verifying" }
			}),
			As::Session(&fresh_owner),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(disabled["active"], false);
	assert_eq!(disabled["swept_accounts"], 1);

	let after_kill = rig
		.mcp_post(
			"production",
			json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}),
			As::Bearer(&prod_token),
		)
		.await;
	assert_eq!(after_kill.status, 403);
	assert_eq!(after_kill.json()["error"], "test_mcp_disabled");

	// Part C: Break-glass window auto-closes when expired.
	rig.app
		.call(
			"configure_test_mcp",
			json!({
				"organization": rig.org,
				"project": "notes",
				"environment": "production",
				"input": { "mode": "window", "window_minutes": 30, "reason": "incident #99" }
			}),
			As::Session(&fresh_owner),
		)
		.await
		.expect(200);

	// Ping succeeds while window is active.
	rig.mcp_post(
		"production",
		json!({"jsonrpc": "2.0", "id": 4, "method": "ping"}),
		As::Bearer(&prod_token),
	)
	.await
	.expect(200);

	// Expire the window and verify immediate auto-close (`403 test_mcp_window_expired`).
	let prod_id = rig.prod_env.id;
	EnvironmentTestPolicy::update()
		.filter(|row| row.environment_id.eq(prod_id))
		.set(
			|row| row.window_expires_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::minutes(1)),
		)
		.run(&rig.app.system())
		.await
		.unwrap();

	let expired = rig
		.mcp_post(
			"production",
			json!({"jsonrpc": "2.0", "id": 5, "method": "ping"}),
			As::Bearer(&prod_token),
		)
		.await;
	assert_eq!(expired.status, 403);
	assert_eq!(expired.json()["error"], "test_mcp_window_expired");
}
