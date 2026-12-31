//! Integration tests for Phase 5 MCP extensions:
//! - Stateless HMAC-SHA256-sealed MRTR elicitations & confirmations (`2026-07-28`)
//! - MCP Tasks (`io.modelcontextprotocol/tasks`, SEP-2663) with tenant isolation
//! - MCP Apps (`io.modelcontextprotocol/ui`, SEP-1865) sandboxed widgets + CSP
//! - Opt-in MCP Events (`#[mcp::event]`), Standard Webhooks signing, and SSE

#![cfg(feature = "server")]

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use http_body_util::BodyExt as _;
use leptoskit_config::McpAuthMode;
use leptoskit_mcp::BearerVerifier;
use leptoskit_mcp::CallToolResult;
use leptoskit_mcp::Caller;
use leptoskit_mcp::DynamicTool;
use leptoskit_mcp::MCP_APP_MIME_TYPE;
use leptoskit_mcp::META_ELICITATION_RESPONSE;
use leptoskit_mcp::McpApp;
use leptoskit_mcp::McpAppCsp;
use leptoskit_mcp::McpError;
use leptoskit_mcp::McpEvent;
use leptoskit_mcp::Server;
use leptoskit_mcp::TASKS_EXTENSION_ID;
use leptoskit_mcp::UI_EXTENSION_ID;
use leptoskit_mcp::testing::TestClient;
use leptoskit_mcp::verify_standard_webhook;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use tower::ServiceExt as _;

#[leptoskit_mcp::app(
	uri = "ui://ext-test/budget-card",
	title = "Budget Card",
	scope = "read"
)]
/// Interactive budget overview widget.
fn budget_card_app() -> McpApp {
	McpApp::sandboxed_widget(
		"budget-card",
		"ui://ext-test/budget-card",
		"Budget Card",
		"# Monthly Summary\nReady to inspect.",
	)
	.description("Interactive budget overview widget.")
	.csp(
		McpAppCsp::new()
			.connect_domain("https://api.example.com")
			.resource_domain("https://cdn.example.com"),
	)
}

#[leptoskit_mcp::event(topic = "budget.transaction.created")]
#[derive(Debug, Clone, Serialize, Deserialize)]
struct TransactionCreated {
	id: String,
	amount_cents: i64,
}

#[derive(Debug, Deserialize)]
struct TransferForm {
	destination: String,
	memo: String,
}

struct StaticTokenVerifier;

impl BearerVerifier for StaticTokenVerifier {
	fn verify(
		&self,
		token: &str,
	) -> std::pin::Pin<Box<dyn Future<Output = leptoskit_mcp::Result<Caller>> + Send + '_>> {
		let caller = match token {
			"tok-alice" => Ok(Caller::with_scopes("alice", ["read", "write"])),
			"tok-bob" => Ok(Caller::with_scopes("bob", ["read", "write"])),
			_ => Err(McpError::Unauthorized("unknown token".to_owned())),
		};

		Box::pin(async move { caller })
	}
}

fn build_confirm_server(secret: &[u8], counter: Arc<AtomicUsize>) -> Server {
	let tool = DynamicTool::new(
		"delete_invoice",
		"Permanently delete an invoice.",
		json!({
			"type": "object",
			"properties": { "id": { "type": "string" } },
			"required": ["id"]
		}),
		move |_cx, args| {
			let counter = Arc::clone(&counter);
			async move {
				counter.fetch_add(1, Ordering::SeqCst);
				Ok(CallToolResult::structured(json!({
					"deleted": args.get("id").cloned().unwrap_or(Value::Null)
				})))
			}
		},
	)
	.confirm("Permanently delete invoice {id}?");

	Server::builder()
		.collect_inventory(false)
		.elicitation_secret(secret)
		.tool(tool)
		.build()
		.expect("confirm server builds")
}

#[tokio::test]
async fn mrtr_declarative_confirm_roundtrips_statelessly_across_replicas() {
	let hits = Arc::new(AtomicUsize::new(0));
	let replica_a = build_confirm_server(b"shared-cluster-hmac-secret", Arc::clone(&hits));
	let replica_b = build_confirm_server(b"shared-cluster-hmac-secret", Arc::clone(&hits));

	let alice_a = TestClient::new(replica_a).as_caller(Caller::with_scopes("alice", ["write"]));
	let alice_b =
		TestClient::new(replica_b.clone()).as_caller(Caller::with_scopes("alice", ["write"]));
	let bob_b = TestClient::new(replica_b.clone()).as_caller(Caller::with_scopes("bob", ["write"]));

	// Round 1 on replica A: returns input_required + sealed token, does NOT run handler.
	let round1 = alice_a
		.call_tool("delete_invoice", json!({ "id": "inv-42" }))
		.await;
	assert!(round1.error.is_none());
	let r1 = round1.result.expect("round1 result");
	assert_eq!(r1["resultType"], "input_required");
	assert_eq!(
		r1["inputRequired"]["message"],
		"Permanently delete invoice inv-42?"
	);
	let token = r1["inputRequired"]["continuationToken"]
		.as_str()
		.expect("continuation token")
		.to_owned();
	assert_eq!(hits.load(Ordering::SeqCst), 0);

	// Tampered token rejected.
	let tampered = alice_b
		.send(
			"tools/call",
			Some(json!({
				"name": "delete_invoice",
				"arguments": { "id": "inv-42" },
				"_meta": {
					META_ELICITATION_RESPONSE: {
						"continuationToken": format!("{token}x"),
						"action": "accept",
						"content": { "confirmed": true }
					}
				}
			})),
		)
		.await;
	assert!(matches!(
		tampered,
		leptoskit_mcp::DispatchOutcome::Response(ref r) if r.error.as_ref().is_some_and(|e| e.code == -32602)
	));

	// Wrong caller rejected (cannot replay Alice's confirmation as Bob).
	let wrong_caller = bob_b
		.send(
			"tools/call",
			Some(json!({
				"name": "delete_invoice",
				"arguments": { "id": "inv-42" },
				"_meta": {
					META_ELICITATION_RESPONSE: {
						"continuationToken": token,
						"action": "accept",
						"content": { "confirmed": true }
					}
				}
			})),
		)
		.await;
	assert!(matches!(
		wrong_caller,
		leptoskit_mcp::DispatchOutcome::Response(ref r) if r.error.as_ref().is_some_and(|e| e.code == -32602)
	));

	// Modified arguments rejected (cannot confirm inv-42 then delete inv-99).
	let changed_args = alice_b
		.send(
			"tools/call",
			Some(json!({
				"name": "delete_invoice",
				"arguments": { "id": "inv-99" },
				"_meta": {
					META_ELICITATION_RESPONSE: {
						"continuationToken": token,
						"action": "accept",
						"content": { "confirmed": true }
					}
				}
			})),
		)
		.await;
	assert!(matches!(
		changed_args,
		leptoskit_mcp::DispatchOutcome::Response(ref r) if r.error.as_ref().is_some_and(|e| e.code == -32602)
	));

	// User decline cancels cleanly without executing the handler.
	let declined = alice_b
		.send(
			"tools/call",
			Some(json!({
				"name": "delete_invoice",
				"arguments": { "id": "inv-42" },
				"_meta": {
					META_ELICITATION_RESPONSE: {
						"continuationToken": token,
						"action": "decline"
					}
				}
			})),
		)
		.await;
	let leptoskit_mcp::DispatchOutcome::Response(declined_resp) = declined else {
		panic!("expected response");
	};
	assert_eq!(
		declined_resp.result.expect("result")["structuredContent"]["cancelled"],
		true
	);
	assert_eq!(hits.load(Ordering::SeqCst), 0);

	// Round 2 accepted on replica B (stateless cross-replica verification!) executes handler.
	let accepted = alice_b
		.send(
			"tools/call",
			Some(json!({
				"name": "delete_invoice",
				"arguments": { "id": "inv-42" },
				"_meta": {
					META_ELICITATION_RESPONSE: {
						"continuationToken": token,
						"action": "accept",
						"content": { "confirmed": true }
					}
				}
			})),
		)
		.await;
	let leptoskit_mcp::DispatchOutcome::Response(ok_resp) = accepted else {
		panic!("expected response");
	};
	let body = ok_resp.result.expect("accepted result");
	assert_eq!(body["resultType"], "complete");
	assert_eq!(body["structuredContent"]["deleted"], "inv-42");
	assert_eq!(hits.load(Ordering::SeqCst), 1);

	// Legacy 2025-06-18 client degrades gracefully (executes without MRTR).
	let legacy = TestClient::new(replica_b)
		.as_caller(Caller::with_scopes("alice", ["write"]))
		.with_protocol_version("2025-06-18");
	let legacy_resp = legacy
		.call_tool("delete_invoice", json!({ "id": "inv-legacy" }))
		.await;
	assert_eq!(
		legacy_resp.result.expect("legacy result")["structuredContent"]["deleted"],
		"inv-legacy"
	);
	assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn arguments_that_do_not_fit_the_schema_reach_neither_the_handler_nor_the_user() {
	let hits = Arc::new(AtomicUsize::new(0));
	let client = TestClient::new(build_confirm_server(b"secret", Arc::clone(&hits)));

	for (arguments, problem) in [
		(json!({}), "Invalid arguments: `id` is required."),
		(Value::Null, "Invalid arguments: `id` is required."),
		(
			json!({ "id": 42 }),
			"Invalid arguments: `id` must be of type string, not number.",
		),
	] {
		let refused = client
			.call_tool("delete_invoice", arguments)
			.await
			.result
			.expect("a tool error, which the agent reads");
		// Not a request to confirm a deletion that could not run.
		assert_eq!(refused["resultType"], "complete");
		assert_eq!(refused["isError"], true);
		assert_eq!(refused["content"][0]["text"], problem);
	}

	assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn programmatic_cx_elicit_form_roundtrip() {
	let tool = DynamicTool::new(
		"transfer_funds",
		"Transfer funds after eliciting destination and memo.",
		json!({ "type": "object", "properties": { "amount": { "type": "integer" } } }),
		|cx, args| async move {
			let form: TransferForm = cx.elicit(
				"transfer_details",
				"Select the destination account and memo.",
				json!({
					"type": "object",
					"properties": {
						"destination": { "type": "string" },
						"memo": { "type": "string" }
					},
					"required": ["destination", "memo"]
				}),
			)?;
			Ok(CallToolResult::structured(json!({
				"amount": args["amount"],
				"destination": form.destination,
				"memo": form.memo,
			})))
		},
	);

	let server = Server::builder()
		.collect_inventory(false)
		.tool(tool)
		.build()
		.expect("server");
	let client = TestClient::new(server).as_caller(Caller::with_scopes("alice", ["write"]));

	let r1 = client
		.call_tool("transfer_funds", json!({ "amount": 5000 }))
		.await
		.result
		.expect("r1");
	assert_eq!(r1["resultType"], "input_required");
	assert_eq!(r1["inputRequired"]["promptId"], "transfer_details");
	let token = r1["inputRequired"]["continuationToken"]
		.as_str()
		.expect("token");

	let leptoskit_mcp::DispatchOutcome::Response(r2) = client
		.send(
			"tools/call",
			Some(json!({
				"name": "transfer_funds",
				"arguments": { "amount": 5000 },
				"_meta": {
					META_ELICITATION_RESPONSE: {
						"continuationToken": token,
						"action": "accept",
						"content": { "destination": "Savings", "memo": "Emergency fund" }
					}
				}
			})),
		)
		.await
	else {
		panic!("expected response");
	};
	let body = r2.result.expect("r2 result");
	assert_eq!(body["resultType"], "complete");
	assert_eq!(body["structuredContent"]["destination"], "Savings");
	assert_eq!(body["structuredContent"]["memo"], "Emergency fund");
}

#[tokio::test]
async fn mcp_tasks_lifecycle_cancel_and_tenant_isolation() {
	let fast_task = DynamicTool::new(
		"import_csv",
		"Asynchronously import bank transactions.",
		json!({ "type": "object", "properties": { "rows": { "type": "integer" } } }),
		|_cx, args| async move {
			tokio::time::sleep(Duration::from_millis(20)).await;
			Ok(CallToolResult::structured(json!({
				"imported": args.get("rows").cloned().unwrap_or(json!(0))
			})))
		},
	)
	.as_task(true);

	let slow_task = DynamicTool::new(
		"reconcile_all",
		"Long-running reconciliation task.",
		json!({ "type": "object" }),
		|_cx, _args| async move {
			tokio::time::sleep(Duration::from_secs(30)).await;
			Ok(CallToolResult::text("done"))
		},
	)
	.as_task(true);

	let server = Server::builder()
		.collect_inventory(false)
		.tool(fast_task)
		.tool(slow_task)
		.build()
		.expect("task server");

	let alice = TestClient::new(server.clone()).as_caller(Caller::with_scopes("alice", ["write"]));
	let bob = TestClient::new(server).as_caller(Caller::with_scopes("bob", ["write"]));

	// Capabilities advertise io.modelcontextprotocol/tasks and tool metadata marks task support.
	let discover = alice.discover().await.result.expect("discover");
	assert!(discover["capabilities"]["extensions"][TASKS_EXTENSION_ID].is_object());
	let tools = alice.list_tools().await.result.expect("tools/list");
	assert_eq!(
		tools["tools"][0]["_meta"][TASKS_EXTENSION_ID]["supported"],
		true
	);

	// Spawn fast task as Alice.
	let created = alice
		.call_tool("import_csv", json!({ "rows": 128 }))
		.await
		.result
		.expect("task created");
	assert_eq!(created["resultType"], "task");
	let task_id = created["task"]["taskId"]
		.as_str()
		.expect("taskId")
		.to_owned();

	// Bob CANNOT see, read, or cancel Alice's task!
	let bob_get = bob
		.send("tasks/get", Some(json!({ "taskId": task_id })))
		.await;
	assert!(matches!(
		bob_get,
		leptoskit_mcp::DispatchOutcome::Response(ref r) if r.error.as_ref().is_some_and(|e| e.code == -32602)
	));
	let bob_list = bob.send("tasks/list", None).await;
	let leptoskit_mcp::DispatchOutcome::Response(bob_list_resp) = bob_list else {
		panic!("expected response");
	};
	assert_eq!(
		bob_list_resp.result.expect("list")["tasks"]
			.as_array()
			.expect("array")
			.len(),
		0
	);

	// Poll until completed, then fetch tasks/result.
	for _ in 0..40 {
		let leptoskit_mcp::DispatchOutcome::Response(poll) = alice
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

	let leptoskit_mcp::DispatchOutcome::Response(res) = alice
		.send("tasks/result", Some(json!({ "taskId": task_id })))
		.await
	else {
		panic!("expected response");
	};
	let body = res.result.expect("task result");
	assert_eq!(body["resultType"], "complete");
	assert_eq!(body["structuredContent"]["imported"], 128);
	assert_eq!(
		body["_meta"]["io.modelcontextprotocol/related-task"]["taskId"],
		task_id
	);

	// Spawn slow task and cancel it cleanly.
	let slow = alice
		.call_tool("reconcile_all", json!({}))
		.await
		.result
		.expect("slow task");
	let slow_id = slow["task"]["taskId"].as_str().expect("slow id").to_owned();
	let leptoskit_mcp::DispatchOutcome::Response(cancelled) = alice
		.send("tasks/cancel", Some(json!({ "taskId": slow_id })))
		.await
	else {
		panic!("expected response");
	};
	assert_eq!(cancelled.result.expect("cancelled")["status"], "cancelled");
}

#[tokio::test]
async fn mcp_apps_ui_extension_csp_scopes_and_non_ui_fallback() {
	let tool = DynamicTool::new(
		"budget_overview",
		"Shows the current monthly budget summary.",
		json!({ "type": "object" }),
		|_cx, _args| async move {
			Ok(CallToolResult::structured_with_text(
				"Remaining: $420.00",
				json!({ "remainingCents": 42_000 }),
			))
		},
	)
	.read_only()
	.scope("read")
	.ui("ui://ext-test/budget-card");

	let server = Server::builder()
		.collect_inventory(true)
		.tool(tool)
		.build()
		.expect("apps server");

	let reader = TestClient::new(server.clone()).as_caller(Caller::with_scopes("alice", ["read"]));
	let unscoped =
		TestClient::new(server).as_caller(Caller::with_scopes("guest", Vec::<&str>::new()));

	// Capabilities advertise io.modelcontextprotocol/ui with SEP-1865 MIME type.
	let discover = reader.discover().await.result.expect("discover");
	assert_eq!(
		discover["capabilities"]["extensions"][UI_EXTENSION_ID]["mimeTypes"],
		json!([MCP_APP_MIME_TYPE])
	);

	// Tool carries both nested _meta.ui.resourceUri and flat _meta["ui/resourceUri"].
	let tools = reader.list_tools().await.result.expect("tools");
	let overview = tools["tools"]
		.as_array()
		.expect("tools array")
		.iter()
		.find(|t| t["name"] == "budget_overview")
		.expect("budget_overview tool");
	assert_eq!(
		overview["_meta"]["ui"]["resourceUri"],
		"ui://ext-test/budget-card"
	);
	assert_eq!(
		overview["_meta"]["ui/resourceUri"],
		"ui://ext-test/budget-card"
	);

	// Scoped reader sees the app in resources/list and reads its HTML + CSP metadata.
	let resources = reader.list_resources().await.result.expect("resources");
	assert!(
		resources["resources"]
			.as_array()
			.expect("arr")
			.iter()
			.any(|r| r["uri"] == "ui://ext-test/budget-card" && r["mimeType"] == MCP_APP_MIME_TYPE)
	);

	let read = reader
		.read_resource("ui://ext-test/budget-card")
		.await
		.result
		.expect("read app");
	let content = &read["contents"][0];
	assert_eq!(content["mimeType"], MCP_APP_MIME_TYPE);
	let html = content["text"].as_str().expect("html");
	assert!(html.contains("--color-background-primary"));
	assert!(html.contains("ui/initialize"));
	assert!(html.contains("ui/notifications/tool-result"));
	assert_eq!(
		content["_meta"]["ui"]["csp"]["connectDomains"],
		json!(["https://api.example.com"])
	);

	// Unscoped caller cannot read the scope-protected UI resource.
	let denied = unscoped.read_resource("ui://ext-test/budget-card").await;
	assert_eq!(denied.error.expect("scope error").code, -32001);

	// Non-UI client fallback still gets text content + structuredContent from tools/call.
	let call = reader
		.call_tool("budget_overview", json!({}))
		.await
		.result
		.expect("tool result");
	assert_eq!(call["content"][0]["text"], "Remaining: $420.00");
	assert_eq!(call["structuredContent"]["remainingCents"], 42_000);
}

#[tokio::test]
async fn opt_in_events_disabled_by_default_and_standard_webhooks_signing() {
	// 1. Disabled by default: subscriptions/list -> -32601, GET /mcp/events -> 404.
	let default_server = Server::builder()
		.collect_inventory(false)
		.build()
		.expect("server");
	let default_client = TestClient::new(default_server.clone());
	let leptoskit_mcp::DispatchOutcome::Response(disabled_resp) =
		default_client.send("subscriptions/list", None).await
	else {
		panic!("expected response");
	};
	assert_eq!(disabled_resp.error.expect("method not found").code, -32601);

	let resp_404 = default_server
		.router()
		.oneshot(
			Request::builder()
				.uri("/mcp/events")
				.body(Body::empty())
				.expect("req"),
		)
		.await
		.expect("response");
	assert_eq!(resp_404.status(), StatusCode::NOT_FOUND);

	// 2. Enabled: subscriptions CRUD + Standard Webhooks HMAC signing.
	let server = Server::builder()
		.collect_inventory(false)
		.events_enabled(true)
		.build()
		.expect("events server");

	let alice = TestClient::new(server.clone()).as_caller(Caller::with_scopes("alice", ["read"]));
	let bob = TestClient::new(server.clone()).as_caller(Caller::with_scopes("bob", ["read"]));

	// Plain non-loopback http:// rejected.
	let leptoskit_mcp::DispatchOutcome::Response(bad_url) = alice
		.send(
			"subscriptions/create",
			Some(json!({
				"url": "http://insecure.example.com/hook",
				"topics": [TransactionCreated::TOPIC]
			})),
		)
		.await
	else {
		panic!("expected response");
	};
	assert_eq!(bad_url.error.expect("bad url error").code, -32602);

	// Valid https:// subscription created for Alice.
	let leptoskit_mcp::DispatchOutcome::Response(created) = alice
		.send(
			"subscriptions/create",
			Some(json!({
				"url": "https://hooks.example.com/budget",
				"topics": [TransactionCreated::TOPIC]
			})),
		)
		.await
	else {
		panic!("expected response");
	};
	let created_val = created.result.expect("created");
	let sub_id = created_val["subscription"]["id"]
		.as_str()
		.expect("sub_id")
		.to_owned();
	let secret = created_val["signingSecret"]
		.as_str()
		.expect("secret")
		.to_owned();
	assert!(secret.starts_with("whsec_"));

	// Bob cannot delete Alice's subscription.
	let leptoskit_mcp::DispatchOutcome::Response(bob_del) = bob
		.send("subscriptions/delete", Some(json!({ "id": sub_id })))
		.await
	else {
		panic!("expected response");
	};
	assert_eq!(bob_del.error.expect("bob cannot delete").code, -32602);

	// Publish typed #[mcp::event] and verify Standard Webhooks HMAC signature.
	let envelope = server
		.event_hub()
		.publish(
			Some("alice".to_owned()),
			&TransactionCreated {
				id: "tx-7".to_owned(),
				amount_cents: -1250,
			},
		)
		.expect("publish");
	let deliveries = server
		.event_hub()
		.prepare_webhook_deliveries(&envelope)
		.expect("deliveries");
	assert_eq!(deliveries.len(), 1);
	let (url, headers, body) = &deliveries[0];
	assert_eq!(url, "https://hooks.example.com/budget");
	let ts: u64 = headers.webhook_timestamp.parse().expect("ts");
	assert!(verify_standard_webhook(
		secret.as_bytes(),
		&headers.webhook_id,
		ts,
		body,
		&headers.webhook_signature
	));
	assert!(!verify_standard_webhook(
		secret.as_bytes(),
		&headers.webhook_id,
		ts,
		"{\"tampered\":true}",
		&headers.webhook_signature
	));
}

#[tokio::test]
async fn opt_in_events_caller_scoped_sse_stream_and_auth() {
	let server = Server::builder()
		.collect_inventory(false)
		.auth(McpAuthMode::Bearer)
		.bearer_verifier(StaticTokenVerifier)
		.events_enabled(true)
		.build()
		.expect("events server");

	let router = server.router();
	let unauth = router
		.clone()
		.oneshot(
			Request::builder()
				.uri("/mcp/events")
				.body(Body::empty())
				.expect("req"),
		)
		.await
		.expect("resp");
	assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

	// Authenticated GET /mcp/events streams Alice's event and hides Bob's event.
	let mut sse_resp = router
		.oneshot(
			Request::builder()
				.uri("/mcp/events")
				.header("authorization", "Bearer tok-alice")
				.body(Body::empty())
				.expect("req"),
		)
		.await
		.expect("sse resp");
	assert_eq!(sse_resp.status(), StatusCode::OK);

	let _ = server.event_hub().publish(
		Some("bob".to_owned()),
		&TransactionCreated {
			id: "tx-bob-secret".to_owned(),
			amount_cents: -9999,
		},
	);
	let _ = server.event_hub().publish(
		Some("alice".to_owned()),
		&TransactionCreated {
			id: "tx-alice-visible".to_owned(),
			amount_cents: -450,
		},
	);

	let frame = tokio::time::timeout(Duration::from_secs(2), sse_resp.body_mut().frame())
		.await
		.expect("frame timeout")
		.expect("stream frame")
		.expect("ok frame");
	let bytes = frame.into_data().expect("data bytes");
	let text = String::from_utf8(bytes.to_vec()).expect("utf8");
	assert!(text.contains("event: budget.transaction.created"));
	assert!(text.contains("tx-alice-visible"));
	assert!(!text.contains("tx-bob-secret"));
}
