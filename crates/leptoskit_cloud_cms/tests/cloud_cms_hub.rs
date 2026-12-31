//! Extensive integration tests for `leptoskit_cloud_cms` (multi-tenant cluster
//! CMS Hub):
//! - Strict tenant isolation between independent orgs/environments.
//! - Hosted `/api/{org}/{project}/{env}/cms-mcp` Streamable HTTP MCP `2026-07-28`
//!   enforcing `EditorialRole` × `TokenScope` (`cms_read`, `cms_draft`, `cms_publish`)
//!   and firing edge `Cache-Tag` purges on publish.
//! - Environment bindings: `MirrorProduction` preview scratch isolation,
//!   `ForkProduction` independent staging edits, and dry-run/apply `promote`.
//! - Spend-cap & quota enforcement: pauses writes/uploads with `402 Payment Required`
//!   while public reads and portable `/export` remain 100% operational.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use http_body_util::BodyExt as _;
use leptoskit_cloud::access::TokenScope;
use leptoskit_cloud::cms::CmsQuotaLimits;
use leptoskit_cloud::cms::EditorialRole;
use leptoskit_cloud_cms::CmsHub;
use leptoskit_cloud_cms::CmsHubError;
use leptoskit_cloud_cms::HubCredential;
use leptoskit_cloud_cms::RecordingCachePurger;
use leptoskit_cloud_cms::TenantRegistration;
use leptoskit_cms::Actor;
use leptoskit_cms::MCP_PROTOCOL_VERSION;
use leptoskit_cms::SlotValue;
use leptoskit_config::CmsCacheConfig;
use leptoskit_config::CmsEnvironmentBinding;
use serde_json::Value;
use serde_json::json;
use tower::ServiceExt as _;
use uuid::Uuid;

fn reg(
	tenant: Uuid,
	org: &str,
	project: &str,
	env: &str,
	binding: CmsEnvironmentBinding,
	upstream_production: Option<Uuid>,
) -> TenantRegistration {
	TenantRegistration {
		tenant,
		organization: org.to_owned(),
		project: project.to_owned(),
		environment: env.to_owned(),
		space: format!("{org}-{project}"),
		site_origin: format!("https://{project}.example.com"),
		preview_secret: b"hub-secret-key".to_vec(),
		cache_config: CmsCacheConfig::default(),
		binding,
		upstream_production,
		quota: CmsQuotaLimits::FREE,
	}
}

fn new_hub() -> (CmsHub, Arc<RecordingCachePurger>) {
	let purger = Arc::new(RecordingCachePurger::default());
	let cloned: Arc<RecordingCachePurger> = Arc::clone(&purger);
	(CmsHub::new(cloned), purger)
}

async fn get_json(app: &Router, uri: &str) -> (StatusCode, Value) {
	let resp = app
		.clone()
		.oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
		.await
		.unwrap();
	let status = resp.status();
	let bytes = resp.into_body().collect().await.unwrap().to_bytes();
	let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
	(status, body)
}

async fn post_mcp(
	app: &Router,
	uri: &str,
	bearer: &str,
	payload: &Value,
) -> (StatusCode, Option<String>) {
	let resp = app
		.clone()
		.oneshot(
			Request::builder()
				.method("POST")
				.uri(uri)
				.header("authorization", format!("Bearer {bearer}"))
				.header("content-type", "application/json")
				.body(Body::from(payload.to_string()))
				.unwrap(),
		)
		.await
		.unwrap();
	let status = resp.status();
	let proto = resp
		.headers()
		.get("mcp-protocol-version")
		.and_then(|v| v.to_str().ok())
		.map(ToOwned::to_owned);
	(status, proto)
}

#[tokio::test]
async fn multi_tenant_isolation_between_independent_orgs() {
	let (hub, _purger) = new_hub();
	let tenant_a = Uuid::new_v4();
	let tenant_b = Uuid::new_v4();

	hub.register_tenant(reg(
		tenant_a,
		"acme",
		"web",
		"production",
		CmsEnvironmentBinding::Isolated,
		None,
	))
	.unwrap();
	hub.register_tenant(reg(
		tenant_b,
		"beta",
		"shop",
		"production",
		CmsEnvironmentBinding::Isolated,
		None,
	))
	.unwrap();

	hub.publish_entry(
		tenant_a,
		"home.hero",
		"en",
		SlotValue::Text("Acme Hero".to_owned()),
		Actor::Human {
			id: "alice".to_owned(),
		},
		None,
	)
	.unwrap();
	hub.publish_entry(
		tenant_b,
		"home.hero",
		"en",
		SlotValue::Text("Beta Hero".to_owned()),
		Actor::Human {
			id: "bob".to_owned(),
		},
		None,
	)
	.unwrap();

	hub.register_credential(HubCredential {
		bearer: "tok-publish".to_owned(),
		tenant: tenant_a,
		role: EditorialRole::Editor,
		scopes: vec![TokenScope::CmsPublish],
		actor_id: "editor-1".to_owned(),
	});

	let app = hub.router();
	let (status_a, body_a) = get_json(
		&app,
		&format!(
			"/t/{}/_leptoskit/cms/api/slots/home.hero?locale=en",
			tenant_a.simple()
		),
	)
	.await;
	assert_eq!(status_a, StatusCode::OK);
	assert_eq!(body_a["value"]["Text"], "Acme Hero");

	let (status_b, body_b) = get_json(
		&app,
		&format!(
			"/t/{}/_leptoskit/cms/api/slots/home.hero?locale=en",
			tenant_b.simple()
		),
	)
	.await;
	assert_eq!(status_b, StatusCode::OK);
	assert_eq!(body_b["value"]["Text"], "Beta Hero");

	// Tenant A token cannot reach Tenant B's hosted MCP endpoint (403 tenant_mismatch).
	let (cross_status, _) = post_mcp(
		&app,
		"/api/beta/shop/production/cms-mcp",
		"tok-publish",
		&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
	)
	.await;
	assert_eq!(cross_status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn hosted_mcp_enforces_editorial_roles_scopes_and_cache_tag_purge() {
	let (hub, purger) = new_hub();
	let tenant = Uuid::new_v4();
	hub.register_tenant(reg(
		tenant,
		"acme",
		"web",
		"production",
		CmsEnvironmentBinding::Isolated,
		None,
	))
	.unwrap();
	hub.publish_entry(
		tenant,
		"home.hero",
		"en",
		SlotValue::Text("Acme Hero".to_owned()),
		Actor::Human {
			id: "alice".to_owned(),
		},
		None,
	)
	.unwrap();

	hub.register_credential(HubCredential {
		bearer: "tok-read".to_owned(),
		tenant,
		role: EditorialRole::Viewer,
		scopes: vec![TokenScope::CmsRead],
		actor_id: "viewer-1".to_owned(),
	});
	hub.register_credential(HubCredential {
		bearer: "tok-draft".to_owned(),
		tenant,
		role: EditorialRole::Author,
		scopes: vec![TokenScope::CmsDraft],
		actor_id: "author-1".to_owned(),
	});
	hub.register_credential(HubCredential {
		bearer: "tok-publish".to_owned(),
		tenant,
		role: EditorialRole::Editor,
		scopes: vec![TokenScope::CmsPublish],
		actor_id: "editor-1".to_owned(),
	});

	let app = hub.router();
	let uri = "/api/acme/web/production/cms-mcp";

	let (read_status, proto) = post_mcp(
		&app,
		uri,
		"tok-read",
		&json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"cms_list_entries","arguments":{}}}),
	)
	.await;
	assert_eq!(read_status, StatusCode::OK);
	assert_eq!(proto.as_deref(), Some(MCP_PROTOCOL_VERSION));

	let (read_write_status, _) = post_mcp(
		&app,
		uri,
		"tok-read",
		&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"cms_upsert_draft","arguments":{"key":"home.hero","markdown":"nope"}}}),
	)
	.await;
	assert_eq!(read_write_status, StatusCode::FORBIDDEN);

	let (draft_status, _) = post_mcp(
		&app,
		uri,
		"tok-draft",
		&json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"cms_upsert_draft","arguments":{"key":"home.hero","markdown":"Drafted by Author"}}}),
	)
	.await;
	assert_eq!(draft_status, StatusCode::OK);

	let (draft_pub_status, _) = post_mcp(
		&app,
		uri,
		"tok-draft",
		&json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"cms_publish","arguments":{"key":"home.hero","text":"Live?"}}}),
	)
	.await;
	assert_eq!(draft_pub_status, StatusCode::FORBIDDEN);

	let purges_before = purger.events().len();
	let (pub_status, _) = post_mcp(
		&app,
		uri,
		"tok-publish",
		&json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"cms_publish","arguments":{"key":"home.hero","text":"Updated by Editor","actor_kind":"human"}}}),
	)
	.await;
	assert_eq!(pub_status, StatusCode::OK);
	assert!(purger.events().len() > purges_before);
}

#[tokio::test]
async fn environment_mirror_fork_and_promote_workflows() {
	let (hub, _purger) = new_hub();
	let prod_id = Uuid::new_v4();
	let preview_id = Uuid::new_v4();
	let staging_id = Uuid::new_v4();

	hub.register_tenant(reg(
		prod_id,
		"acme",
		"web",
		"production",
		CmsEnvironmentBinding::Isolated,
		None,
	))
	.unwrap();
	hub.publish_entry(
		prod_id,
		"home.hero",
		"en",
		SlotValue::Text("Production Hero v1".to_owned()),
		Actor::System,
		None,
	)
	.unwrap();

	// Preview mirrors production; preview scratch writes never mutate production.
	hub.register_tenant(reg(
		preview_id,
		"acme",
		"web",
		"pr-42",
		CmsEnvironmentBinding::MirrorProduction,
		Some(prod_id),
	))
	.unwrap();
	assert_eq!(
		hub.read_slot(preview_id, "home.hero", "en").unwrap(),
		Some(SlotValue::Text("Production Hero v1".to_owned()))
	);
	hub.publish_entry(
		preview_id,
		"home.hero",
		"en",
		SlotValue::Text("PR-42 Scratch Hero".to_owned()),
		Actor::System,
		None,
	)
	.unwrap();
	assert_eq!(
		hub.read_slot(prod_id, "home.hero", "en").unwrap(),
		Some(SlotValue::Text("Production Hero v1".to_owned()))
	);

	// Staging forks production, edits independently, previews promote dry-run, then promotes.
	hub.register_tenant(reg(
		staging_id,
		"acme",
		"web",
		"staging",
		CmsEnvironmentBinding::ForkProduction,
		Some(prod_id),
	))
	.unwrap();
	hub.publish_entry(
		staging_id,
		"home.hero",
		"en",
		SlotValue::Text("Staging Hero v2".to_owned()),
		Actor::Human {
			id: "alice".to_owned(),
		},
		None,
	)
	.unwrap();

	let actor = Actor::Human {
		id: "alice".to_owned(),
	};
	let dry_diff = hub
		.promote(staging_id, prod_id, &["home.hero".to_owned()], &actor, true)
		.unwrap();
	assert_eq!(dry_diff.len(), 1);
	assert!(!dry_diff[0].applied);
	assert_eq!(
		hub.read_slot(prod_id, "home.hero", "en").unwrap(),
		Some(SlotValue::Text("Production Hero v1".to_owned()))
	);

	let applied = hub
		.promote(
			staging_id,
			prod_id,
			&["home.hero".to_owned()],
			&actor,
			false,
		)
		.unwrap();
	assert!(applied[0].applied);
	assert_eq!(
		hub.read_slot(prod_id, "home.hero", "en").unwrap(),
		Some(SlotValue::Text("Staging Hero v2".to_owned()))
	);
}

#[tokio::test]
async fn spend_cap_pauses_writes_while_reads_and_export_stay_live() {
	let (hub, _purger) = new_hub();
	let prod_id = Uuid::new_v4();
	hub.register_tenant(reg(
		prod_id,
		"acme",
		"web",
		"production",
		CmsEnvironmentBinding::Isolated,
		None,
	))
	.unwrap();
	hub.publish_entry(
		prod_id,
		"home.hero",
		"en",
		SlotValue::Text("Production Hero v1".to_owned()),
		Actor::System,
		None,
	)
	.unwrap();

	let summary = hub.set_spend_cap_hit(prod_id, true).unwrap();
	assert!(summary.writes_paused);

	let paused_err = hub
		.publish_entry(
			prod_id,
			"home.hero",
			"en",
			SlotValue::Text("Blocked write".to_owned()),
			Actor::System,
			None,
		)
		.unwrap_err();
	assert!(matches!(paused_err, CmsHubError::WritesPaused(_, _)));

	let app = hub.router();
	let (read_status, _) = get_json(
		&app,
		&format!(
			"/t/{}/_leptoskit/cms/api/slots/home.hero?locale=en",
			prod_id.simple()
		),
	)
	.await;
	assert_eq!(read_status, StatusCode::OK);

	let (export_status, exported) =
		get_json(&app, &format!("/t/{}/export", prod_id.simple())).await;
	assert_eq!(export_status, StatusCode::OK);
	assert_eq!(exported["writes_paused"], true);
	assert_eq!(exported["entries"].as_array().unwrap().len(), 1);
}
