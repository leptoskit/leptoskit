//! Owned Model Context Protocol (`2026-07-28` + stateless legacy compatibility)
//! wire types, aligned with `modelcontextprotocol/rust-sdk` (`rmcp-v3.12.1`).
//!
//! See `docs/agents/mcp-spec-tracking.md` for the upstream parity checklist.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Map;
use serde_json::Value;
use sha2::Digest;
use sha2::Sha256;

/// Latest MCP specification version implemented by this crate.
pub const PROTOCOL_VERSION_LATEST: &str = "2026-07-28";

/// All MCP protocol versions accepted on `/mcp` and `stdio`.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &[
	PROTOCOL_VERSION_LATEST,
	"2025-11-25",
	"2025-06-18",
	"2025-03-26",
	"2024-11-05",
];

/// Extension ID for MCP Skills (SEP-2640).
pub const SKILLS_EXTENSION_ID: &str = "io.modelcontextprotocol/skills";

/// Extension ID for MCP Apps (SEP-1865).
pub const UI_EXTENSION_ID: &str = "io.modelcontextprotocol/ui";

/// Extension ID for MCP Tasks (SEP-2663).
pub const TASKS_EXTENSION_ID: &str = "io.modelcontextprotocol/tasks";

/// `_meta` key carrying the negotiated protocol version in `2026-07-28`.
pub const META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";

/// `_meta` key carrying RFC 9728 in-band step-up challenges on tool errors.
pub const META_WWW_AUTHENTICATE: &str = "mcp/www_authenticate";

/// Standard JSON-RPC 2.0 parse error.
pub const PARSE_ERROR: i32 = -32700;
/// Standard JSON-RPC 2.0 invalid request.
pub const INVALID_REQUEST: i32 = -32600;
/// Standard JSON-RPC 2.0 method not found.
pub const METHOD_NOT_FOUND: i32 = -32601;
/// Standard JSON-RPC 2.0 invalid params.
pub const INVALID_PARAMS: i32 = -32602;
/// Standard JSON-RPC 2.0 internal error.
pub const INTERNAL_ERROR: i32 = -32603;
/// MCP unauthorized error.
pub const UNAUTHORIZED: i32 = -32001;
/// MCP resource not found error (`data: { "uri": "..." }`) before `2026-07-28`;
/// from `2026-07-28` the dispatcher reports it as [`INVALID_PARAMS`].
pub const RESOURCE_NOT_FOUND: i32 = -32002;
/// MCP `2026-07-28` HTTP header vs JSON-RPC body mismatch.
pub const HEADER_MISMATCH: i32 = -32020;
/// MCP `2026-07-28` unsupported protocol version.
pub const UNSUPPORTED_PROTOCOL_VERSION: i32 = -32022;

/// Returns `true` when `version` is one of [`SUPPORTED_PROTOCOL_VERSIONS`].
#[must_use]
pub fn is_supported_protocol_version(version: &str) -> bool {
	SUPPORTED_PROTOCOL_VERSIONS.contains(&version)
}

/// Returns `true` when `version` uses the stateless `2026-07-28` wire semantics
/// (`resultType: "complete"`, `server/discover`, header validation).
#[must_use]
pub fn is_stateless_v2026(version: &str) -> bool {
	version >= PROTOCOL_VERSION_LATEST
}

/// JSON-RPC 2.0 request ID.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
	/// Numeric request identifier.
	Number(i64),
	/// String request identifier.
	String(String),
}

/// Inbound JSON-RPC 2.0 request or notification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcRequest {
	/// Must be `"2.0"`.
	pub jsonrpc: String,
	/// Absent for notifications (which expect no JSON-RPC response body).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub id: Option<RequestId>,
	/// JSON-RPC method name (e.g. `"tools/call"`, `"server/discover"`).
	pub method: String,
	/// Optional parameters object.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub params: Option<Value>,
}

/// Outbound JSON-RPC 2.0 response envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcResponse {
	/// Always `"2.0"`.
	pub jsonrpc: String,
	/// Echoed request ID, or `Value::Null` for parse/envelope errors.
	pub id: Value,
	/// Present on success.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub result: Option<Value>,
	/// Present on failure.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
	/// Builds a JSON-RPC success response.
	#[must_use]
	pub fn ok(id: &RequestId, result: Value) -> Self {
		Self {
			jsonrpc: "2.0".to_owned(),
			id: serde_json::to_value(id).unwrap_or(Value::Null),
			result: Some(result),
			error: None,
		}
	}

	/// Builds a JSON-RPC error response.
	#[must_use]
	pub fn err(id: Option<&RequestId>, error: JsonRpcError) -> Self {
		Self {
			jsonrpc: "2.0".to_owned(),
			id: id.map_or(Value::Null, |id| {
				serde_json::to_value(id).unwrap_or(Value::Null)
			}),
			result: None,
			error: Some(error),
		}
	}
}

/// JSON-RPC 2.0 error payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcError {
	/// Numeric JSON-RPC / MCP error code.
	pub code: i32,
	/// Short human-readable description.
	pub message: String,
	/// Optional structured error details.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub data: Option<Value>,
}

impl JsonRpcError {
	/// Error without extra data.
	#[must_use]
	pub fn new(code: i32, message: impl Into<String>) -> Self {
		Self {
			code,
			message: message.into(),
			data: None,
		}
	}

	/// Error with structured `data`.
	#[must_use]
	pub fn with_data(code: i32, message: impl Into<String>, data: Value) -> Self {
		Self {
			code,
			message: message.into(),
			data: Some(data),
		}
	}
}

/// W3C distributed trace context extracted from `params._meta` (SEP-414).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceContext {
	/// W3C `traceparent` header value.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub traceparent: Option<String>,
	/// W3C `tracestate` header value.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub tracestate: Option<String>,
	/// W3C `baggage` header value.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub baggage: Option<String>,
}

impl TraceContext {
	/// Extracts W3C trace fields from `params._meta` when present.
	#[must_use]
	pub fn from_params(params: Option<&Value>) -> Self {
		let Some(meta) = params
			.and_then(|value| value.get("_meta"))
			.and_then(Value::as_object)
		else {
			return Self::default();
		};
		Self {
			traceparent: meta
				.get("traceparent")
				.and_then(Value::as_str)
				.map(str::to_owned),
			tracestate: meta
				.get("tracestate")
				.and_then(Value::as_str)
				.map(str::to_owned),
			baggage: meta
				.get("baggage")
				.and_then(Value::as_str)
				.map(str::to_owned),
		}
	}
}

/// Tenant-safe cache scope for MCP list/read results (`2026-07-28`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheScope {
	/// Safe to share across unauthenticated callers only.
	Public,
	/// Scoped to the authenticated caller (always enforced when authenticated).
	Private,
}

/// Cache hint attached to MCP responses (`ttlMs` + `cacheScope`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheHint {
	/// Suggested cache TTL in milliseconds.
	pub ttl_ms: u64,
	/// Whether caches may share the response across callers.
	pub cache_scope: CacheScope,
}

impl CacheHint {
	/// Private per-caller cache hint in seconds (the safe default).
	#[must_use]
	pub const fn private_secs(secs: u64) -> Self {
		Self {
			ttl_ms: secs.saturating_mul(1000),
			cache_scope: CacheScope::Private,
		}
	}

	/// Public cache hint in seconds (automatically downgraded to `Private`
	/// whenever a request is authenticated).
	#[must_use]
	pub const fn public_secs(secs: u64) -> Self {
		Self {
			ttl_ms: secs.saturating_mul(1000),
			cache_scope: CacheScope::Public,
		}
	}
}

/// Server or tool icon metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Icon {
	/// HTTPS or data URI pointing to the icon.
	pub src: String,
	/// Optional MIME type (e.g. `"image/svg+xml"`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub mime_type: Option<String>,
	/// Optional icon dimensions (e.g. `["64x64"]`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub sizes: Option<Vec<String>>,
}

/// Implementation metadata returned in `initialize` and `server/discover`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ServerInfo {
	/// Machine name (e.g. `"openbudget"`).
	pub name: String,
	/// Human-readable display title.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// Server version string.
	pub version: String,
	/// Optional summary of what this server provides.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,
	/// Optional website URL.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub website_url: Option<String>,
	/// Optional icons.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub icons: Option<Vec<Icon>>,
}

impl ServerInfo {
	/// Creates a minimal [`ServerInfo`].
	#[must_use]
	pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
		Self {
			name: name.into(),
			title: None,
			version: version.into(),
			description: None,
			website_url: None,
			icons: None,
		}
	}
}

/// Advertised server capabilities.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ServerCapabilities {
	/// Tool capability.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub tools: Option<ToolsCapability>,
	/// Resource capability.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub resources: Option<ResourcesCapability>,
	/// Prompt capability.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub prompts: Option<PromptsCapability>,
	/// Completion capability.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub completions: Option<Map<String, Value>>,
	/// Protocol extension capabilities keyed by extension ID.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub extensions: BTreeMap<String, Value>,
}

/// Tool capability flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsCapability {
	/// Whether the server emits `notifications/tools/list_changed`.
	#[serde(default, skip_serializing_if = "is_false")]
	pub list_changed: bool,
}

/// Resource capability flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourcesCapability {
	/// Whether resource subscriptions are supported.
	#[serde(default, skip_serializing_if = "is_false")]
	pub subscribe: bool,
	/// Whether `notifications/resources/list_changed` is emitted.
	#[serde(default, skip_serializing_if = "is_false")]
	pub list_changed: bool,
}

/// Prompt capability flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptsCapability {
	/// Whether `notifications/prompts/list_changed` is emitted.
	#[serde(default, skip_serializing_if = "is_false")]
	pub list_changed: bool,
}

/// MCP Skills extension capability (SEP-2640, matching `rmcp`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SkillsCapability {
	/// Whether `resources/directory/read` is supported.
	#[serde(default, skip_serializing_if = "is_false")]
	pub directory_read: bool,
}

/// One file inside a skill manifest, with `sha256:` content digest (SEP-2640).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SkillResource {
	/// Resource URI where `resources/read` serves the file bytes.
	pub uri: String,
	/// `sha256:` followed by 64 lowercase hex digits.
	pub digest: String,
	/// File length in bytes.
	pub size: u64,
}

impl SkillResource {
	/// Builds a [`SkillResource`] by hashing `bytes` with SHA-256.
	#[must_use]
	pub fn from_bytes(uri: impl Into<String>, bytes: &[u8]) -> Self {
		Self {
			uri: uri.into(),
			digest: sha256_digest(bytes),
			size: bytes.len() as u64,
		}
	}

	/// Verifies that `bytes` match this entry's declared size and `sha256:` digest.
	#[must_use]
	pub fn verify(&self, bytes: &[u8]) -> bool {
		bytes.len() as u64 == self.size && sha256_digest(bytes) == self.digest
	}
}

/// Computes `sha256:<lowercase hex>` matching `rmcp`'s SEP-2640 format.
#[must_use]
pub fn sha256_digest(bytes: &[u8]) -> String {
	let hash = Sha256::digest(bytes);
	let mut out = String::with_capacity("sha256:".len() + 64);
	out.push_str("sha256:");

	for byte in hash {
		use std::fmt::Write;
		let _ = write!(&mut out, "{byte:02x}");
	}

	out
}

/// Skill manifest returned by `skills/list` and `skills/get` (SEP-2640).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SkillManifest {
	/// Unique skill slug (e.g. `"openbudget-money-guide"`).
	pub name: String,
	/// Short summary of when the agent should load this skill.
	pub description: String,
	/// Files comprising the skill (starting with `SKILL.md`).
	pub resources: Vec<SkillResource>,
}

/// Security scheme metadata emitted per tool (`ChatGPT` / MCP Apps / OAuth 2.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
#[non_exhaustive]
pub enum SecurityScheme {
	/// Tool requires an OAuth 2.1 (or scoped PAT) grant carrying `scopes`.
	OAuth2 {
		/// Required OAuth scopes.
		scopes: Vec<String>,
	},
	/// Tool may be invoked without authentication.
	NoAuth,
}

/// Tool safety classification used in generated `TOOLS.md` (including Meta Muse
/// review requirements).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewClass {
	/// Read-only operation (`readOnlyHint: true`).
	Read,
	/// Non-destructive state mutation or proposal.
	Write,
	/// Destructive or irreversible write (`destructiveHint: true`).
	SensitiveWrite,
}

impl ReviewClass {
	/// Human-readable label matching Meta Muse's review table.
	#[must_use]
	pub const fn display_label(self) -> &'static str {
		match self {
			Self::Read => "read",
			Self::Write => "write",
			Self::SensitiveWrite => "sensitive write",
		}
	}
}

/// Hints describing tool behavior to clients (`rmcp` parity).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ToolAnnotations {
	/// Human-readable title for the tool.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// True if the tool does not modify environment state.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub read_only_hint: Option<bool>,
	/// True if the tool may perform destructive updates.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub destructive_hint: Option<bool>,
	/// True if repeated calls with identical args have no additional effect.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub idempotent_hint: Option<bool>,
	/// True if the tool interacts with external/open-world systems.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub open_world_hint: Option<bool>,
}

/// One tool definition returned in `tools/list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Tool {
	/// Unique tool name on the wire.
	pub name: String,
	/// Optional human-readable display title.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// Description guiding models on when and how to invoke the tool.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,
	/// JSON Schema object describing the tool's arguments.
	pub input_schema: Value,
	/// Optional JSON Schema describing `structuredContent`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub output_schema: Option<Value>,
	/// Behavior annotations (`readOnlyHint`, `destructiveHint`, etc.).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub annotations: Option<ToolAnnotations>,
	/// Per-tool OAuth / noauth security schemes (used by `ChatGPT` and MCP clients).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub security_schemes: Vec<SecurityScheme>,
	/// Optional icons.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub icons: Option<Vec<Icon>>,
	/// Optional additional `_meta` fields (e.g. `ui` resource links).
	#[serde(rename = "_meta", skip_serializing_if = "Option::is_none")]
	pub meta: Option<Map<String, Value>>,
}

/// `2026-07-28` result discriminator for `tools/call`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ResultType {
	/// Operation completed with a final result.
	Complete,
	/// Multi-round-trip (MRTR) elicitation/confirmation required.
	InputRequired,
	/// Asynchronous long-running task created.
	Task,
}

/// Content item returned inside [`CallToolResult`] or [`PromptMessage`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
#[non_exhaustive]
pub enum Content {
	/// Plain or Markdown text content.
	Text {
		/// Text payload.
		text: String,
	},
	/// Base64-encoded image content.
	Image {
		/// Base64 image bytes.
		data: String,
		/// Image MIME type (e.g. `"image/png"`).
		#[serde(rename = "mimeType")]
		mime_type: String,
	},
	/// Base64-encoded audio content.
	Audio {
		/// Base64 audio bytes.
		data: String,
		/// Audio MIME type (e.g. `"audio/wav"`).
		#[serde(rename = "mimeType")]
		mime_type: String,
	},
	/// Link pointing to an MCP resource.
	ResourceLink {
		/// Resource URI.
		uri: String,
		/// Display name.
		name: String,
		/// Optional MIME type.
		#[serde(rename = "mimeType", skip_serializing_if = "Option::is_none")]
		mime_type: Option<String>,
	},
	/// Embedded resource contents.
	Resource {
		/// Inline resource payload.
		resource: ResourceContents,
	},
}

impl Content {
	/// Text content item.
	#[must_use]
	pub fn text(text: impl Into<String>) -> Self {
		Self::Text { text: text.into() }
	}
}

/// Result returned from a `tools/call` handler.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CallToolResult {
	/// Optional `2026-07-28` discriminator (`"complete"` when emitted for `2026-07-28`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub result_type: Option<ResultType>,
	/// Human/model-readable content blocks.
	pub content: Vec<Content>,
	/// Optional typed structured JSON payload (matching `outputSchema`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub structured_content: Option<Value>,
	/// True when the tool executed and returned a domain/access error to the model.
	#[serde(default, skip_serializing_if = "is_false")]
	pub is_error: bool,
	/// Optional `_meta` map (e.g. `mcp/www_authenticate`).
	#[serde(rename = "_meta", skip_serializing_if = "Option::is_none")]
	pub meta: Option<Map<String, Value>>,
}

impl CallToolResult {
	/// Successful text-only result.
	#[must_use]
	pub fn text(text: impl Into<String>) -> Self {
		Self {
			result_type: None,
			content: vec![Content::text(text)],
			structured_content: None,
			is_error: false,
			meta: None,
		}
	}

	/// Successful structured JSON result, automatically including a JSON text
	/// fallback block for clients that only inspect `content`.
	#[must_use]
	pub fn structured(value: Value) -> Self {
		let fallback = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_owned());
		// Per MCP spec, `structuredContent` must be a JSON object when present;
		// non-object outputs are wrapped under `{ "result": value }` so schema
		// validators and clients always see an object.
		let structured_obj = match value {
			Value::Object(map) => Value::Object(map),
			other => {
				let mut map = Map::new();
				map.insert("result".to_owned(), other);
				Value::Object(map)
			}
		};

		Self {
			result_type: None,
			content: vec![Content::text(fallback)],
			structured_content: Some(structured_obj),
			is_error: false,
			meta: None,
		}
	}

	/// Successful structured JSON result with an explicit human-readable text
	/// fallback block (ideal for MCP Apps tools and cancellation summaries).
	#[must_use]
	pub fn structured_with_text(text: impl Into<String>, value: Value) -> Self {
		let mut res = Self::structured(value);
		res.content = vec![Content::text(text)];
		res
	}

	/// In-band tool error result (`isError: true`).
	#[must_use]
	pub fn error(message: impl Into<String>) -> Self {
		Self {
			result_type: None,
			content: vec![Content::text(message)],
			structured_content: None,
			is_error: true,
			meta: None,
		}
	}

	/// Attaches `_meta` metadata to this result.
	#[must_use]
	pub fn with_meta(mut self, key: impl Into<String>, value: Value) -> Self {
		self.meta
			.get_or_insert_with(Map::new)
			.insert(key.into(), value);
		self
	}
}

/// Wrapper returning a `Serialize` value as both `structuredContent` and JSON text.
#[derive(Debug, Clone)]
pub struct Structured<T>(pub T);

/// Converts a standalone `#[mcp::tool]` return value into a [`CallToolResult`].
pub trait IntoToolResult {
	/// Converts `self` into a wire [`CallToolResult`].
	fn into_tool_result(self) -> CallToolResult;
}

impl IntoToolResult for CallToolResult {
	fn into_tool_result(self) -> CallToolResult {
		self
	}
}

impl IntoToolResult for String {
	fn into_tool_result(self) -> CallToolResult {
		CallToolResult::text(self)
	}
}

impl IntoToolResult for &str {
	fn into_tool_result(self) -> CallToolResult {
		CallToolResult::text(self)
	}
}

impl IntoToolResult for Value {
	fn into_tool_result(self) -> CallToolResult {
		CallToolResult::structured(self)
	}
}

impl IntoToolResult for () {
	fn into_tool_result(self) -> CallToolResult {
		CallToolResult::text("ok")
	}
}

impl<T: Serialize> IntoToolResult for Structured<T> {
	fn into_tool_result(self) -> CallToolResult {
		let value = serde_json::to_value(self.0).unwrap_or(Value::Null);
		CallToolResult::structured(value)
	}
}

/// Static resource metadata returned by `resources/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Resource {
	/// Resource URI (e.g. `"openbudget://guide/rules"`).
	pub uri: String,
	/// Machine name.
	pub name: String,
	/// Optional human-readable title.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// Optional description.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,
	/// Optional MIME type.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub mime_type: Option<String>,
	/// Optional size in bytes.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub size: Option<u64>,
}

/// URI template metadata returned by `resources/templates/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResourceTemplate {
	/// RFC 6570 URI template (e.g. `"openbudget://budgets/{id}/brief"`).
	pub uri_template: String,
	/// Machine name.
	pub name: String,
	/// Optional human-readable title.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// Optional description.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,
	/// Optional MIME type.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub mime_type: Option<String>,
}

/// Resource payload returned from `resources/read`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResourceContents {
	/// The exact URI that was read.
	pub uri: String,
	/// Optional MIME type.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub mime_type: Option<String>,
	/// UTF-8 text body (mutually exclusive with `blob`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub text: Option<String>,
	/// Base64 binary body (mutually exclusive with `text`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub blob: Option<String>,
}

/// Ergonomic return value for `#[mcp::resource]` handlers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceContent {
	/// MIME type of the content.
	pub mime_type: Option<String>,
	/// UTF-8 text payload, if text.
	pub text: Option<String>,
	/// Base64-encoded binary payload, if binary.
	pub blob: Option<String>,
}

impl ResourceContent {
	/// Plain text resource content.
	#[must_use]
	pub fn text(text: impl Into<String>) -> Self {
		Self {
			mime_type: Some("text/plain; charset=utf-8".to_owned()),
			text: Some(text.into()),
			blob: None,
		}
	}

	/// Markdown resource content.
	#[must_use]
	pub fn markdown(markdown: impl Into<String>) -> Self {
		Self {
			mime_type: Some("text/markdown; charset=utf-8".to_owned()),
			text: Some(markdown.into()),
			blob: None,
		}
	}

	/// JSON resource content.
	#[must_use]
	pub fn json(value: &impl Serialize) -> Self {
		Self {
			mime_type: Some("application/json".to_owned()),
			text: Some(serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_owned())),
			blob: None,
		}
	}

	/// Custom MIME type text resource content.
	#[must_use]
	pub fn with_mime_type(mime_type: impl Into<String>, text: impl Into<String>) -> Self {
		Self {
			mime_type: Some(mime_type.into()),
			text: Some(text.into()),
			blob: None,
		}
	}

	/// Base64 binary blob resource content.
	#[must_use]
	pub fn blob(mime_type: impl Into<String>, base64_data: impl Into<String>) -> Self {
		Self {
			mime_type: Some(mime_type.into()),
			text: None,
			blob: Some(base64_data.into()),
		}
	}

	/// Converts into wire [`ResourceContents`] for `uri`.
	#[must_use]
	pub fn into_contents(
		self,
		uri: impl Into<String>,
		default_mime: Option<&str>,
	) -> ResourceContents {
		ResourceContents {
			uri: uri.into(),
			mime_type: self.mime_type.or_else(|| default_mime.map(str::to_owned)),
			text: self.text,
			blob: self.blob,
		}
	}
}

/// Prompt definition returned by `prompts/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Prompt {
	/// Unique prompt name.
	pub name: String,
	/// Optional human-readable display title.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// Optional description.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,
	/// Declared prompt arguments.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub arguments: Vec<PromptArgument>,
}

/// Argument metadata on a [`Prompt`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptArgument {
	/// Argument name.
	pub name: String,
	/// Optional description.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,
	/// Whether callers must supply this argument.
	#[serde(default)]
	pub required: bool,
}

/// Role of a message returned by `prompts/get`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PromptRole {
	/// User message.
	User,
	/// Assistant message.
	Assistant,
}

/// Single message returned by `prompts/get`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptMessage {
	/// Message role (`"user"` or `"assistant"`).
	pub role: PromptRole,
	/// Message content.
	pub content: Content,
}

/// Ergonomic return value for `#[mcp::prompt]` handlers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PromptMessages {
	/// Optional description returned in `prompts/get`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,
	/// Ordered messages.
	pub messages: Vec<PromptMessage>,
}

impl PromptMessages {
	/// Single user text prompt message.
	#[must_use]
	pub fn user(text: impl Into<String>) -> Self {
		Self {
			description: None,
			messages: vec![PromptMessage {
				role: PromptRole::User,
				content: Content::text(text),
			}],
		}
	}

	/// Appends a user message.
	#[must_use]
	pub fn with_user(mut self, text: impl Into<String>) -> Self {
		self.messages.push(PromptMessage {
			role: PromptRole::User,
			content: Content::text(text),
		});
		self
	}

	/// Appends an assistant message.
	#[must_use]
	pub fn with_assistant(mut self, text: impl Into<String>) -> Self {
		self.messages.push(PromptMessage {
			role: PromptRole::Assistant,
			content: Content::text(text),
		});
		self
	}

	/// Sets the prompt description returned on `prompts/get`.
	#[must_use]
	pub fn with_description(mut self, description: impl Into<String>) -> Self {
		self.description = Some(description.into());
		self
	}
}

#[allow(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if passes a reference"
)]
const fn is_false(value: &bool) -> bool {
	!*value
}
