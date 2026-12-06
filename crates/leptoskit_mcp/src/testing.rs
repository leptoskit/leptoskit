//! In-process `TestClient` for testing MCP servers cleanly without sockets.

use std::sync::atomic::AtomicI64;
use std::sync::atomic::Ordering;

use serde_json::Value;
use serde_json::json;

use crate::auth::Caller;
use crate::dispatch::DispatchOutcome;
use crate::dispatch::RequestMeta;
use crate::protocol::JsonRpcRequest;
use crate::protocol::JsonRpcResponse;
use crate::protocol::PROTOCOL_VERSION_LATEST;
use crate::protocol::RequestId;
use crate::server::Server;

/// Ergonomic test harness wrapping an MCP [`Server`].
pub struct TestClient {
	server: Server,
	caller: Caller,
	protocol_version: String,
	resource_metadata_url: Option<String>,
	next_id: AtomicI64,
}

impl TestClient {
	/// Creates a [`TestClient`] targeting `server` as an anonymous caller.
	#[must_use]
	pub fn new(server: Server) -> Self {
		Self {
			server,
			caller: Caller::anonymous(),
			protocol_version: PROTOCOL_VERSION_LATEST.to_owned(),
			resource_metadata_url: None,
			next_id: AtomicI64::new(1),
		}
	}

	/// Sets the caller identity for subsequent requests.
	#[must_use]
	pub fn as_caller(mut self, caller: Caller) -> Self {
		self.caller = caller;
		self
	}

	/// Sets the `MCP-Protocol-Version` header sent on requests.
	#[must_use]
	pub fn with_protocol_version(mut self, version: impl Into<String>) -> Self {
		self.protocol_version = version.into();
		self
	}

	/// Sets the RFC 9728 `resource_metadata` URL used for step-up challenges.
	#[must_use]
	pub fn with_resource_metadata_url(mut self, url: impl Into<String>) -> Self {
		self.resource_metadata_url = Some(url.into());
		self
	}

	/// Sends a JSON-RPC request and returns its [`DispatchOutcome`].
	pub async fn send(&self, method: &str, params: Option<Value>) -> DispatchOutcome {
		let id = self.next_id.fetch_add(1, Ordering::Relaxed);
		let request = JsonRpcRequest {
			jsonrpc: "2.0".to_owned(),
			id: Some(RequestId::Number(id)),
			method: method.to_owned(),
			params,
		};
		let meta = RequestMeta {
			protocol_version: Some(self.protocol_version.clone()),
			mcp_method: Some(method.to_owned()),
			mcp_name: None,
			resource_metadata_url: self.resource_metadata_url.clone(),
		};
		self.server
			.dispatch_request(request, &self.caller, &meta)
			.await
	}

	/// Calls `server/discover` (`2026-07-28`).
	pub async fn discover(&self) -> JsonRpcResponse {
		unwrap_response(self.send("server/discover", None).await)
	}

	/// Calls `initialize` (stateless legacy compatibility).
	pub async fn initialize(&self, client_version: &str) -> JsonRpcResponse {
		unwrap_response(
			self.send(
				"initialize",
				Some(json!({
					"protocolVersion": client_version,
					"capabilities": {},
					"clientInfo": { "name": "test-client", "version": "1.0" }
				})),
			)
			.await,
		)
	}

	/// Calls `tools/list`.
	pub async fn list_tools(&self) -> JsonRpcResponse {
		unwrap_response(self.send("tools/list", None).await)
	}

	/// Calls `tools/call` for `name` with JSON `arguments`.
	pub async fn call_tool(&self, name: &str, arguments: Value) -> JsonRpcResponse {
		unwrap_response(
			self.send(
				"tools/call",
				Some(json!({ "name": name, "arguments": arguments })),
			)
			.await,
		)
	}

	/// Calls `resources/list`.
	pub async fn list_resources(&self) -> JsonRpcResponse {
		unwrap_response(self.send("resources/list", None).await)
	}

	/// Calls `resources/read` for `uri`.
	pub async fn read_resource(&self, uri: &str) -> JsonRpcResponse {
		unwrap_response(
			self.send("resources/read", Some(json!({ "uri": uri })))
				.await,
		)
	}

	/// Calls `prompts/list`.
	pub async fn list_prompts(&self) -> JsonRpcResponse {
		unwrap_response(self.send("prompts/list", None).await)
	}

	/// Calls `prompts/get` for `name` with optional string arguments.
	pub async fn get_prompt(&self, name: &str, arguments: Value) -> JsonRpcResponse {
		unwrap_response(
			self.send(
				"prompts/get",
				Some(json!({ "name": name, "arguments": arguments })),
			)
			.await,
		)
	}

	/// Calls `skills/list` (SEP-2640).
	pub async fn list_skills(&self) -> JsonRpcResponse {
		unwrap_response(self.send("skills/list", None).await)
	}
}

fn unwrap_response(outcome: DispatchOutcome) -> JsonRpcResponse {
	match outcome {
		DispatchOutcome::Response(resp) | DispatchOutcome::BadRequest(resp) => resp,
		DispatchOutcome::Accepted => panic!("expected JSON-RPC response, got Accepted"),
	}
}
