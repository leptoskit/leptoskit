//! `2026-07-28` result shape: `resultType`, `_meta` server identity,
//! `server/discover` fields, cache lifetimes and the resource-not-found code.

#![cfg(feature = "server")]

use leptoskit_mcp::DynamicResource;
use leptoskit_mcp::ResourceContent;
use leptoskit_mcp::Server;
use leptoskit_mcp::testing::TestClient;
use serde_json::Value;

const SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

fn server() -> Server {
	Server::builder()
		.name("conformance")
		.version("1.2.3")
		.instructions("Read the note first.")
		.resource(DynamicResource::new(
			"demo://note",
			"note",
			"A short note.",
			|_cx, _params| async { Ok(ResourceContent::markdown("hello")) },
		))
		.build()
		.expect("server builds")
}

fn result(response: leptoskit_mcp::JsonRpcResponse) -> Value {
	assert!(response.error.is_none(), "unexpected error: {response:?}");
	response.result.expect("result")
}

#[tokio::test]
async fn discover_names_versions_and_server_in_meta() {
	let client = TestClient::new(server());
	let discover = result(client.discover().await);

	assert_eq!(discover["resultType"], "complete");
	let versions = discover["supportedVersions"]
		.as_array()
		.expect("supportedVersions");
	assert!(versions.iter().any(|v| v == "2026-07-28"));
	assert!(discover["capabilities"].is_object());
	assert_eq!(discover["instructions"], "Read the note first.");
	assert_eq!(discover["_meta"][SERVER_INFO]["name"], "conformance");
	assert_eq!(discover["_meta"][SERVER_INFO]["version"], "1.2.3");
	assert!(discover["ttlMs"].is_u64());

	assert_eq!(discover["cacheScope"], "public");
	assert!(discover.get("serverInfo").is_none());
}

#[tokio::test]
async fn every_result_carries_result_type_and_server_info() {
	let client = TestClient::new(server());
	for response in [
		client.list_tools().await,
		client.list_resources().await,
		client.list_prompts().await,
		client.read_resource("demo://note").await,
	] {
		let body = result(response);
		assert_eq!(body["resultType"], "complete", "{body}");
		assert_eq!(body["_meta"][SERVER_INFO]["name"], "conformance", "{body}");
		assert!(body["ttlMs"].is_u64(), "{body}");
		assert!(body["cacheScope"].is_string(), "{body}");
	}
}

#[tokio::test]
async fn legacy_results_keep_their_old_shape() {
	let client = TestClient::new(server()).with_protocol_version("2025-06-18");
	let init = result(client.initialize("2025-06-18").await);
	assert_eq!(init["serverInfo"]["name"], "conformance");
	assert!(init.get("resultType").is_none());

	let tools = result(client.list_tools().await);
	assert!(tools.get("resultType").is_none());
	assert!(tools.get("ttlMs").is_none());
}

#[tokio::test]
async fn unknown_resource_is_invalid_params_from_2026() {
	let current = TestClient::new(server());
	let error = current
		.read_resource("demo://missing")
		.await
		.error
		.expect("error");
	assert_eq!(error.code, -32602);
	assert_eq!(error.data.expect("data")["uri"], "demo://missing");

	let legacy = TestClient::new(server()).with_protocol_version("2025-06-18");
	let error = legacy
		.read_resource("demo://missing")
		.await
		.error
		.expect("error");
	assert_eq!(error.code, -32002);
}
