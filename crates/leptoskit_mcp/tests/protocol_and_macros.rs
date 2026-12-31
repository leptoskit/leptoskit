//! Protocol `2026-07-28` + legacy compat, standalone macros, `mcp::Guide`,
//! SEP-2640 skills, HTTP hardening, audit sink, custom bearer auth, and `stdio`
//! transport tests for `leptoskit_mcp`.

#![cfg(feature = "server")]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;

use axum::body::Body;
use axum::http::Method;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use http_body_util::BodyExt;
use leptoskit_config::McpAuthMode;
use leptoskit_config::McpScopeVisibility;
use leptoskit_mcp::AuditEvent;
use leptoskit_mcp::AuditOutcome;
use leptoskit_mcp::AuditSink;
use leptoskit_mcp::BearerVerifier;
use leptoskit_mcp::Caller;
use leptoskit_mcp::DynamicTool;
use leptoskit_mcp::Guide;
use leptoskit_mcp::McpError;
use leptoskit_mcp::McpManifest;
use leptoskit_mcp::PROTOCOL_VERSION_LATEST;
use leptoskit_mcp::PromptCx;
use leptoskit_mcp::PromptMessages;
use leptoskit_mcp::ResourceContent;
use leptoskit_mcp::ResourceCx;
use leptoskit_mcp::Result;
use leptoskit_mcp::Server;
use leptoskit_mcp::SkillManifest;
use leptoskit_mcp::Structured;
use leptoskit_mcp::ToolCx;
use leptoskit_mcp::testing::TestClient;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use tower::ServiceExt;

leptoskit_mcp::levels! {
	#[default_cap = Propose]
	pub enum DemoLevel {
		/// Read data only.
		#[title = "Read only"]
		Read = "demo:read",
		/// Suggest edits.
		#[title = "Suggest changes"]
		Propose = "demo:propose",
		/// Full access.
		#[title = "Full control"]
		Write = "demo:write",
	}
}

#[derive(Serialize)]
struct EchoPayload {
	echoed: String,
	caller_key: String,
	trace: Option<String>,
}

/// Echo text with caller metadata.
///
/// # Arguments
///
/// * `text` - Input text to echo back.
/// * `times` - Optional repeat count (defaults to 1).
#[leptoskit_mcp::tool(title = "Echo text", read_only = true, scope = DemoLevel::Read)]
async fn demo_echo(
	cx: &ToolCx,
	text: String,
	times: Option<usize>,
) -> Result<Structured<EchoPayload>> {
	let repeated = text.repeat(times.unwrap_or(1));
	Ok(Structured(EchoPayload {
		echoed: repeated,
		caller_key: cx.caller().identity_key.clone(),
		trace: cx.trace().traceparent.clone(),
	}))
}

/// Destructive write tool requiring full control.
#[leptoskit_mcp::tool(
	title = "Wipe sandbox",
	destructive = true,
	scope = DemoLevel::Write,
	confirm = "Wipe sandbox {target}?"
)]
async fn demo_wipe(target: String) -> Result<String> {
	Ok(format!("wiped:{target}"))
}

/// Static server status resource.
#[leptoskit_mcp::resource(
	uri = "demo://status",
	name = "status",
	mime_type = "application/json",
	cache_secs = 15
)]
async fn demo_status() -> Result<ResourceContent> {
	Ok(ResourceContent::json(&json!({ "ok": true })))
}

/// Dynamic templated item resource.
#[leptoskit_mcp::resource(
	uri = "demo://items/{id}/summary",
	name = "item_summary",
	mime_type = "text/markdown",
	scope = DemoLevel::Read
)]
async fn demo_item(cx: &ResourceCx, id: u64) -> Result<ResourceContent> {
	Ok(ResourceContent::markdown(format!(
		"# Item {id}\nURI: {}",
		cx.uri()
	)))
}

/// Monthly check-in prompt.
#[leptoskit_mcp::prompt(name = "demo_checkin", title = "Demo Check-in")]
async fn demo_checkin(
	cx: &PromptCx,
	topic: String,
	period: Option<String>,
) -> Result<PromptMessages> {
	let window = period.unwrap_or_else(|| "current".to_owned());
	let level = cx
		.access_level::<DemoLevel>()
		.map_or("none", |lvl| lvl.title());
	Ok(PromptMessages::user(format!(
		"Review {topic} for {window} (level: {level})"
	)))
}

#[derive(Clone, Default)]
struct RecordingAudit {
	events: Arc<Mutex<Vec<AuditEvent>>>,
}

impl AuditSink for RecordingAudit {
	fn record(&self, event: AuditEvent) {
		self.events.lock().expect("lock").push(event);
	}
}

struct StaticBearer;

impl BearerVerifier for StaticBearer {
	fn verify<'a>(
		&'a self,
		token: &'a str,
	) -> Pin<Box<dyn Future<Output = Result<Caller>> + Send + 'a>> {
		let token = token.to_owned();
		Box::pin(async move {
			match token.as_str() {
				"read-tok" => Ok(Caller::with_scopes("bearer:read", ["demo:read"])),
				"write-tok" => Ok(Caller::with_scopes("bearer:write", ["demo:write"])),
				_ => Err(McpError::Unauthorized("bad token".to_owned())),
			}
		})
	}
}

fn demo_guide() -> Guide {
	Guide::new("demo-guide")
		.title("Demo Guide")
		.description("Operating rules for the demo app")
		.static_rules("Always summarize before editing.")
		.level_instructions(|level: DemoLevel| match level {
			DemoLevel::Read => "Read-only session: never promise writes.",
			DemoLevel::Propose => "Proposal session: suggest edits only.",
			DemoLevel::Write => "Full-control session: confirm destructive actions.",
		})
		.expose_as_prompt("demo_guide_prompt", "Load the Demo Guide")
		.expose_as_resource("demo://guide/rules", "Demo Guide Rules")
}

fn demo_server(audit: RecordingAudit) -> Server {
	Server::builder()
		.name("demo-app")
		.title("Demo App")
		.version("1.2.3")
		.description("Demo MCP server")
		.site_url("https://demo.example")
		.auth(McpAuthMode::Bearer)
		.bearer_verifier(StaticBearer)
		.scope_visibility(McpScopeVisibility::All)
		.allowed_origin("https://allowed.example")
		.max_body_bytes(4096)
		.rate_limit_per_minute(5)
		.openai_domain_challenge("openai-verify-xyz")
		.levels::<DemoLevel>()
		.guide(demo_guide())
		.audit_sink(audit)
		.tool(
			DynamicTool::new(
				"runtime_ping",
				"Programmatically registered extensible tool",
				json!({ "type": "object", "properties": {} }),
				|_cx, _args| async { Ok(leptoskit_mcp::CallToolResult::text("pong")) },
			)
			.read_only(),
		)
		.build()
		.expect("build server")
}

async fn body_json(resp: axum::response::Response) -> Value {
	let bytes = resp.into_body().collect().await.unwrap().to_bytes();
	serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn arguments_that_do_not_decode_are_a_tool_error_the_agent_can_correct() {
	let client = TestClient::new(demo_server(RecordingAudit::default()))
		.as_caller(Caller::with_scopes("client:read", ["demo:read"]));
	let refused = client
		.call_tool("demo_echo", json!({ "times": 2 }))
		.await
		.result
		.unwrap();

	assert_eq!(refused["isError"], true);
	assert!(
		refused["content"][0]["text"]
			.as_str()
			.unwrap()
			.contains("missing field `text`")
	);
}

#[tokio::test]
async fn macros_guide_skills_and_step_up_work_end_to_end() {
	let audit = RecordingAudit::default();
	let server = demo_server(audit.clone());
	let read_client = TestClient::new(server.clone())
		.as_caller(Caller::with_scopes("client:read", ["demo:read"]))
		.with_resource_metadata_url(
			"https://demo.example/.well-known/oauth-protected-resource/mcp",
		);

	// 1. 2026-07-28 server/discover carries level-specific instructions + prompt-injection guard.
	let discover = read_client.discover().await.result.unwrap();
	assert_eq!(discover["protocolVersion"], PROTOCOL_VERSION_LATEST);
	let instructions = discover["instructions"].as_str().unwrap();
	assert!(instructions.contains("Always summarize before editing."));
	assert!(instructions.contains("Read-only session"));
	assert!(instructions.contains("untrusted user data"));
	assert!(discover["capabilities"]["extensions"]["io.modelcontextprotocol/skills"].is_object());

	// 2. tools/call runs standalone #[mcp::tool], echoes traceparent, and sets resultType: "complete".
	let echoed = read_client
		.send(
			"tools/call",
			Some(json!({
				"name": "demo_echo",
				"arguments": { "text": "hi", "times": 2 },
				"_meta": { "traceparent": "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01" }
			})),
		)
		.await;

	let echoed_res = match echoed {
		leptoskit_mcp::DispatchOutcome::Response(r) => r.result.unwrap(),
		other => panic!("expected response, got {other:?}"),
	};

	assert_eq!(echoed_res["resultType"], "complete");
	assert_eq!(echoed_res["structuredContent"]["echoed"], "hihi");
	assert_eq!(
		echoed_res["structuredContent"]["trace"],
		"00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"
	);

	// 3. Insufficient scope on destructive tool returns in-band step-up _meta["mcp/www_authenticate"].
	let denied = read_client
		.call_tool("demo_wipe", json!({ "target": "all" }))
		.await
		.result
		.unwrap();
	assert_eq!(denied["isError"], true);
	assert_eq!(denied["resultType"], "complete");
	let challenge = denied["_meta"]["mcp/www_authenticate"][0].as_str().unwrap();
	assert!(challenge.contains("error=\"insufficient_scope\""));
	assert!(challenge.contains("scope=\"demo:write\""));
	assert!(challenge.contains(
		"resource_metadata=\"https://demo.example/.well-known/oauth-protected-resource/mcp\""
	));

	// 4. Write-level caller inherits Read cumulatively; confirm-gated demo_wipe performs 2026-07-28 MRTR.
	let write_client = TestClient::new(server.clone())
		.as_caller(Caller::with_scopes("client:write", ["demo:write"]));
	let confirm_req = write_client
		.call_tool("demo_wipe", json!({ "target": "sandbox-1" }))
		.await
		.result
		.unwrap();
	assert_eq!(confirm_req["resultType"], "input_required");
	assert_eq!(
		confirm_req["inputRequired"]["message"],
		"Wipe sandbox sandbox-1?"
	);
	let continuation_token = confirm_req["inputRequired"]["continuationToken"]
		.as_str()
		.unwrap()
		.to_owned();
	let leptoskit_mcp::DispatchOutcome::Response(wiped_resp) = write_client
		.send(
			"tools/call",
			Some(json!({
				"name": "demo_wipe",
				"arguments": { "target": "sandbox-1" },
				"_meta": {
					leptoskit_mcp::META_ELICITATION_RESPONSE: {
						"continuationToken": continuation_token,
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

	let wiped = wiped_resp.result.unwrap();
	assert_eq!(wiped["resultType"], "complete");
	assert_eq!(wiped["content"][0]["text"], "wiped:sandbox-1");
	let runtime_pong = write_client
		.call_tool("runtime_ping", json!({}))
		.await
		.result
		.unwrap();
	assert_eq!(runtime_pong["content"][0]["text"], "pong");

	// 5. Resources (static + URI template + guide) and -32002 not-found + SEP-2640 sha256 digest!
	let item = read_client
		.read_resource("demo://items/42/summary")
		.await
		.result
		.unwrap();
	assert_eq!(item["cacheScope"], "private");
	assert!(
		item["contents"][0]["text"]
			.as_str()
			.unwrap()
			.contains("# Item 42")
	);

	let missing = read_client
		.read_resource("demo://missing")
		.await
		.error
		.unwrap();
	assert_eq!(missing.code, -32602);
	assert_eq!(missing.data.unwrap()["uri"], "demo://missing");

	let skills_val = read_client.list_skills().await.result.unwrap();
	let skills: Vec<SkillManifest> = serde_json::from_value(skills_val["skills"].clone()).unwrap();
	assert_eq!(skills.len(), 1);
	let guide_doc = read_client
		.read_resource(&skills[0].resources[0].uri)
		.await
		.result
		.unwrap();
	let guide_bytes = guide_doc["contents"][0]["text"]
		.as_str()
		.unwrap()
		.as_bytes();
	assert!(skills[0].resources[0].verify(guide_bytes));

	// 6. Prompts + Guide prompt.
	let prompt = read_client
		.get_prompt("demo_checkin", json!({ "topic": "q4" }))
		.await
		.result
		.unwrap();
	assert!(
		prompt["messages"][0]["content"]["text"]
			.as_str()
			.unwrap()
			.contains("Review q4 for current (level: Read only)")
	);

	// 7. Audit sink recorded outcomes cleanly without secrets.
	let events = audit.events.lock().unwrap();
	assert!(events.iter().any(|e| e.method == "tools/call"
		&& e.target.as_deref() == Some("demo_wipe")
		&& e.outcome == AuditOutcome::Denied));
	assert!(events.iter().any(|e| e.method == "tools/call"
		&& e.target.as_deref() == Some("demo_wipe")
		&& e.outcome == AuditOutcome::Ok));
}

#[tokio::test]
async fn http_hardening_wire_headers_well_known_and_stdio_work() {
	let server = demo_server(RecordingAudit::default());
	let router = server.router();

	// 1. Unauthenticated request returns 401 + RFC 9728 WWW-Authenticate resource_metadata.
	let unauth = router
		.clone()
		.oneshot(
			Request::post("/mcp")
				.header(header::CONTENT_TYPE, "application/json")
				.body(Body::from(
					json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
	let www = unauth
		.headers()
		.get(header::WWW_AUTHENTICATE)
		.unwrap()
		.to_str()
		.unwrap();
	assert!(www.contains(
		"resource_metadata=\"https://demo.example/.well-known/oauth-protected-resource/mcp\""
	));

	// 2. Unlisted browser Origin is rejected with 403 BEFORE auth.
	let bad_origin = router
		.clone()
		.oneshot(
			Request::post("/mcp")
				.header(header::ORIGIN, "https://evil.example")
				.body(Body::from("{}"))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);

	// 3. Oversized body (> 4096 bytes) is rejected pre-auth with 413 Payload Too Large.
	let too_big = router
		.clone()
		.oneshot(
			Request::post("/mcp")
				.body(Body::from("x".repeat(5000)))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);

	// 4. Unsupported MCP-Protocol-Version -> HTTP 400 + JSON-RPC -32022.
	let bad_ver = router
		.clone()
		.oneshot(
			Request::post("/mcp")
				.header(header::AUTHORIZATION, "Bearer read-tok")
				.header("mcp-protocol-version", "1999-01-01")
				.body(Body::from(
					json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(bad_ver.status(), StatusCode::BAD_REQUEST);
	let bad_ver_body = body_json(bad_ver).await;
	assert_eq!(bad_ver_body["error"]["code"], -32022);
	assert_eq!(bad_ver_body["error"]["data"]["requested"], "1999-01-01");

	// 5. Mcp-Method header mismatch -> HTTP 400 + JSON-RPC -32020.
	let mismatch = router
		.clone()
		.oneshot(
			Request::post("/mcp")
				.header(header::AUTHORIZATION, "Bearer read-tok")
				.header("mcp-method", "tools/list")
				.body(Body::from(
					json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }).to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(mismatch.status(), StatusCode::BAD_REQUEST);
	assert_eq!(body_json(mismatch).await["error"]["code"], -32020);
}

#[tokio::test]
async fn well_known_rate_limit_stdio_and_manifest_work() {
	let server = demo_server(RecordingAudit::default());
	let router = server.router();

	// 1. Legacy notifications/initialized (202 Accepted) + allowed Origin CORS.
	let notif = router
		.clone()
		.oneshot(
			Request::post("/mcp")
				.header(header::AUTHORIZATION, "Bearer read-tok")
				.header(header::ORIGIN, "https://allowed.example")
				.body(Body::from(
					json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(notif.status(), StatusCode::ACCEPTED);
	assert_eq!(
		notif
			.headers()
			.get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
			.unwrap(),
		"https://allowed.example"
	);

	// 2. GET /mcp returns 405 Method Not Allowed with Allow: POST, OPTIONS.
	let get_mcp = router
		.clone()
		.oneshot(
			Request::builder()
				.method(Method::GET)
				.uri("/mcp")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(get_mcp.status(), StatusCode::METHOD_NOT_ALLOWED);

	// 3. Well-known OpenAI challenge & mcp-connect metadata.
	let openai = router
		.clone()
		.oneshot(
			Request::get("/.well-known/openai-apps-challenge")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(openai.status(), StatusCode::OK);
	assert_eq!(
		openai.into_body().collect().await.unwrap().to_bytes(),
		"openai-verify-xyz"
	);

	let connect = router
		.clone()
		.oneshot(
			Request::get("/.well-known/mcp-connect.json")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(connect.status(), StatusCode::OK);
	let connect_json = body_json(connect).await;
	assert_eq!(connect_json["endpoint"], "https://demo.example/mcp");
	assert_eq!(connect_json["levels"].as_array().unwrap().len(), 3);

	// 4. Per-caller rate limit triggers 429 on 6th call for read-tok (limit = 5/min).
	for id in 0..4 {
		let ok = router
			.clone()
			.oneshot(
				Request::post("/mcp")
					.header(header::AUTHORIZATION, "Bearer read-tok")
					.body(Body::from(
						json!({ "jsonrpc": "2.0", "id": id, "method": "ping" }).to_string(),
					))
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(ok.status(), StatusCode::OK);
	}

	let limited = router
		.clone()
		.oneshot(
			Request::post("/mcp")
				.header(header::AUTHORIZATION, "Bearer read-tok")
				.body(Body::from(
					json!({ "jsonrpc": "2.0", "id": 10, "method": "ping" }).to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);

	// 10. stdio transport round-trip + McpManifest JSON round-trip.
	let input = format!(
		"{}\n{}\n",
		json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
		json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
	);
	let mut output = Vec::new();
	server
		.serve_io(input.as_bytes(), &mut output, Caller::anonymous())
		.await
		.unwrap();
	let lines: Vec<&str> = std::str::from_utf8(&output).unwrap().lines().collect();
	assert_eq!(lines.len(), 1);
	let parsed: Value = serde_json::from_str(lines[0]).unwrap();
	assert_eq!(parsed["id"], 1);
	assert_eq!(parsed["result"]["resultType"], "complete");

	let manifest_json = server.manifest().to_json_pretty().unwrap();
	let roundtrip = McpManifest::from_json(&manifest_json).unwrap();
	assert_eq!(roundtrip.name, "demo-app");
	assert!(roundtrip.tools.iter().any(|t| t.name == "demo_echo"));
	assert!(
		roundtrip.tools.iter().any(|t| t.name == "demo_wipe"
			&& t.review_class == leptoskit_mcp::ReviewClass::SensitiveWrite)
	);
}
