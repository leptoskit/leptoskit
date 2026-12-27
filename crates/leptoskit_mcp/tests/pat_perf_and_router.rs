//! Integration tests for PAT `last_used_at` debouncing, configurable PAT token
//! prefixes (`PatService::with_prefix`, `ServerBuilder::pat_prefix`, `McpLayer`,
//! and direct `resolve_caller`), and stateful router composition via
//! `Server::router_for::<S>()`.

#![cfg(feature = "sqlite")]

use std::time::Duration as StdDuration;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use axum::routing::get;
use chrono::Duration;
use http_body_util::BodyExt;
use leptoskit_auth::Account;
use leptoskit_auth::ensure_verified_email_account;
use leptoskit_config::McpAuthMode;
use leptoskit_db::Connection;
use leptoskit_db::Db;
use leptoskit_db::Email;
use leptoskit_db::Id;
use leptoskit_db::Statement;
use leptoskit_db::Table;
use leptoskit_db::Value as DbValue;
use leptoskit_mcp::CallToolResult;
use leptoskit_mcp::CreatePersonalAccessTokenRequest;
use leptoskit_mcp::DynamicTool;
use leptoskit_mcp::LAST_USED_PRECISION;
use leptoskit_mcp::PAT_PREFIX;
use leptoskit_mcp::PatService;
use leptoskit_mcp::PersonalAccessToken;
use leptoskit_mcp::Server;
use serde_json::Value;
use serde_json::json;
use tower::ServiceExt;

leptoskit_db::packs!(leptoskit_auth, leptoskit_mcp);

async fn setup_db_and_account() -> (Db, Id<Account>) {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let system = db.system("seed test account");
	let email = Email::parse("pat-test@example.com").unwrap();
	let account_id = ensure_verified_email_account(&system, &email)
		.await
		.unwrap();
	(db, account_id)
}

fn ping_tool() -> DynamicTool {
	DynamicTool::new(
		"ping",
		"Returns pong along with the caller identity.",
		json!({ "type": "object", "properties": {} }),
		|cx, _args| async move {
			Ok(CallToolResult::text(format!(
				"pong:{}",
				cx.caller().identity_key
			)))
		},
	)
	.scope("demo:read")
	.read_only()
}

fn call_ping(token: Option<&str>) -> Request<Body> {
	let mut req = Request::post("/mcp").header(header::CONTENT_TYPE, "application/json");

	if let Some(token) = token {
		req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
	}

	req.body(Body::from(
		json!({
			"jsonrpc": "2.0",
			"id": 1,
			"method": "tools/call",
			"params": { "name": "ping", "arguments": {} }
		})
		.to_string(),
	))
	.unwrap()
}

async fn json_body(response: axum::response::Response) -> Value {
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn pat_verify_debounces_last_used_at_within_precision_and_refreshes_when_stale() {
	let (db, account_id) = setup_db_and_account().await;
	let system = db.system("inspect pat");
	let pat = PatService::new(&db, None);

	let created = pat
		.create(
			account_id,
			CreatePersonalAccessTokenRequest {
				name: "Debounce Test".into(),
				scopes: vec!["demo:read".into()],
				expires_in_days: None,
			},
		)
		.await
		.unwrap();

	let initial = PersonalAccessToken::get(&system, created.summary.id)
		.await
		.unwrap();
	assert_eq!(initial.last_used_at, None);

	// First verification: last_used_at is None -> must stamp it.
	assert!(pat.verify(&created.token).await.unwrap().is_some());
	let first_seen = PersonalAccessToken::get(&system, created.summary.id)
		.await
		.unwrap()
		.last_used_at
		.expect("first verify stamps last_used_at");

	// Second verification shortly afterward (well within LAST_USED_PRECISION):
	// must NOT write an updated timestamp.
	tokio::time::sleep(StdDuration::from_millis(15)).await;
	assert!(pat.verify(&created.token).await.unwrap().is_some());
	let second_seen = PersonalAccessToken::get(&system, created.summary.id)
		.await
		.unwrap()
		.last_used_at
		.expect("last_used_at remains set");
	assert_eq!(
		second_seen, first_seen,
		"verify within LAST_USED_PRECISION must debounce DB write"
	);

	// Backdate last_used_at to 30 seconds ago (still within 60s): still debounced.
	let recent = leptoskit_db::now() - Duration::seconds(30);
	system
		.execute(Statement {
			sql: format!(
				"UPDATE \"{}\" SET last_used_at = ?1 WHERE id = ?2",
				PersonalAccessToken::flat_name()
			),
			args: vec![
				DbValue::Timestamp(recent),
				DbValue::Uuid(created.summary.id.uuid()),
			],
		})
		.await
		.unwrap();
	let stored_recent = PersonalAccessToken::get(&system, created.summary.id)
		.await
		.unwrap()
		.last_used_at
		.unwrap();

	assert!(pat.verify(&created.token).await.unwrap().is_some());
	let after_recent = PersonalAccessToken::get(&system, created.summary.id)
		.await
		.unwrap()
		.last_used_at
		.unwrap();
	assert_eq!(
		after_recent, stored_recent,
		"verify at 30s age must remain debounced"
	);

	// Backdate last_used_at past LAST_USED_PRECISION (stale): must refresh.
	let stale = leptoskit_db::now() - LAST_USED_PRECISION - Duration::seconds(5);
	system
		.execute(Statement {
			sql: format!(
				"UPDATE \"{}\" SET last_used_at = ?1 WHERE id = ?2",
				PersonalAccessToken::flat_name()
			),
			args: vec![
				DbValue::Timestamp(stale),
				DbValue::Uuid(created.summary.id.uuid()),
			],
		})
		.await
		.unwrap();

	assert!(pat.verify(&created.token).await.unwrap().is_some());
	let refreshed = PersonalAccessToken::get(&system, created.summary.id)
		.await
		.unwrap()
		.last_used_at
		.unwrap();
	assert!(
		refreshed > stale + LAST_USED_PRECISION,
		"stale last_used_at ({stale}) should refresh on verify, got {refreshed}"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn custom_pat_prefix_works_end_to_end_with_service_builder_and_layer() {
	let (db, account_id) = setup_db_and_account().await;

	// Default prefix and empty-prefix safeguard.
	let default_pat = PatService::new(&db, None);
	assert_eq!(default_pat.prefix(), PAT_PREFIX);
	assert_eq!(
		PatService::new(&db, None).with_prefix("").prefix(),
		PAT_PREFIX
	);

	let server = Server::builder()
		.name("custom-prefix-mcp")
		.site_url("https://budget.example")
		.db(db.clone())
		.auth(McpAuthMode::Pat)
		.pat_prefix("obk_")
		.collect_inventory(false)
		.tool(ping_tool())
		.build()
		.unwrap();

	let pat = server.pat_service().expect("PAT service configured");
	assert_eq!(pat.prefix(), "obk_");

	let created = pat
		.create(
			account_id,
			CreatePersonalAccessTokenRequest {
				name: "OpenBudget CLI".into(),
				scopes: vec!["demo:read".into()],
				expires_in_days: None,
			},
		)
		.await
		.unwrap();
	assert!(
		created.token.starts_with("obk_"),
		"token should use custom prefix, got {}",
		created.token
	);
	assert!(created.summary.token_prefix.starts_with("obk_"));
	assert_eq!(created.summary.token_prefix.len(), "obk_".len() + 8);

	// Custom service accepts `obk_...`; default service rejects it.
	assert!(pat.verify(&created.token).await.unwrap().is_some());
	assert!(default_pat.verify(&created.token).await.unwrap().is_none());

	// Default-prefixed token is rejected by the `obk_` server.
	let legacy_token = default_pat
		.create(
			account_id,
			CreatePersonalAccessTokenRequest {
				name: "Default Prefix Token".into(),
				scopes: vec!["demo:read".into()],
				expires_in_days: None,
			},
		)
		.await
		.unwrap();
	assert!(legacy_token.token.starts_with(PAT_PREFIX));
	assert!(pat.verify(&legacy_token.token).await.unwrap().is_none());

	// 1. End-to-end through `McpLayer` (`server.layer()`).
	let layered = server.router().layer(server.layer());
	let ok_resp = layered
		.clone()
		.oneshot(call_ping(Some(&created.token)))
		.await
		.unwrap();
	assert_eq!(ok_resp.status(), StatusCode::OK);
	let body = json_body(ok_resp).await;
	assert_eq!(
		body["result"]["content"][0]["text"],
		format!("pong:delegation:pat:{}", created.summary.id)
	);

	// Unknown token with the custom prefix gets 401 invalid_token from McpLayer.
	let bad_custom = layered
		.clone()
		.oneshot(call_ping(Some(
			"obk_unknown_token_with_enough_length_12345",
		)))
		.await
		.unwrap();
	assert_eq!(bad_custom.status(), StatusCode::UNAUTHORIZED);
	assert!(
		bad_custom.headers()[header::WWW_AUTHENTICATE]
			.to_str()
			.unwrap()
			.contains("invalid_token")
	);

	// Token with the wrong prefix (`pat_`) is rejected.
	let wrong_prefix = layered
		.oneshot(call_ping(Some(&legacy_token.token)))
		.await
		.unwrap();
	assert_eq!(wrong_prefix.status(), StatusCode::UNAUTHORIZED);

	// 2. End-to-end directly through `server.router()` (resolve_caller path without McpLayer).
	let direct_resp = server
		.router()
		.oneshot(call_ping(Some(&created.token)))
		.await
		.unwrap();
	assert_eq!(direct_resp.status(), StatusCode::OK);
	let direct_body = json_body(direct_resp).await;
	assert_eq!(
		direct_body["result"]["content"][0]["text"],
		format!("pong:delegation:pat:{}", created.summary.id)
	);
}

#[derive(Clone)]
struct CustomAppState {
	greeting: String,
}

async fn custom_health(State(state): State<CustomAppState>) -> String {
	state.greeting
}

#[tokio::test(flavor = "multi_thread")]
async fn router_for_merges_directly_into_custom_state_router() {
	let server = Server::builder()
		.name("stateful-mcp")
		.auth(McpAuthMode::None)
		.collect_inventory(false)
		.tool(
			DynamicTool::new(
				"echo",
				"Echoes back a fixed string.",
				json!({ "type": "object", "properties": {} }),
				|_cx, _args| async move { Ok(CallToolResult::text("from-mcp")) },
			)
			.read_only(),
		)
		.build()
		.unwrap();

	let app: Router = Router::<CustomAppState>::new()
		.route("/health", get(custom_health))
		.merge(server.router_for::<CustomAppState>())
		.with_state(CustomAppState {
			greeting: "custom-state-ok".to_owned(),
		});

	// App route using CustomAppState works.
	let health = app
		.clone()
		.oneshot(Request::get("/health").body(Body::empty()).unwrap())
		.await
		.unwrap();
	assert_eq!(health.status(), StatusCode::OK);
	let health_text = String::from_utf8(
		health
			.into_body()
			.collect()
			.await
			.unwrap()
			.to_bytes()
			.to_vec(),
	)
	.unwrap();
	assert_eq!(health_text, "custom-state-ok");

	// Merged MCP metadata endpoint works.
	let meta = app
		.clone()
		.oneshot(
			Request::get("/.well-known/mcp-connect.json")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(meta.status(), StatusCode::OK);
	let meta_json = json_body(meta).await;
	assert_eq!(meta_json["name"], "stateful-mcp");

	// Merged MCP JSON-RPC endpoint works.
	let call = app
		.oneshot(
			Request::post("/mcp")
				.header(header::CONTENT_TYPE, "application/json")
				.body(Body::from(
					json!({
						"jsonrpc": "2.0",
						"id": 42,
						"method": "tools/call",
						"params": { "name": "echo", "arguments": {} }
					})
					.to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(call.status(), StatusCode::OK);
	let call_json = json_body(call).await;
	assert_eq!(call_json["result"]["content"][0]["text"], "from-mcp");
}
