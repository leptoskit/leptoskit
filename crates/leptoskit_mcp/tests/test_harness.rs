//! End-to-end integration tests for `#[mcp::fixture]`, `FixtureCx`,
//! historical `Id::at` + `insert_row` seeding, RLS-enforced `test_call_rpc`,
//! environment/canary gating, and platform JWT authentication on
//! `/_leptoskit/test/*`.

#![cfg(feature = "sqlite")]

use std::sync::Arc;
use std::sync::Mutex;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http_body_util::BodyExt;
use leptoskit_auth::Account;
use leptoskit_auth::Auth;
use leptoskit_auth::CreateTestAccountRequest;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::PLATFORM_HEADER;
use leptoskit_auth::Platform;
use leptoskit_auth::ProductionTestOptions;
use leptoskit_auth::ProviderFuture;
use leptoskit_auth::ProviderHttp;
use leptoskit_auth::ProviderRequest;
use leptoskit_auth::ProviderResponse;
use leptoskit_auth::SignedIn;
use leptoskit_auth::TestAccountOptions;
use leptoskit_auth::TestEnvironmentKind;
use leptoskit_auth::TestSignInMode;
use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_db::Timestamp;
use leptoskit_db::policy;
use leptoskit_db::table;
use leptoskit_mcp::CallTestRpcResponse;
use leptoskit_mcp::FixtureCx;
use leptoskit_mcp::McpError;
use leptoskit_mcp::RunFixtureResponse;
use leptoskit_mcp::TestCleanupResponse;
use leptoskit_mcp::TestHarness;
use leptoskit_mcp::TestHarnessManifest;
use leptoskit_rpc::server::Server as RpcServer;
use ring::rand::SystemRandom;
use ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING;
use ring::signature::EcdsaKeyPair;
use ring::signature::KeyPair;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value as Json;
use serde_json::json;
use tower::ServiceExt;

const ISSUER: &str = "https://cloud.example";
const AUDIENCE: &str = "env_harness_test";

#[table(name = "harness_entries", index(owner_id))]
#[policy(select, |row, cx| row.owner_id.eq(cx.setting::<SignedIn>()))]
#[policy(insert, |row, cx| row.owner_id.eq(cx.setting::<SignedIn>()))]
pub struct HarnessEntry {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub owner_id: Id<Account>,
	pub label: String,
	pub amount_cents: i64,
	pub recorded_at: Timestamp,
}

leptoskit_db::packs!(leptoskit_auth);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntrySummary {
	pub id: Id<HarnessEntry>,
	pub label: String,
	pub amount_cents: i64,
	pub recorded_at: Timestamp,
}

/// Lists the signed-in user's entries newest first.
#[leptoskit_rpc::query]
pub async fn list_harness_entries(
	cx: &leptoskit_rpc::QueryCx,
) -> leptoskit_rpc::Result<Vec<EntrySummary>> {
	let rows = HarnessEntry::query()
		.order_by(|r| r.id.desc())
		.all(cx.db())
		.await?;
	Ok(rows
		.into_iter()
		.map(|r| EntrySummary {
			id: r.id,
			label: r.label,
			amount_cents: r.amount_cents,
			recorded_at: r.recorded_at,
		})
		.collect())
}

/// Inserts a new entry for the signed-in user under RLS.
#[leptoskit_rpc::mutation]
pub async fn create_harness_entry(
	cx: &leptoskit_rpc::MutationCx,
	label: String,
	amount_cents: i64,
) -> leptoskit_rpc::Result<Id<HarnessEntry>> {
	let me = cx
		.context()
		.get::<SignedIn>()
		.ok_or_else(|| leptoskit_rpc::Error::unauthorized("sign in required"))?;
	let row = NewHarnessEntry {
		owner_id: me.account,
		label,
		amount_cents,
		recorded_at: leptoskit_db::now(),
	}
	.insert(cx.tx())
	.await?;
	Ok(row.id)
}

#[derive(Debug, Serialize, Deserialize)]
struct SeedHistoryResult {
	account_id: Id<Account>,
	email: String,
	count: u32,
	oldest_id: Id<HarnessEntry>,
	newest_id: Id<HarnessEntry>,
}

/// Seeds a synthetic user with `days` days of backdated historical entries.
///
/// # Arguments
///
/// * `days` - Number of past days to backfill (1..=30).
/// * `account_id` - Optional existing synthetic account ID to seed into.
#[leptoskit_mcp::fixture(
	title = "Seed historical entries",
	environments = ["staging", "preview", "uat"]
)]
async fn seed_historical_entries(
	cx: &FixtureCx,
	days: u32,
	account_id: Option<Id<Account>>,
) -> leptoskit_mcp::Result<SeedHistoryResult> {
	if days == 0 || days > 30 {
		return Err(McpError::invalid_params("days must be between 1 and 30"));
	}
	let (account_id, email) = if let Some(id) = account_id {
		let _ = cx.require_synthetic(id).await?;
		(id, "existing@test.invalid".to_owned())
	} else {
		let created = cx
			.create_user(CreateTestAccountRequest {
				tag: Some("history".into()),
				sign_in: TestSignInMode::None,
				..CreateTestAccountRequest::default()
			})
			.await?;
		(created.account.account_id, created.account.email)
	};

	let mut ids = Vec::new();
	for offset in (0..i64::from(days)).rev() {
		let ts = cx.backdate_days(offset);
		let id = cx.id_at::<HarnessEntry>(ts);
		let row = HarnessEntry {
			id,
			owner_id: account_id,
			label: format!("day-{offset}"),
			amount_cents: (offset + 1) * 100,
			recorded_at: ts,
		};
		cx.insert_row(row).await?;
		ids.push(id);
	}

	Ok(SeedHistoryResult {
		account_id,
		email,
		count: days,
		oldest_id: *ids.first().unwrap(),
		newest_id: *ids.last().unwrap(),
	})
}

/// Bounded canary smoke fixture allowed in production when opted in.
#[leptoskit_mcp::fixture(canary = true)]
async fn canary_smoke_entry(cx: &FixtureCx) -> leptoskit_mcp::Result<Json> {
	let created = cx
		.create_user(CreateTestAccountRequest {
			email: Some(format!("smoke-{}@canary.invalid", cx.run_id())),
			tag: Some("canary".into()),
			sign_in: TestSignInMode::None,
			..CreateTestAccountRequest::default()
		})
		.await?;
	let db = cx.db_as(created.account.account_id).await?;
	let row = NewHarnessEntry {
		owner_id: created.account.account_id,
		label: "canary-ok".into(),
		amount_cents: 42,
		recorded_at: leptoskit_db::now(),
	}
	.insert(&db)
	.await?;
	Ok(json!({
		"account_id": created.account.account_id,
		"entry_id": row.id,
	}))
}

/// Preview-only fixture used to test environment allowlist filtering.
#[leptoskit_mcp::fixture(environments = ["preview"])]
async fn preview_only_fixture(_cx: &FixtureCx) -> leptoskit_mcp::Result<Json> {
	Ok(json!({ "ok": true }))
}

#[derive(Clone)]
struct FakeCloud {
	key: Arc<EcdsaKeyPair>,
}

impl FakeCloud {
	fn new() -> Self {
		let rng = SystemRandom::new();
		let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
		let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng)
			.unwrap();
		Self { key: Arc::new(key) }
	}

	fn token(&self, operation: &str, change: impl FnOnce(&mut Json)) -> String {
		let now = leptoskit_db::now().timestamp();
		let mut claims = json!({
			"iss": ISSUER,
			"aud": AUDIENCE,
			"sub": "member_9",
			"name": "UAT Agent",
			"iat": now,
			"exp": now + 120,
			"auth_time": now - 10,
			"jti": Id::<Account>::new().to_string(),
			"operation": operation,
		});
		change(&mut claims);
		let header = json!({ "alg": "ES256", "typ": "lk-platform+jwt", "kid": "cloud-1" });
		let input = format!(
			"{}.{}",
			URL_SAFE_NO_PAD.encode(header.to_string()),
			URL_SAFE_NO_PAD.encode(claims.to_string())
		);
		let sig = self
			.key
			.sign(&SystemRandom::new(), input.as_bytes())
			.unwrap();
		format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig.as_ref()))
	}

	fn jwks(&self) -> Json {
		let point = self.key.public_key().as_ref();
		json!({
			"keys": [{
				"kty": "EC",
				"crv": "P-256",
				"kid": "cloud-1",
				"use": "sig",
				"alg": "ES256",
				"x": URL_SAFE_NO_PAD.encode(&point[1..33]),
				"y": URL_SAFE_NO_PAD.encode(&point[33..]),
			}]
		})
	}
}

impl ProviderHttp for FakeCloud {
	fn send(&self, request: ProviderRequest) -> ProviderFuture<'_> {
		let answer = match request.url.as_str() {
			"https://cloud.example/.well-known/openid-configuration" => Some(json!({
				"issuer": ISSUER,
				"authorization_endpoint": "https://cloud.example/authorize",
				"token_endpoint": "https://cloud.example/token",
				"jwks_uri": "https://cloud.example/jwks",
			})),
			"https://cloud.example/jwks" => Some(self.jwks()),
			_ => None,
		};
		Box::pin(async move {
			Ok(match answer {
				Some(body) => ProviderResponse {
					status: 200,
					body: body.to_string().into_bytes(),
				},
				None => ProviderResponse {
					status: 404,
					body: Vec::new(),
				},
			})
		})
	}
}

async fn setup_app(
	kind: TestEnvironmentKind,
	env_name: &str,
	test_options: TestAccountOptions,
) -> (Db, Auth, Router, FakeCloud, Arc<Mutex<Vec<String>>>) {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let cloud = FakeCloud::new();
	let mailbox = Mailbox::new();
	let auth = Auth::builder(&db, Keys::single("k1", [11; 32]))
		.app_name("Harness Demo")
		.mailer(mailbox)
		.platform(Platform {
			issuer: ISSUER.into(),
			audience: AUDIENCE.into(),
			name: "LeptosKit Cloud".into(),
		})
		.provider_http(cloud.clone())
		.environment_kind(kind)
		.environment_name(env_name)
		.test_accounts(test_options)
		.build()
		.unwrap();

	let rpc = RpcServer::new(db.clone()).identify(auth.clone());
	let cleaned_runs = Arc::new(Mutex::new(Vec::new()));
	let cleaned_runs_hook = cleaned_runs.clone();
	let harness = TestHarness::builder(auth.clone())
		.rpc(rpc)
		.on_cleanup_run(move |_cx, run_id| {
			let log = cleaned_runs_hook.clone();
			async move {
				log.lock().unwrap().push(run_id);
				Ok(())
			}
		})
		.build()
		.unwrap();

	let router = Router::new()
		.merge(auth.router())
		.merge(harness.router())
		.layer(auth.layer());
	(db, auth, router, cloud, cleaned_runs)
}

async fn send(router: &Router, req: Request<Body>) -> (StatusCode, Json) {
	let response = router.clone().oneshot(req).await.unwrap();
	let status = response.status();
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	let json = if bytes.is_empty() {
		Json::Null
	} else {
		serde_json::from_slice(&bytes)
			.unwrap_or_else(|_| Json::String(String::from_utf8_lossy(&bytes).into_owned()))
	};
	(status, json)
}

fn p_get(path: &str, token: &str) -> Request<Body> {
	Request::builder()
		.method("GET")
		.uri(path)
		.header(PLATFORM_HEADER, token)
		.body(Body::empty())
		.unwrap()
}

#[expect(
	clippy::needless_pass_by_value,
	reason = "ergonomic test helper accepting json!(...) literals directly"
)]
fn p_post(path: &str, token: &str, body: Json) -> Request<Body> {
	Request::builder()
		.method("POST")
		.uri(path)
		.header(PLATFORM_HEADER, token)
		.header(header::CONTENT_TYPE, "application/json")
		.body(Body::from(body.to_string()))
		.unwrap()
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "end-to-end harness test covering manifest discovery, historical seeding, RLS RPC bridge, and cleanup"
)]
async fn staging_manifest_historical_seeding_rls_rpc_and_cleanup() {
	let (db, auth, router, cloud, cleaned_runs) = setup_app(
		TestEnvironmentKind::Staging,
		"staging",
		TestAccountOptions::default(),
	)
	.await;

	// Outsider with no platform header is rejected with 401.
	let (status, _) = send(
		&router,
		Request::builder()
			.method("GET")
			.uri("/_leptoskit/test/manifest")
			.body(Body::empty())
			.unwrap(),
	)
	.await;
	assert_eq!(status, StatusCode::UNAUTHORIZED);

	// 1. Manifest lists staging-allowed fixtures (NOT preview_only_fixture) + RPCs.
	let (status, body) = send(
		&router,
		p_get(
			"/_leptoskit/test/manifest",
			&cloud.token("test_read", |c| {
				c["env_kind"] = json!("staging");
			}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let manifest: TestHarnessManifest = serde_json::from_value(body).unwrap();
	assert!(manifest.has_custom_cleanup);
	let fixture_names: Vec<&str> = manifest.fixtures.iter().map(|f| f.name.as_str()).collect();
	assert!(fixture_names.contains(&"seed_historical_entries"));
	assert!(fixture_names.contains(&"canary_smoke_entry"));
	assert!(
		!fixture_names.contains(&"preview_only_fixture"),
		"preview-only fixture must not appear on staging"
	);
	let rpc_names: Vec<&str> = manifest
		.rpc_operations
		.iter()
		.map(|r| r.name.as_str())
		.collect();
	assert!(rpc_names.contains(&"list_harness_entries"));
	assert!(rpc_names.contains(&"create_harness_entry"));

	// Direct invocation of preview_only_fixture on staging is refused.
	let (status, _) = send(
		&router,
		p_post(
			"/_leptoskit/test/fixtures/preview_only_fixture",
			&cloud.token("test_run_fixture", |_| {}),
			json!({}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN);

	// 2. Run seed_historical_entries for 14 days!
	let (status, body) = send(
		&router,
		p_post(
			"/_leptoskit/test/fixtures/seed_historical_entries",
			&cloud.token("test_run_fixture", |c| {
				c["env_kind"] = json!("staging");
			}),
			json!({
				"run_id": "run-hist-1",
				"arguments": { "days": 14 }
			}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let fixture_resp: RunFixtureResponse = serde_json::from_value(body).unwrap();
	assert_eq!(fixture_resp.run_id, "run-hist-1");
	let seeded: SeedHistoryResult = serde_json::from_value(fixture_resp.output).unwrap();
	assert_eq!(seeded.count, 14);
	assert!(
		seeded.oldest_id < seeded.newest_id,
		"historical UUIDv7 IDs must order chronologically"
	);

	// 3. Call list_harness_entries RPC as the synthetic user -> returns all 14 rows under RLS!
	let (status, body) = send(
		&router,
		p_post(
			"/_leptoskit/test/rpc/list_harness_entries",
			&cloud.token("test_call_rpc", |_| {}),
			json!({
				"account_id": seeded.account_id,
				"arguments": {}
			}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let rpc_resp: CallTestRpcResponse = serde_json::from_value(body).unwrap();
	let entries: Vec<EntrySummary> = serde_json::from_value(rpc_resp.output).unwrap();
	assert_eq!(entries.len(), 14);
	assert_eq!(entries[0].id, seeded.newest_id);
	assert_eq!(entries[13].id, seeded.oldest_id);

	// 4. Call create_harness_entry mutation RPC as synthetic user -> RLS insert succeeds!
	let (status, body) = send(
		&router,
		p_post(
			"/_leptoskit/test/rpc/create_harness_entry",
			&cloud.token("test_call_rpc", |_| {}),
			json!({
				"account_id": seeded.account_id,
				"arguments": { "label": "added-via-rpc", "amount_cents": 999 }
			}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");

	// 5. Create a REAL account and verify test_call_rpc & fixture.require_synthetic REFUSE it!
	let real_account = leptoskit_auth::ensure_verified_email_account(
		&db.system("test"),
		&leptoskit_db::Email::parse("real@customer.example").unwrap(),
	)
	.await
	.unwrap();
	let (status, body) = send(
		&router,
		p_post(
			"/_leptoskit/test/rpc/list_harness_entries",
			&cloud.token("test_call_rpc", |_| {}),
			json!({
				"account_id": real_account,
				"arguments": {}
			}),
		),
	)
	.await;
	assert_eq!(
		status,
		StatusCode::FORBIDDEN,
		"test_call_rpc must refuse real users: {body}"
	);

	let (status, body) = send(
		&router,
		p_post(
			"/_leptoskit/test/fixtures/seed_historical_entries",
			&cloud.token("test_run_fixture", |_| {}),
			json!({
				"arguments": { "days": 3, "account_id": real_account }
			}),
		),
	)
	.await;
	assert_eq!(
		status,
		StatusCode::FORBIDDEN,
		"require_synthetic must refuse real users: {body}"
	);

	// 6. Cleanup run invokes custom hook + cascades all 15 entries!
	let (status, body) = send(
		&router,
		p_post(
			"/_leptoskit/test/cleanup/run-hist-1",
			&cloud.token("test_cleanup_run", |_| {}),
			json!({}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let cleaned: TestCleanupResponse = serde_json::from_value(body).unwrap();
	assert!(cleaned.custom_cleanup_ran);
	assert_eq!(cleaned.auth.deleted_accounts, vec![seeded.account_id]);
	assert_eq!(*cleaned_runs.lock().unwrap(), vec!["run-hist-1".to_owned()]);
	assert_eq!(
		HarnessEntry::query()
			.count(&db.system("test"))
			.await
			.unwrap(),
		0,
		"cascading delete must remove all synthetic user entries"
	);
	assert!(
		auth.active_test_account(seeded.account_id)
			.await
			.unwrap()
			.is_none()
	);
}

#[tokio::test]
async fn production_filters_non_canary_fixtures_and_enforces_opt_in() {
	// A. Production WITHOUT allow_canary = true exposes zero fixtures.
	let (_, _, router_off, cloud_off, _) = setup_app(
		TestEnvironmentKind::Production,
		"live",
		TestAccountOptions::default(),
	)
	.await;
	let (status, body) = send(
		&router_off,
		p_get(
			"/_leptoskit/test/manifest",
			&cloud_off.token("test_read", |c| {
				c["env_kind"] = json!("production");
			}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let manifest: TestHarnessManifest = serde_json::from_value(body).unwrap();
	assert!(!manifest.auth.production_canary_allowed);
	assert!(manifest.fixtures.is_empty());

	// B. Production WITH allow_canary = true exposes ONLY canary = true fixtures!
	let (_, _, router_on, cloud_on, _) = setup_app(
		TestEnvironmentKind::Production,
		"live",
		TestAccountOptions {
			production: ProductionTestOptions {
				allow_canary: true,
				..ProductionTestOptions::default()
			},
			..TestAccountOptions::default()
		},
	)
	.await;
	let (status, body) = send(
		&router_on,
		p_get(
			"/_leptoskit/test/manifest",
			&cloud_on.token("test_read", |c| {
				c["env_kind"] = json!("production");
			}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let manifest: TestHarnessManifest = serde_json::from_value(body).unwrap();
	let names: Vec<&str> = manifest.fixtures.iter().map(|f| f.name.as_str()).collect();
	assert_eq!(names, vec!["canary_smoke_entry"]);

	// Direct call to non-canary fixture is REFUSED on production.
	let (status, _) = send(
		&router_on,
		p_post(
			"/_leptoskit/test/fixtures/seed_historical_entries",
			&cloud_on.token("test_run_fixture", |c| {
				c["env_kind"] = json!("production");
				c["reason"] = json!("should still fail");
			}),
			json!({ "arguments": { "days": 5 } }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN);

	// Canary fixture without reason fails; WITH reason succeeds!
	let (status, _) = send(
		&router_on,
		p_post(
			"/_leptoskit/test/fixtures/canary_smoke_entry",
			&cloud_on.token("test_run_fixture", |c| {
				c["env_kind"] = json!("production");
			}),
			json!({}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN);

	let (status, body) = send(
		&router_on,
		p_post(
			"/_leptoskit/test/fixtures/canary_smoke_entry",
			&cloud_on.token("test_run_fixture", |c| {
				c["env_kind"] = json!("production");
				c["reason"] = json!("post-deploy smoke #412");
			}),
			json!({ "run_id": "prod-smoke-1" }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let resp: RunFixtureResponse = serde_json::from_value(body).unwrap();
	assert_eq!(resp.fixture, "canary_smoke_entry");
	assert!(resp.output["entry_id"].is_string());
}
