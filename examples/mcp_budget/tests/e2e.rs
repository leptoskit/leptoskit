//! End-to-end tests for `examples/mcp_budget`:
//! - `leptoskit.toml` config + manifest completeness
//! - Hierarchical access levels, MRTR confirmation, MCP Tasks, MCP Apps, Events
//! - Headless `WidgetTester` verification of `AiSettingsScreen` and `BudgetConsentScreen`
//! - Zero-drift check of the checked-in `integrations/mcp-budget/` provider bundle

use std::path::Path;
use std::time::Duration;

use leptoskit::auth::PublicSession;
use leptoskit::auth::client::session as session_query;
use leptoskit::mcp_ui::client::connect_metadata;
use leptoskit::mcp_ui::client::personal_access_tokens;
use leptoskit_idp::client::connected_apps;
use leptoskit_idp::client::consent as consent_query;
use leptoskit_mcp::Caller;
use leptoskit_mcp::ConnectMetadata;
use leptoskit_mcp::DispatchOutcome;
use leptoskit_mcp::MCP_APP_MIME_TYPE;
use leptoskit_mcp::META_ELICITATION_RESPONSE;
use leptoskit_mcp::SKILLS_EXTENSION_ID;
use leptoskit_mcp::TASKS_EXTENSION_ID;
use leptoskit_mcp::UI_EXTENSION_ID;
use leptoskit_mcp::testing::TestClient;
use leptoskit_mcp_codegen::GenerateContext;
use leptoskit_mcp_codegen::ProviderRegistry;
use leptoskit_mcp_codegen::check_generated;
use leptoskit_mcp_codegen::slugify;
use leptoskit_native::Element;
use leptoskit_query::QueryClient;
use leptoskit_reactive::Owner;
use leptoskit_reactive::untrack;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;
use mcp_budget_example::EnvelopeUpdated;
use mcp_budget_example::build_mcp_server;
use mcp_budget_example::load_example_config;
use mcp_budget_example::ui::AiSettingsScreen;
use mcp_budget_example::ui::BudgetConsentScreen;
use serde_json::json;

struct Still;

impl leptoskit_reactive::CustomExecutor for Still {
	fn spawn(&self, _task: leptoskit_reactive::PinnedFuture<()>) {}
	fn spawn_local(&self, _task: leptoskit_reactive::PinnedLocalFuture<()>) {}
}

fn mount_screen(
	fill: impl FnOnce(&QueryClient),
	draw: impl Fn() -> Element + 'static,
) -> WidgetTester {
	leptoskit_reactive::Executor::init_custom_executor(Still);
	let owner = Owner::new();
	owner.with(|| {
		let cache = QueryClient::new();
		cache.provide();
		leptoskit_auth_ui::provide(leptoskit_auth_ui::Appearance::default());
		fill(&cache);
	});
	WidgetTester::new(move || owner.with(|| untrack(&draw)), 720.0, 1400.0)
		.expect("screen renders headlessly")
}

#[test]
fn example_config_is_valid_and_manifest_exports_all_primitives() {
	let config = load_example_config().expect("leptoskit.toml parses");
	let mcp_cfg = config.mcp.as_ref().expect("[mcp] section present");
	assert_eq!(mcp_cfg.problem(), None);

	let server = build_mcp_server(&config).expect("server builds");
	let manifest = server.manifest();

	assert_eq!(manifest.name, "mcp-budget");
	assert_eq!(manifest.path, "/mcp");
	assert_eq!(manifest.tools.len(), 4);
	assert_eq!(manifest.levels.len(), 3);
	assert!(
		manifest
			.levels
			.iter()
			.any(|l| l.scope == "budget:propose" && l.default_cap)
	);
	assert!(
		manifest
			.extensions
			.contains(&SKILLS_EXTENSION_ID.to_owned())
	);
	assert!(manifest.extensions.contains(&UI_EXTENSION_ID.to_owned()));
	assert!(manifest.extensions.contains(&TASKS_EXTENSION_ID.to_owned()));

	assert!(
		manifest
			.resources
			.iter()
			.any(|r| r.uri == "ui://mcp-budget/overview"
				&& r.mime_type.as_deref() == Some(MCP_APP_MIME_TYPE))
	);
}

#[tokio::test]
async fn mcp_server_e2e_access_levels_mrtr_tasks_apps_and_events() {
	let config = load_example_config().expect("config");
	let server = build_mcp_server(&config).expect("server");

	let reader =
		TestClient::new(server.clone()).as_caller(Caller::with_scopes("reader", ["budget:read"]));
	let writer =
		TestClient::new(server.clone()).as_caller(Caller::with_scopes("writer", ["budget:write"]));

	// 1. Scope-filtered tools/list: Read caller only sees `list_envelopes`.
	let read_tools = reader.list_tools().await.result.expect("read tools");
	let names: Vec<&str> = read_tools["tools"]
		.as_array()
		.expect("arr")
		.iter()
		.filter_map(|t| t["name"].as_str())
		.collect();
	assert_eq!(names, vec!["list_envelopes"]);

	// 2. Calling a write tool with Read level returns in-band step-up challenge.
	let step_up = reader
		.call_tool("clear_envelope", json!({ "envelope": "Groceries" }))
		.await
		.result
		.expect("step up");
	assert_eq!(step_up["isError"], true);
	assert!(
		step_up["_meta"]["mcp/www_authenticate"][0]
			.as_str()
			.expect("challenge")
			.contains("budget:write")
	);

	// 3. Read caller reads MCP App HTML resource (`text/html;profile=mcp-app`) & URI template.
	let app_read = reader
		.read_resource("ui://mcp-budget/overview")
		.await
		.result
		.expect("app read");
	assert_eq!(app_read["contents"][0]["mimeType"], MCP_APP_MIME_TYPE);
	let env_read = reader
		.read_resource("budget://envelopes/Groceries")
		.await
		.result
		.expect("envelope read");
	assert!(
		env_read["contents"][0]["text"]
			.as_str()
			.expect("md")
			.contains("# Envelope: Groceries")
	);

	// 4. Write caller executes MRTR confirmation on `clear_envelope`.
	let r1 = writer
		.call_tool("clear_envelope", json!({ "envelope": "Groceries" }))
		.await
		.result
		.expect("r1");
	assert_eq!(r1["resultType"], "input_required");
	assert_eq!(
		r1["inputRequired"]["message"],
		"Clear all budgeted funds from Groceries?"
	);
	let token = r1["inputRequired"]["continuationToken"]
		.as_str()
		.expect("token")
		.to_owned();
	let DispatchOutcome::Response(r2) = writer
		.send(
			"tools/call",
			Some(json!({
				"name": "clear_envelope",
				"arguments": { "envelope": "Groceries" },
				"_meta": {
					META_ELICITATION_RESPONSE: {
						"continuationToken": token,
						"action": "accept",
						"content": { "confirmed": true }
					}
				}
			})),
		)
		.await
	else {
		panic!("expected response");
	};
	assert_eq!(
		r2.result.expect("cleared")["structuredContent"]["cleared"],
		"Groceries"
	);

	// 5. Write caller spawns async MCP Task on `import_statement`.
	let task_resp = writer
		.call_tool("import_statement", json!({ "rows": 42 }))
		.await
		.result
		.expect("task");
	assert_eq!(task_resp["resultType"], "task");
	let task_id = task_resp["task"]["taskId"]
		.as_str()
		.expect("taskId")
		.to_owned();

	for _ in 0..40 {
		let DispatchOutcome::Response(poll) = writer
			.send("tasks/get", Some(json!({ "taskId": task_id })))
			.await
		else {
			panic!("expected response");
		};

		if poll.result.as_ref().and_then(|v| v["status"].as_str()) == Some("completed") {
			break;
		}

		tokio::time::sleep(Duration::from_millis(10)).await;
	}

	let DispatchOutcome::Response(task_res) = writer
		.send("tasks/result", Some(json!({ "taskId": task_id })))
		.await
	else {
		panic!("expected response");
	};
	assert_eq!(
		task_res.result.expect("task result")["structuredContent"]["importedRows"],
		42
	);

	// 6. Typed #[mcp::event] publishes on EventHub.
	let mut rx = server.event_hub().subscribe_stream();
	let _ = server
		.event_hub()
		.publish(
			Some("writer".to_owned()),
			&EnvelopeUpdated {
				envelope: "Groceries".to_owned(),
				balance_cents: 0,
			},
		)
		.expect("publish");
	let recv = rx.try_recv().expect("event received");
	assert_eq!(recv.topic, "budget.envelope.updated");
}

#[test]
fn builder_ui_screens_render_connect_ai_and_downgradeable_consent_headlessly() {
	let meta: ConnectMetadata = serde_json::from_value(json!({
		"name": "mcp-budget",
		"title": "MCP Budget",
		"version": "0.1.0",
		"endpoint": "https://budget.example.com/mcp",
		"path": "/mcp",
		"protocolVersion": "2026-07-28",
		"supportedVersions": ["2026-07-28"],
		"authMode": "idp_and_pat",
		"patEnabled": true,
		"oauthEnabled": true,
		"toolCount": 4
	}))
	.expect("connect metadata");

	let settings_tester = mount_screen(
		move |cache| {
			cache.set_query_data(&connect_metadata(), (), meta);
			cache.set_query_data(&connected_apps(), (), Vec::new());
			cache.set_query_data(&personal_access_tokens(), (), Vec::new());
		},
		AiSettingsScreen,
	);
	assert!(
		!settings_tester
			.find_all(&Finder::text("https://budget.example.com/mcp"))
			.is_empty()
	);
	assert!(
		!settings_tester
			.find_all(&Finder::text("Acme Assistant"))
			.is_empty()
	);
	assert!(
		!settings_tester
			.find_all(&Finder::text("Claude & Claude Code"))
			.is_empty()
	);

	let session: Option<PublicSession> = Some(
		serde_json::from_value(json!({
			"id": "00000000-0000-4000-8000-000000000001",
			"account_id": "00000000-0000-4000-8000-000000000002",
			"aal": "aal1",
			"authenticated_at": "2026-11-18T09:00:00Z",
			"mfa_at": null,
			"last_seen_at": "2026-12-04T08:30:00Z",
			"idle_expires_at": "2026-12-18T09:00:00Z",
			"expires_at": "2027-02-18T09:00:00Z",
			"device": "Firefox on macOS",
			"revoked_at": null,
			"created_at": "2026-11-18T09:00:00Z",
		}))
		.expect("session"),
	);
	let consent_req: leptoskit::idp::ConsentRequest = serde_json::from_value(json!({
		"app": { "client_id": "https://claude.ai/client.json", "name": "Claude", "site": "claude.ai" },
		"scopes": [
			{ "name": "budget:read", "description": "Read" },
			{ "name": "budget:propose", "description": "Propose" },
			{ "name": "budget:write", "description": "Write" }
		],
		"redirect_host": "claude.ai",
		"loopback": false
	}))
	.expect("consent request");

	let consent_tester = mount_screen(
		move |cache| {
			cache.set_query_data(&session_query(), (), session);
			cache.set_query_data(&consent_query(), "req-1".to_owned(), consent_req);
		},
		|| BudgetConsentScreen(Some("req-1".to_owned())),
	);
	let tree = consent_tester.semantics();
	assert!(
		tree.contains("radio \"Suggest changes\" [checked=true]"),
		"consent screen must preselect default_cap (`Propose` / Suggest changes); got:\n{tree}"
	);
	assert!(tree.contains("radio \"Full control\" [checked=false]"));
}

#[test]
fn checked_in_provider_plugins_have_zero_drift() {
	let example_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
	let config = load_example_config().expect("config");
	let mcp_cfg = config.mcp.as_ref().expect("[mcp] config");
	let server = build_mcp_server(&config).expect("server");
	let manifest = server.manifest();

	let origin = config
		.auth
		.as_ref()
		.and_then(|a| a.origin.as_deref())
		.expect("[auth].origin");
	let endpoint = format!("{}{}", origin.trim_end_matches('/'), manifest.path);

	let mut registry = ProviderRegistry::with_builtins();
	registry.register_from_config(&mcp_cfg.plugins);

	let ctx =
		GenerateContext::new(&manifest, &mcp_cfg.plugins, endpoint).with_project_root(example_dir);
	let files = registry.generate(&ctx, &[]).expect("generate plugins");
	assert!(!files.is_empty());

	let bundle_dir = example_dir
		.join(&mcp_cfg.plugins.out)
		.join(slugify(&manifest.name));
	let report = check_generated(example_dir, &bundle_dir, &files).expect("check_generated");
	assert!(
		report.is_clean(),
		"checked-in plugin bundle drifted! missing={:?} drifted={:?}",
		report.missing,
		report.drifted
	);
}
