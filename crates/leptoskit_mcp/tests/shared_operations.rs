//! Shared RPC operations are authorized independently of how clients discover them.
#![cfg(feature = "sqlite")]

use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use leptoskit_auth::Auth;
use leptoskit_auth::Delegation;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::RequestInfo;
use leptoskit_config::McpExpose;
use leptoskit_mcp::Caller;
use leptoskit_mcp::DispatchOutcome;
use leptoskit_mcp::META_ELICITATION_RESPONSE;
use leptoskit_mcp::Server;
use leptoskit_mcp::testing::TestClient;
use leptoskit_rpc as rpc;
use leptoskit_rpc::Identify;
use leptoskit_rpc::server::Via;
use leptoskit_rpc::spec;
use serde_json::json;
use tower::ServiceExt;

static DELETIONS: AtomicUsize = AtomicUsize::new(0);

/// List the caller's notes.
#[rpc::api(
	agent,
	group = "notes",
	verb = "list",
	scope = "notes:read",
	scope = "team"
)]
#[rpc::query]
pub async fn list_notes() -> rpc::Result<String> {
	Ok("notes".to_owned())
}

/// Create a note.
#[rpc::api(agent, mcp = false, scope = "notes:write")]
#[rpc::mutation]
pub async fn create_note(_cx: &rpc::MutationCx) -> rpc::Result<()> {
	Ok(())
}

/// Get the note count.
#[leptoskit_mcp::tool(name = "count", title = "Note count")]
#[rpc::api(agent, cli = false, scope = "notes:read")]
#[rpc::query]
pub async fn count_notes() -> rpc::Result<u32> {
	Ok(1)
}

/// Delete a note.
#[rpc::api(agent, destructive, confirm = "Delete {id}?", scope = "notes:write")]
#[rpc::action]
pub async fn delete_note(_cx: &rpc::ActionCx, id: u32) -> rpc::Result<u32> {
	DELETIONS.fetch_add(1, Ordering::SeqCst);
	Ok(id)
}

/// Remove a note from the archive.
#[rpc::api(
	agent,
	cli = true,
	mcp = false,
	destructive,
	confirm = "Remove this note?",
	scope = "notes:write"
)]
#[rpc::action]
pub async fn remove_note(_cx: &rpc::ActionCx, id: u32) -> rpc::Result<u32> {
	Ok(id)
}

#[test]
fn selection_and_registry_share_defaults_and_respect_exclusions() {
	let spec = spec::collect(&spec::SpecOptions::new("Notes", "1")).unwrap();
	let commands = spec.app_cli_operations().unwrap();
	assert_eq!(commands.len(), 3);
	assert_eq!(commands[2].agent.verb, "remove-note");
	assert_eq!(commands[2].agent.effect, spec::AgentEffect::Destructive);
	assert!(!commands[2].agent.mcp);
	assert_eq!(commands[0].agent.verb, "create-note");
	assert_eq!(commands[0].agent.effect, spec::AgentEffect::Write);

	assert_eq!(commands[1].agent.group.as_deref(), Some("notes"));
	assert_eq!(commands[1].agent.verb, "list");
	let manifest = Server::builder().build().unwrap().manifest();
	let names: Vec<_> = manifest.tools.iter().map(|t| t.name.as_str()).collect();
	assert_eq!(names, ["count", "delete_note", "list_notes"]);
	assert_eq!(manifest.tools[1].annotations.destructive_hint, Some(true));
	assert_eq!(manifest.tools[1].confirm.as_deref(), Some("Delete {id}?"));
	assert_eq!(manifest.tools[2].annotations.read_only_hint, Some(true));
	assert_eq!(manifest.tools[2].description, commands[1].function.docs);
	assert_eq!(manifest.tools[2].scopes, commands[1].function.scopes);
	let public = Server::builder()
		.expose(McpExpose::Public)
		.exclude("list_notes")
		.exclude("count_notes")
		.build()
		.unwrap()
		.manifest();
	assert_eq!(public.tools.len(), 1);
	assert_eq!(public.tools[0].name, "delete_note");
}

#[tokio::test]
async fn http_requires_trusted_grants_and_cannot_self_confirm() {
	let db = leptoskit_db::testing::sqlite().await;
	let auth = Auth::builder(&db, Keys::single("test", [9; 32]))
		.origin("https://notes.example")
		.mailer(Mailbox::new())
		.build()
		.unwrap();
	let server = rpc::server::Server::new(db).identify(auth.clone());
	let router = server.router::<()>().layer(auth.layer());
	for (path, scopes, expected) in [
		("/rpc/list_notes", vec!["notes:read"], StatusCode::FORBIDDEN),
		("/api/list_notes", vec!["team"], StatusCode::FORBIDDEN),
		(
			"/rpc/list_notes",
			vec!["team", "notes:read"],
			StatusCode::OK,
		),
		(
			"/rpc/delete_note",
			vec!["notes:write"],
			StatusCode::FORBIDDEN,
		),
	] {
		let request = Request::post(path)
			.header("content-type", "application/json")
			.header("x-confirmed", "true")
			.header("x-scopes", "team notes:read")
			.extension(Delegation {
				signed_in: None,
				client_id: "test".to_owned(),
				grant_id: None,
				scopes: scopes.into_iter().map(str::to_owned).collect(),
			})
			.body(Body::from(r#"{"id":1,"confirmed":true}"#))
			.unwrap();
		assert_eq!(
			router.clone().oneshot(request).await.unwrap().status(),
			expected,
			"{path}"
		);
	}
	let identity = rpc::Identity::anonymous().with_agent_scopes(vec!["notes:write".to_owned()]);
	let result = server
		.dispatch_json_with_identity(
			identity,
			None,
			"delete_note",
			json!({"id":1}),
			None,
			Via::Mcp,
		)
		.await;
	assert!(matches!(result, Err(rpc::Error::Forbidden(_))));
}

#[tokio::test]
async fn mcp_requires_every_scope_and_verified_approval_before_execution() {
	let rpc = rpc::server::Server::new(leptoskit_db::testing::sqlite().await);
	let server = Server::from_rpc(&rpc).build().unwrap();
	let reader =
		TestClient::new(server.clone()).as_caller(Caller::with_scopes("r", ["notes:read"]));
	let denied = reader.call_tool("list_notes", json!({})).await;
	assert_eq!(denied.result.unwrap()["isError"], true);
	let caller = Caller::with_scopes("writer", ["team", "notes:read", "notes:write"]);
	let client = TestClient::new(server.clone()).as_caller(caller.clone());

	let ok = client.call_tool("list_notes", json!({})).await;
	assert_eq!(ok.result.unwrap()["structuredContent"]["result"], "notes");
	let legacy = TestClient::new(server)
		.as_caller(caller)
		.with_protocol_version("2025-11-25");
	assert!(
		legacy
			.call_tool("delete_note", json!({"id":1}))
			.await
			.error
			.is_some()
	);
	let prompt = client
		.call_tool("delete_note", json!({"id":1}))
		.await
		.result
		.unwrap();
	assert_eq!(prompt["resultType"], "input_required");
	assert_eq!(prompt["inputRequired"]["message"], "Delete 1?");
	let respond = |id: u32| {
		json!({
			"name":"delete_note", "arguments":{"id":id},
			"_meta":{META_ELICITATION_RESPONSE:{
				"continuationToken":prompt["inputRequired"]["continuationToken"],
				"action":"accept","content":{"confirmed":true}
			}}
		})
	};

	assert!(
		matches!(client.send("tools/call",Some(respond(2))).await, DispatchOutcome::Response(r) if r.error.is_some())
	);
	assert_eq!(DELETIONS.load(Ordering::SeqCst), 0);
	let DispatchOutcome::Response(response) = client.send("tools/call", Some(respond(1))).await
	else {
		panic!("expected response")
	};
	assert_eq!(response.result.unwrap()["resultType"], "complete");
	assert_eq!(DELETIONS.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn app_sessions_keep_direct_access_without_granting_mcp_or_confirmation_authority() {
	let db = leptoskit_db::testing::sqlite().await;
	let mailbox = Mailbox::new();
	let auth = Auth::builder(&db, Keys::single("test", [9; 32]))
		.origin("https://notes.example")
		.mailer(mailbox.clone())
		.build()
		.unwrap();
	let email = "ada@example.com";
	let info = RequestInfo::default();
	auth.send_email_code(email, &info).await.unwrap();
	let mail = mailbox.latest_to(email).unwrap();
	let code = mail.subject.split_whitespace().next_back().unwrap();

	let signed = auth
		.verify_email_code(email, code, &info)
		.await
		.unwrap()
		.signed_in()
		.unwrap();
	let cookie = format!("__Host-session={}", signed.token.expose());
	let (parts, ()) = Request::post("/rpc/list_notes")
		.header("cookie", &cookie)
		.body(())
		.unwrap()
		.into_parts();
	let identity = auth.identify(&parts).await.unwrap();
	assert!(!identity.has_agent_scopes(&["team", "notes:read"]));
	assert_eq!(
		rpc::server::call_as(&db, identity.clone(), None, ListNotes {})
			.await
			.unwrap(),
		"notes"
	);
	assert!(
		rpc::server::call_as(&db, identity.clone(), None, DeleteNote { id: 1 })
			.await
			.is_err()
	);
	for untrusted in [
		rpc::Identity::anonymous(),
		rpc::Identity::anonymous().with_caller("service:notes"),
		identity.clone().with_agent_scopes(vec!["team".into()]),
	] {
		assert!(matches!(
			rpc::server::call_as(&db, untrusted, None, ListNotes {}).await,
			Err(rpc::Error::Forbidden(_))
		));
	}

	let server = rpc::server::Server::new(db).identify(auth.clone());
	assert!(
		server
			.dispatch_json_with_identity(identity, None, "list_notes", json!({}), None, Via::Mcp)
			.await
			.is_err()
	);
	let router = server.router::<()>().layer(auth.layer());
	// A delegation stays scoped even when the request also carries a valid
	// cookie. CLI opt-in alone cannot enable approval without a verifier.
	for (name, scope) in [("list_notes", "notes:read"), ("remove_note", "notes:write")] {
		let request = Request::post(format!("/rpc/{name}"))
			.header("cookie", &cookie)
			.header("content-type", "application/json")
			.extension(Delegation {
				signed_in: Some(signed.signed_in()),
				client_id: "pat".into(),
				grant_id: Some("pat:one".into()),
				scopes: vec![scope.into()],
			})
			.body(Body::from(r#"{"id":1}"#))
			.unwrap();
		assert_eq!(
			router.clone().oneshot(request).await.unwrap().status(),
			StatusCode::FORBIDDEN
		);
	}

	for (cookie, expected) in [("", StatusCode::FORBIDDEN), (&cookie, StatusCode::OK)] {
		let request = Request::post("/rpc/list_notes")
			.header("origin", "https://notes.example")
			.header("cookie", cookie)
			.header("x-first-party", "true")
			.header("x-scopes", "team notes:read")
			.body(Body::from("{}"))
			.unwrap();
		assert_eq!(
			router.clone().oneshot(request).await.unwrap().status(),
			expected
		);
	}
}
