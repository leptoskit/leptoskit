//! Pure-data MCP server manifest (`McpManifest`) exported via
//! `LEPTOSKIT_MCP_SPEC_OUT` and consumed by `leptoskit_mcp_codegen` and
//! `leptoskit mcp` CLI commands.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::guide::Guide;
use crate::levels::LevelDescriptor;
use crate::protocol::PromptArgument;
use crate::protocol::ReviewClass;
use crate::protocol::SecurityScheme;
use crate::protocol::ToolAnnotations;

/// Environment variable that tells `leptoskit_mcp::spec::export_if_requested()`
/// where to write the compiled [`McpManifest`] JSON before exiting.
pub const SPEC_OUT_ENV: &str = "LEPTOSKIT_MCP_SPEC_OUT";

/// Current manifest schema version.
pub const MANIFEST_VERSION: &str = "1";

/// Complete pure-data description of a compiled LeptosKit MCP server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct McpManifest {
	/// Manifest format version (currently `"1"`).
	pub manifest_version: String,
	/// Server implementation name (e.g. `"openbudget"`).
	pub name: String,
	/// Human-readable server title.
	pub title: String,
	/// Application version string.
	pub version: String,
	/// Short summary of what this MCP server does.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,
	/// Mount path of the Streamable HTTP endpoint (e.g. `"/mcp"`).
	pub path: String,
	/// Latest MCP protocol version supported.
	pub protocol_version: String,
	/// All supported MCP protocol versions.
	pub supported_versions: Vec<String>,
	/// Configured authentication mode (`"auto"`, `"idp"`, `"pat"`, `"idp_and_pat"`, `"bearer"`, `"none"`).
	pub auth_mode: String,
	/// Configured default exposure policy (`"annotated"`, `"scoped"`, `"public"`).
	pub expose: String,
	/// Declared hierarchical access levels (`mcp::levels!`), if any.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub levels: Vec<LevelDescriptor>,
	/// Single-source-of-truth domain guide (`mcp::Guide`), if configured.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub guide: Option<Guide>,
	/// Every published MCP tool, sorted by name.
	#[serde(default)]
	pub tools: Vec<ManifestTool>,
	/// Static resources, sorted by URI.
	#[serde(default)]
	pub resources: Vec<ManifestResource>,
	/// URI template resources, sorted by URI template.
	#[serde(default)]
	pub resource_templates: Vec<ManifestResourceTemplate>,
	/// Published prompts, sorted by name.
	#[serde(default)]
	pub prompts: Vec<ManifestPrompt>,
	/// Advertised MCP extension IDs.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub extensions: Vec<String>,
	/// Extensible provider-specific metadata tables forwarded from `[mcp.providers]`.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub providers: BTreeMap<String, Value>,
}

impl McpManifest {
	/// Serializes this manifest as pretty-printed JSON.
	///
	/// # Errors
	///
	/// Returns a JSON error if serialization fails.
	pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
		serde_json::to_string_pretty(self)
	}

	/// Parses a manifest from JSON.
	///
	/// # Errors
	///
	/// Returns a JSON error if the payload is malformed.
	pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
		serde_json::from_str(text)
	}
}

/// Origin of a tool in [`McpManifest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolSource {
	/// Bridged from an existing `#[api]` / `#[rpc::*]` operation.
	Rpc,
	/// Standalone `#[mcp::tool]` or programmatically registered tool.
	Standalone,
}

/// One tool entry inside [`McpManifest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ManifestTool {
	/// Wire tool name.
	pub name: String,
	/// Optional human-readable title.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// Description sent to models and emitted in `TOOLS.md`.
	pub description: String,
	/// JSON Schema for tool arguments.
	pub input_schema: Value,
	/// Optional JSON Schema for structured tool output.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub output_schema: Option<Value>,
	/// MCP behavior annotations.
	pub annotations: ToolAnnotations,
	/// Per-tool OAuth / noauth security schemes.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub security_schemes: Vec<SecurityScheme>,
	/// Required scopes for invoking this tool.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub scopes: Vec<String>,
	/// Safety review class (`read`, `write`, `sensitive_write`) for Meta Muse & audits.
	pub review_class: ReviewClass,
	/// Optional MRTR confirmation message template.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub confirm: Option<String>,
	/// Optional MCP Apps `ui://` resource URI.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub ui: Option<String>,
	/// True if this tool runs as an asynchronous MCP Task (`#[rpc::job]`).
	#[serde(default)]
	pub task: bool,
	/// True if the underlying Rust function is marked `#[deprecated]`.
	#[serde(default)]
	pub deprecated: bool,
	/// Whether this tool wraps an RPC operation or a standalone handler.
	pub source: ToolSource,
}

/// One static resource entry inside [`McpManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestResource {
	/// Static URI.
	pub uri: String,
	/// Machine name.
	pub name: String,
	/// Optional display title.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// Description.
	pub description: String,
	/// Optional MIME type.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub mime_type: Option<String>,
	/// Required scopes.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub scopes: Vec<String>,
}

/// One URI template resource entry inside [`McpManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestResourceTemplate {
	/// RFC 6570 URI template.
	pub uri_template: String,
	/// Machine name.
	pub name: String,
	/// Optional display title.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// Description.
	pub description: String,
	/// Optional MIME type.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub mime_type: Option<String>,
	/// Required scopes.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub scopes: Vec<String>,
}

/// One prompt entry inside [`McpManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestPrompt {
	/// Wire prompt name.
	pub name: String,
	/// Optional display title.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// Description.
	pub description: String,
	/// Declared arguments.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub arguments: Vec<PromptArgument>,
	/// Required scopes.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub scopes: Vec<String>,
}

/// Public connection discovery payload served at
/// `GET /.well-known/mcp-connect.json` and consumed by `leptoskit_mcp_ui`'s
/// `ConnectAi` component and CLI tools.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ConnectMetadata {
	/// Machine server name (e.g. `"openbudget"`).
	pub name: String,
	/// Human-readable server title.
	pub title: String,
	/// Server version string.
	pub version: String,
	/// Optional short summary.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,
	/// Full Streamable HTTP MCP endpoint URL (e.g. `"https://myapp.com/mcp"`).
	pub endpoint: String,
	/// Configured mount path (e.g. `"/mcp"`).
	pub path: String,
	/// Latest MCP protocol version supported.
	pub protocol_version: String,
	/// All supported MCP protocol versions.
	#[serde(default)]
	pub supported_versions: Vec<String>,
	/// Configured authentication mode.
	pub auth_mode: String,
	/// Whether scoped Personal Access Tokens (`pat_...`) are accepted.
	#[serde(default)]
	pub pat_enabled: bool,
	/// Whether `leptoskit_idp` OAuth 2.1 tokens are accepted.
	#[serde(default)]
	pub oauth_enabled: bool,
	/// Declared hierarchical access levels (`mcp::levels!`), if any.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub levels: Vec<LevelDescriptor>,
	/// Number of published tools.
	#[serde(default)]
	pub tool_count: usize,
}
