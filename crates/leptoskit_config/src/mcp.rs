//! Model Context Protocol (`[mcp]`) configuration in `leptoskit.toml`.
//!
//! Adding `[mcp]` enables the app's MCP server, tool exposure policy, provider
//! integrations, and extensible plugin code generation.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;

/// Default maximum HTTP request body size for `/mcp`: 1 MiB.
pub const DEFAULT_MAX_BODY_BYTES: usize = 1_048_576;

/// Minimum allowed `max_body_bytes` (1 KiB).
const MIN_MAX_BODY_BYTES: usize = 1024;

/// Maximum allowed `max_body_bytes` (16 MiB).
const MAX_MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Default per-caller MCP rate limit: 120 requests per minute.
pub const DEFAULT_RATE_LIMIT_PER_MINUTE: u32 = 120;

/// Free-form provider tables keyed by provider ID. Built-in providers ignore
/// unknown keys; custom providers and plugins read their own tables here.
pub type ProviderExtras = BTreeMap<String, toml::Table>;

/// Model Context Protocol settings from the `[mcp]` table.
///
/// ```toml
/// [mcp]
/// path = "/mcp"
/// expose = "annotated"
/// auth = "auto"
///
/// [mcp.plugins]
/// out = "integrations"
/// homepage = "https://myapp.com"
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "independent MCP feature switches mirroring the [mcp] table"
)]
pub struct McpConfig {
	/// Turns the MCP server on or off without removing the `[mcp]` table.
	/// Defaults to `true` when `[mcp]` is present.
	#[serde(default = "default_true", skip_serializing_if = "is_true")]
	pub enabled: bool,
	/// Mount path for the Streamable HTTP MCP endpoint. Defaults to `"/mcp"`.
	#[serde(default = "default_mcp_path", skip_serializing_if = "is_default_path")]
	pub path: String,
	/// MCP server implementation name. Defaults to `app.name`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
	/// Human-readable server title shown in clients and generated plugins.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// Short summary of what the app's MCP server does.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub description: Option<String>,
	/// Server-level instructions returned during MCP initialization.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub instructions: Option<String>,
	/// Default policy deciding which `#[api]` operations are published as MCP
	/// tools. Individual operations can opt in with `#[mcp::tool]` or opt out
	/// with `#[mcp::hidden]`. Defaults to `"annotated"` (explicit opt-in).
	#[serde(default, skip_serializing_if = "is_default_expose")]
	pub expose: McpExpose,
	/// Operation names excluded from MCP exposure even when matched by
	/// `expose`.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub exclude: Vec<String>,
	/// When non-empty, restricts automatic exposure (`scoped` / `public`) to
	/// `#[api(tag = "...")]` operations carrying at least one listed tag.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub tags: Vec<String>,
	/// How MCP requests authenticate. Defaults to `"auto"` (use `leptoskit_idp`
	/// when `[auth.idp]` is configured, otherwise unauthenticated).
	#[serde(default, skip_serializing_if = "is_default_auth")]
	pub auth: McpAuthMode,
	/// Controls whether `tools/list` filters out tools the caller lacks scopes
	/// for (`"filtered"`, the default) or lists all tools with
	/// `securitySchemes` and returns in-band step-up challenges on call
	/// (`"all"`).
	#[serde(default, skip_serializing_if = "is_default_scope_visibility")]
	pub scope_visibility: McpScopeVisibility,
	/// Explicit browser `Origin` allowlist for `/mcp`. Requests without an
	/// `Origin` header (CLIs, desktop clients, server-to-server) are always
	/// allowed; browser requests with an unlisted `Origin` are rejected with
	/// `403`. When empty, only the app's own origin is accepted.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub allowed_origins: Vec<String>,
	/// Maximum HTTP request body size accepted on `/mcp`, in bytes. Checked
	/// before authentication; oversized requests return `413`. Defaults to
	/// 1 MiB.
	#[serde(
		default = "default_max_body_bytes",
		skip_serializing_if = "is_default_max_body"
	)]
	pub max_body_bytes: usize,
	/// Default per-caller request rate limit on `/mcp`, per minute. Defaults
	/// to 120.
	#[serde(
		default = "default_rate_limit_per_minute",
		skip_serializing_if = "is_default_rate_limit"
	)]
	pub rate_limit_per_minute: u32,
	/// Enables MCP Apps (`io.modelcontextprotocol/ui`) interactive widgets.
	/// Defaults to `true`.
	#[serde(default = "default_true", skip_serializing_if = "is_true")]
	pub apps: bool,
	/// Enables MCP Tasks (`io.modelcontextprotocol/tasks`) backed by
	/// `#[rpc::job]`. Defaults to `true`.
	#[serde(default = "default_true", skip_serializing_if = "is_true")]
	pub tasks: bool,
	/// Enables opt-in `#[mcp::event]` outbound webhooks and SSE event
	/// subscriptions. Defaults to `false`.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub events: bool,
	/// Serves connection discovery metadata for `<ConnectAi />` and CLI tools.
	/// Defaults to `true`.
	#[serde(default = "default_true", skip_serializing_if = "is_true")]
	pub serve_connect_metadata: bool,
	/// Provider-specific runtime settings (`OpenAI` verification, Google refresh
	/// policy, and extensible custom provider tables).
	#[serde(default, skip_serializing_if = "McpProvidersConfig::is_default")]
	pub providers: McpProvidersConfig,
	/// Generated plugin and marketplace packaging settings for
	/// `leptoskit mcp plugin generate`.
	#[serde(default, skip_serializing_if = "McpPluginsConfig::is_default")]
	pub plugins: McpPluginsConfig,
}

impl Default for McpConfig {
	fn default() -> Self {
		Self {
			enabled: true,
			path: default_mcp_path(),
			name: None,
			title: None,
			description: None,
			instructions: None,
			expose: McpExpose::default(),
			exclude: Vec::new(),
			tags: Vec::new(),
			auth: McpAuthMode::default(),
			scope_visibility: McpScopeVisibility::default(),
			allowed_origins: Vec::new(),
			max_body_bytes: DEFAULT_MAX_BODY_BYTES,
			rate_limit_per_minute: DEFAULT_RATE_LIMIT_PER_MINUTE,
			apps: true,
			tasks: true,
			events: false,
			serve_connect_metadata: true,
			providers: McpProvidersConfig::default(),
			plugins: McpPluginsConfig::default(),
		}
	}
}

/// Which `#[api]` operations are exposed as MCP tools by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum McpExpose {
	/// Only operations explicitly annotated with `#[mcp::tool]` (default).
	#[default]
	Annotated,
	/// Every `#[api(scope = ...)]` operation unless marked `#[mcp::hidden]`.
	Scoped,
	/// Every non-internal `#[api]` operation unless marked `#[mcp::hidden]`.
	Public,
}

impl McpExpose {
	/// The policy name as written in `leptoskit.toml`.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Annotated => "annotated",
			Self::Scoped => "scoped",
			Self::Public => "public",
		}
	}
}

/// How the MCP endpoint authenticates callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum McpAuthMode {
	/// Uses `leptoskit_idp` OAuth 2.1 when `[auth.idp]` is present; otherwise
	/// runs without authentication.
	#[default]
	Auto,
	/// Requires an OAuth 2.1 access token issued by `leptoskit_idp`.
	Idp,
	/// Requires a scoped Personal Access Token (PAT).
	Pat,
	/// Accepts either a `leptoskit_idp` OAuth 2.1 access token or a scoped PAT.
	IdpAndPat,
	/// Uses an application-supplied bearer token verifier.
	Bearer,
	/// No authentication (intended for public read-only servers or local dev).
	None,
}

impl McpAuthMode {
	/// Whether this mode wires `leptoskit_idp` as an authorization server.
	#[must_use]
	pub const fn uses_idp(self) -> bool {
		matches!(self, Self::Auto | Self::Idp | Self::IdpAndPat)
	}

	/// Whether this mode explicitly requires `[auth.idp]` in `leptoskit.toml`.
	#[must_use]
	pub const fn requires_idp(self) -> bool {
		matches!(self, Self::Idp | Self::IdpAndPat)
	}

	/// Whether this mode accepts scoped Personal Access Tokens.
	#[must_use]
	pub const fn uses_pat(self) -> bool {
		matches!(self, Self::Pat | Self::IdpAndPat)
	}
}

/// How `tools/list` treats tools whose required scopes exceed the caller's token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum McpScopeVisibility {
	/// Hide tools the caller's token cannot currently invoke (default).
	#[default]
	Filtered,
	/// List every exposed tool with its `securitySchemes` and return an
	/// in-band `_meta["mcp/www_authenticate"]` step-up challenge if called
	/// without sufficient scope.
	All,
}

/// Provider-specific runtime settings under `[mcp.providers]`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct McpProvidersConfig {
	/// `OpenAI` / `ChatGPT` Apps SDK connector settings.
	#[serde(default, skip_serializing_if = "OpenAiMcpConfig::is_default")]
	pub openai: OpenAiMcpConfig,
	/// Google / Gemini Connected Apps compatibility settings.
	#[serde(default, skip_serializing_if = "GoogleMcpConfig::is_default")]
	pub google: GoogleMcpConfig,
	/// Extensible configuration tables for additional or custom providers,
	/// keyed by provider ID (for example `[mcp.providers.extra.acme]`).
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	#[cfg_attr(
		feature = "schema",
		schemars(with = "serde_json::Map<String, serde_json::Value>")
	)]
	pub extra: ProviderExtras,
}

impl McpProvidersConfig {
	/// Whether every provider setting holds its default.
	#[must_use]
	pub fn is_default(&self) -> bool {
		self.openai.is_default() && self.google.is_default() && self.extra.is_empty()
	}
}

/// `OpenAI` / `ChatGPT` connector settings under `[mcp.providers.openai]`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct OpenAiMcpConfig {
	/// Environment variable holding the verification token served at
	/// `GET /.well-known/openai-apps-challenge`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub domain_challenge_env: Option<String>,
}

impl OpenAiMcpConfig {
	fn is_default(&self) -> bool {
		self.domain_challenge_env.is_none()
	}
}

/// Google / Gemini Connected Apps settings under `[mcp.providers.google]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct GoogleMcpConfig {
	/// Keeps refresh tokens non-rotating for confidential clients whose
	/// registered redirect URIs are all Google's
	/// `oauth-redirect*.googleusercontent.com` ("Persistent Linking"). Public
	/// and CIMD clients always rotate. Defaults to `true`.
	#[serde(default = "default_true", skip_serializing_if = "is_true")]
	pub non_rotating_refresh: bool,
}

impl Default for GoogleMcpConfig {
	fn default() -> Self {
		Self {
			non_rotating_refresh: true,
		}
	}
}

impl GoogleMcpConfig {
	fn is_default(&self) -> bool {
		self.non_rotating_refresh
	}
}

/// Plugin and marketplace generation settings under `[mcp.plugins]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct McpPluginsConfig {
	/// Output directory for generated plugin bundles, relative to the project
	/// root. Defaults to `"integrations"`.
	#[serde(
		default = "default_plugins_out",
		skip_serializing_if = "is_default_out"
	)]
	pub out: PathBuf,
	/// Also emit repository-root marketplace indexes
	/// (`.claude-plugin/marketplace.json`, `.agents/plugins/marketplace.json`,
	/// `.grok-plugin/marketplace.json`). Defaults to `true`.
	#[serde(default = "default_true", skip_serializing_if = "is_true")]
	pub marketplace: bool,
	/// Public homepage URL written into plugin manifests and `server.json`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub homepage: Option<String>,
	/// Source repository URL written into plugin manifests and `server.json`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub repository: Option<String>,
	/// SPDX license expression (for example `"MIT"` or `"Apache-2.0"`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub license: Option<String>,
	/// Public icon URL for provider directories and registries.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub icon: Option<String>,
	/// Privacy policy URL required by provider connector reviews.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub privacy_policy: Option<String>,
	/// Support URL shown in connector listings.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub support_url: Option<String>,
	/// Search keywords included in generated plugin manifests.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub keywords: Vec<String>,
	/// Selected provider IDs to generate (for example `["claude", "chatgpt",
	/// "gemini", "grok", "muse", "cursor", "vscode", "registry"]`). When empty,
	/// every built-in provider and enabled custom provider is generated.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub providers: Vec<String>,
	/// Custom or third-party provider plugin definitions, keyed by provider ID
	/// (for example `[mcp.plugins.custom.acme]`). Allows plugging future AI
	/// platforms into `leptoskit mcp plugin generate` without waiting on a
	/// framework release.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub custom: BTreeMap<String, CustomMcpPluginConfig>,
}

impl Default for McpPluginsConfig {
	fn default() -> Self {
		Self {
			out: default_plugins_out(),
			marketplace: true,
			homepage: None,
			repository: None,
			license: None,
			icon: None,
			privacy_policy: None,
			support_url: None,
			keywords: Vec::new(),
			providers: Vec::new(),
			custom: BTreeMap::new(),
		}
	}
}

impl McpPluginsConfig {
	/// Whether every plugin setting holds its default.
	#[must_use]
	pub fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// A user-defined or external provider plugin declared under
/// `[mcp.plugins.custom.<id>]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CustomMcpPluginConfig {
	/// Human-readable display name for this provider.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
	/// Whether this custom provider runs during plugin generation. Defaults to
	/// `true`.
	#[serde(default = "default_true", skip_serializing_if = "is_true")]
	pub enabled: bool,
	/// Relative manifest path written inside the plugin directory (for example
	/// `".acme-plugin/plugin.json"`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub manifest_path: Option<PathBuf>,
	/// Optional template file relative to the project root used to render the
	/// manifest.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub template: Option<PathBuf>,
	/// Optional external generator command (program and arguments). When set,
	/// `leptoskit mcp plugin generate` invokes it with the MCP specification
	/// JSON on stdin and expects a JSON file map on stdout.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub command: Option<Vec<String>>,
	/// Arbitrary provider-specific options passed to templates or external
	/// generator commands.
	#[serde(default, skip_serializing_if = "toml::Table::is_empty")]
	#[cfg_attr(
		feature = "schema",
		schemars(with = "serde_json::Map<String, serde_json::Value>")
	)]
	pub options: toml::Table,
}

impl Default for CustomMcpPluginConfig {
	fn default() -> Self {
		Self {
			name: None,
			enabled: true,
			manifest_path: None,
			template: None,
			command: None,
			options: toml::Table::new(),
		}
	}
}

impl McpConfig {
	/// A human-readable problem with `[mcp]`, if any.
	#[must_use]
	pub fn problem(&self) -> Option<String> {
		if let Some(problem) = validate_mcp_path(&self.path) {
			return Some(problem);
		}

		if !(MIN_MAX_BODY_BYTES..=MAX_MAX_BODY_BYTES).contains(&self.max_body_bytes) {
			return Some(format!(
				"mcp.max_body_bytes {} must be between {MIN_MAX_BODY_BYTES} and \
				 {MAX_MAX_BODY_BYTES}",
				self.max_body_bytes
			));
		}

		if self.rate_limit_per_minute == 0 {
			return Some("mcp.rate_limit_per_minute must be at least 1".to_owned());
		}

		if let Some(problem) = validate_allowed_origins(&self.allowed_origins) {
			return Some(problem);
		}

		if self
			.providers
			.openai
			.domain_challenge_env
			.as_ref()
			.is_some_and(|name| name.trim().is_empty())
		{
			return Some(
				"mcp.providers.openai.domain_challenge_env must name an environment variable"
					.to_owned(),
			);
		}

		self.plugins.problem()
	}
}

impl McpPluginsConfig {
	fn problem(&self) -> Option<String> {
		if !is_safe_relative_path(&self.out) {
			return Some(format!(
				"mcp.plugins.out `{}` must be a relative path inside the project",
				self.out.display()
			));
		}

		for (field, url) in [
			("homepage", self.homepage.as_ref()),
			("repository", self.repository.as_ref()),
			("icon", self.icon.as_ref()),
			("privacy_policy", self.privacy_policy.as_ref()),
			("support_url", self.support_url.as_ref()),
		] {
			if let Some(url) = url
				&& !is_http_url(url)
			{
				return Some(format!(
					"mcp.plugins.{field} `{url}` must be an http:// or https:// URL"
				));
			}
		}

		for provider in &self.providers {
			if !is_provider_id(provider) {
				return Some(format!(
					"mcp.plugins.providers entry `{provider}` must use lowercase letters, digits, \
					 `-`, or `_`"
				));
			}
		}

		for (id, custom) in &self.custom {
			if let Some(problem) = custom.problem(id) {
				return Some(problem);
			}
		}

		None
	}
}

impl CustomMcpPluginConfig {
	fn problem(&self, id: &str) -> Option<String> {
		if !is_provider_id(id) {
			return Some(format!(
				"mcp.plugins.custom.{id}: provider ID must start with a lowercase letter or digit \
				 and contain only lowercase letters, digits, `-`, or `_`"
			));
		}

		if let Some(path) = &self.manifest_path
			&& !is_safe_relative_path(path)
		{
			return Some(format!(
				"mcp.plugins.custom.{id}.manifest_path `{}` must be a relative path without `..`",
				path.display()
			));
		}

		if let Some(path) = &self.template
			&& !is_safe_relative_path(path)
		{
			return Some(format!(
				"mcp.plugins.custom.{id}.template `{}` must be a relative path without `..`",
				path.display()
			));
		}

		if let Some(command) = &self.command
			&& command.first().is_none_or(|arg| arg.trim().is_empty())
		{
			return Some(format!(
				"mcp.plugins.custom.{id}.command must name a program to execute"
			));
		}

		None
	}
}

fn validate_mcp_path(path: &str) -> Option<String> {
	let valid = path.starts_with('/')
		&& path.len() > 1
		&& !path.starts_with("//")
		&& !path.contains(['\\', '?', '#'])
		&& !path.chars().any(char::is_whitespace);

	if valid {
		None
	} else {
		Some(format!(
			"mcp.path `{path}` must be a sub-path on this site, such as \"/mcp\""
		))
	}
}

fn validate_allowed_origins(origins: &[String]) -> Option<String> {
	for origin in origins {
		let trimmed = origin.trim();

		if trimmed == "*" {
			return Some(
				"mcp.allowed_origins cannot use `*`; list explicit origins such as \
				 \"https://myapp.com\""
					.to_owned(),
			);
		}

		if !is_origin(trimmed) {
			return Some(format!(
				"mcp.allowed_origins `{origin}` must be an origin such as \"https://myapp.com\" \
				 with no path, query, or fragment"
			));
		}
	}

	None
}

fn is_origin(value: &str) -> bool {
	let Some(rest) = value
		.strip_prefix("https://")
		.or_else(|| value.strip_prefix("http://"))
	else {
		return false;
	};
	!rest.is_empty()
		&& !rest.contains(['/', '?', '#', '@'])
		&& !rest.chars().any(char::is_whitespace)
}

fn is_http_url(value: &str) -> bool {
	let trimmed = value.trim();
	let rest = trimmed
		.strip_prefix("https://")
		.or_else(|| trimmed.strip_prefix("http://"));
	rest.is_some_and(|rest| !rest.is_empty() && !rest.chars().any(char::is_whitespace))
}

fn is_provider_id(value: &str) -> bool {
	let mut chars = value.chars();
	chars
		.next()
		.is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
		&& chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '-' | '_'))
}

fn is_safe_relative_path(path: &Path) -> bool {
	if path.as_os_str().is_empty() || path.is_absolute() {
		return false;
	}

	path.components().all(|component| {
		matches!(
			component,
			std::path::Component::Normal(_) | std::path::Component::CurDir
		)
	})
}

const fn default_true() -> bool {
	true
}

#[allow(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if passes a reference"
)]
const fn is_true(value: &bool) -> bool {
	*value
}

fn default_mcp_path() -> String {
	"/mcp".to_owned()
}

fn is_default_path(path: &str) -> bool {
	path == "/mcp"
}

fn default_plugins_out() -> PathBuf {
	PathBuf::from("integrations")
}

fn is_default_out(path: &Path) -> bool {
	path == Path::new("integrations")
}

#[allow(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if passes a reference"
)]
const fn is_default_expose(expose: &McpExpose) -> bool {
	matches!(expose, McpExpose::Annotated)
}

#[allow(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if passes a reference"
)]
const fn is_default_auth(auth: &McpAuthMode) -> bool {
	matches!(auth, McpAuthMode::Auto)
}

#[allow(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if passes a reference"
)]
const fn is_default_scope_visibility(visibility: &McpScopeVisibility) -> bool {
	matches!(visibility, McpScopeVisibility::Filtered)
}

const fn default_max_body_bytes() -> usize {
	DEFAULT_MAX_BODY_BYTES
}

#[allow(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if passes a reference"
)]
const fn is_default_max_body(bytes: &usize) -> bool {
	*bytes == DEFAULT_MAX_BODY_BYTES
}

const fn default_rate_limit_per_minute() -> u32 {
	DEFAULT_RATE_LIMIT_PER_MINUTE
}

#[allow(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if passes a reference"
)]
const fn is_default_rate_limit(limit: &u32) -> bool {
	*limit == DEFAULT_RATE_LIMIT_PER_MINUTE
}
