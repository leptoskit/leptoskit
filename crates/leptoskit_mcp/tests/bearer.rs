//! `auth = "bearer"` against an external authorization server: caller
//! extensions reach handlers, refused tokens get `invalid_token`, an
//! unreachable verifier answers `503`, and the resource metadata URL can point
//! at another service.

#![cfg(feature = "server")]

use std::future::Future;
use std::pin::Pin;

use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use http_body_util::BodyExt;
use leptoskit_config::McpAuthMode;
use leptoskit_mcp::BearerVerifier;
use leptoskit_mcp::CallToolResult;
use leptoskit_mcp::Caller;
use leptoskit_mcp::DynamicTool;
use leptoskit_mcp::McpError;
use leptoskit_mcp::Result;
use leptoskit_mcp::Server;
use serde_json::Value;
use serde_json::json;
use tower::ServiceExt;

/// The upstream credential a tool forwards to the service that owns the data.
#[derive(Clone)]
struct Upstream(String);

struct ExternalVerifier;

impl BearerVerifier for ExternalVerifier {
	fn verify<'a>(
		&'a self,
		token: &'a str,
	) -> Pin<Box<dyn Future<Output = Result<Caller>> + Send + 'a>> {
		Box::pin(async move {
			match token {
				"good" => Ok(Caller::with_scopes("grant:1", ["demo:read"])
					.with_extension(Upstream(token.to_owned()))),
				"outage" => Err(McpError::internal("authorization server unreachable")),
				_ => Err(McpError::Unauthorized("refused".to_owned())),
			}
		})
	}
}

fn server() -> Server {
	Server::builder()
		.name("bearer-demo")
		.site_url("https://mcp.example")
		.resource_metadata_url("https://auth.example/.well-known/oauth-protected-resource/mcp")
		.auth(McpAuthMode::Bearer)
		.bearer_verifier(ExternalVerifier)
		.tool(
			DynamicTool::new(
				"whoami",
				"Says which upstream credential the call carries.",
				json!({ "type": "object", "properties": {} }),
				|cx, _args| async move {
					let upstream = cx
						.caller()
						.extension::<Upstream>()
						.map(|upstream| upstream.0.clone())
						.unwrap_or_default();
					Ok(CallToolResult::text(upstream))
				},
			)
			.read_only(),
		)
		.build()
		.expect("build server")
}

fn call(token: Option<&str>) -> Request<Body> {
	let mut request = Request::post("/mcp").header(header::CONTENT_TYPE, "application/json");
	if let Some(token) = token {
		request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
	}
	request
		.body(Body::from(
			json!({
				"jsonrpc": "2.0",
				"id": 1,
				"method": "tools/call",
				"params": { "name": "whoami", "arguments": {} }
			})
			.to_string(),
		))
		.unwrap()
}

async fn body_json(response: axum::response::Response) -> Value {
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn extensions_reach_tools() {
	let response = server().router().oneshot(call(Some("good"))).await.unwrap();
	assert_eq!(response.status(), StatusCode::OK);
	let body = body_json(response).await;
	assert_eq!(body["result"]["content"][0]["text"], "good");
}

#[tokio::test]
async fn extensions_stay_out_of_debug_and_equality() {
	let plain = Caller::with_scopes("grant:1", ["demo:read"]);
	let extended = plain
		.clone()
		.with_extension(Upstream("secret-token".to_owned()));
	assert_eq!(plain, extended);
	let debug = format!("{extended:?}");
	assert!(!debug.contains("secret-token"));
	assert!(debug.contains("CallerExtensions(1 values)"));
}

#[tokio::test]
async fn missing_token_gets_a_plain_challenge() {
	let response = server().router().oneshot(call(None)).await.unwrap();
	assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
	let challenge = response.headers()[header::WWW_AUTHENTICATE]
		.to_str()
		.unwrap();
	assert_eq!(
		challenge,
		"Bearer resource_metadata=\"https://auth.example/.well-known/oauth-protected-resource/mcp\""
	);
}

#[tokio::test]
async fn refused_token_gets_invalid_token() {
	let response = server()
		.router()
		.oneshot(call(Some("stolen")))
		.await
		.unwrap();
	assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
	let challenge = response.headers()[header::WWW_AUTHENTICATE]
		.to_str()
		.unwrap();
	assert!(challenge.starts_with("Bearer error=\"invalid_token\""));
	assert!(challenge.contains("https://auth.example/"));
}

#[tokio::test]
async fn verifier_outage_is_retryable() {
	let response = server()
		.router()
		.oneshot(call(Some("outage")))
		.await
		.unwrap();
	assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
	assert_eq!(response.headers()[header::RETRY_AFTER], "5");
	assert!(response.headers().get(header::WWW_AUTHENTICATE).is_none());
}
