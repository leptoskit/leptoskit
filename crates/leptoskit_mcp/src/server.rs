//! MCP `Server` and ergonomic `ServerBuilder`.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use leptoskit_config::LeptoskitConfig;
use leptoskit_config::McpAuthMode;
use leptoskit_config::McpConfig;
use leptoskit_config::McpExpose;
use leptoskit_config::McpScopeVisibility;
use parking_lot::Mutex;
use serde_json::Value;

use crate::apps::AppDescriptor;
use crate::apps::MCP_APP_MIME_TYPE;
use crate::apps::McpApp;
use crate::apps::ui_capability_json;
use crate::audit::AuditSink;
use crate::audit::LogAuditSink;
use crate::audit::SharedAuditSink;
use crate::auth::BearerVerifier;
use crate::auth::Caller;
use crate::auth::SharedBearerVerifier;
use crate::elicitation::ElicitationSealer;
use crate::error::McpError;
use crate::error::Result;
use crate::events::EventHub;
use crate::guide::Guide;
use crate::levels::AccessLevels;
use crate::levels::LevelSet;
use crate::manifest::MANIFEST_VERSION;
use crate::manifest::McpManifest;
use crate::manifest::SPEC_OUT_ENV;
use crate::protocol::PROTOCOL_VERSION_LATEST;
use crate::protocol::PromptsCapability;
use crate::protocol::ResourcesCapability;
use crate::protocol::SKILLS_EXTENSION_ID;
use crate::protocol::SUPPORTED_PROTOCOL_VERSIONS;
use crate::protocol::ServerCapabilities;
use crate::protocol::ServerInfo;
use crate::protocol::SkillsCapability;
use crate::protocol::TASKS_EXTENSION_ID;
use crate::protocol::ToolsCapability;
use crate::protocol::UI_EXTENSION_ID;
use crate::registry::DynamicPrompt;
use crate::registry::DynamicResource;
use crate::registry::DynamicTool;
use crate::registry::PromptDescriptor;
use crate::registry::ResolvedPrompt;
use crate::registry::ResolvedResource;
use crate::registry::ResolvedTool;
use crate::registry::ResourceDescriptor;
use crate::registry::RpcExposurePolicy;
use crate::registry::StandaloneToolDescriptor;
use crate::registry::collect_rpc_tools;
use crate::registry::resolve_dynamic_tool;
use crate::registry::resolve_standalone_tool;
use crate::tasks::InMemoryTaskBackend;
use crate::tasks::SharedTaskBackend;
use crate::tasks::TaskBackend;
use crate::tasks::tasks_capability_json;

/// Sliding-window per-caller rate limiter for `/mcp`.
#[derive(Default)]
pub(crate) struct CallerRateLimiter {
	windows: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl CallerRateLimiter {
	/// Checks whether `caller_key` is within `limit_per_minute`.
	/// Returns `Ok(())` or `Err(retry_after_secs)`.
	pub(crate) fn check(
		&self,
		caller_key: &str,
		limit_per_minute: u32,
	) -> std::result::Result<(), u64> {
		if limit_per_minute == 0 {
			return Ok(());
		}

		let now = Instant::now();
		let window = Duration::from_secs(60);
		let mut map = self.windows.lock();
		let entries = map.entry(caller_key.to_owned()).or_default();

		while entries
			.front()
			.is_some_and(|oldest| now.duration_since(*oldest) >= window)
		{
			let _ = entries.pop_front();
		}

		if entries.len() >= limit_per_minute as usize {
			let retry = entries.front().map_or(60, |oldest| {
				window
					.saturating_sub(now.duration_since(*oldest))
					.as_secs()
					.max(1)
			});

			return Err(retry);
		}

		entries.push_back(now);
		Ok(())
	}
}

#[allow(
	clippy::struct_excessive_bools,
	reason = "independent MCP feature flags mirroring McpConfig"
)]
pub(crate) struct ServerInner {
	pub name: String,
	pub title: Option<String>,
	pub version: String,
	pub description: Option<String>,
	pub instructions: Option<String>,
	pub path: String,
	pub site_url: Option<String>,
	pub resource_metadata_url: Option<String>,
	pub expose: McpExpose,
	pub auth_mode: McpAuthMode,
	pub scope_visibility: McpScopeVisibility,
	pub allowed_origins: Vec<String>,
	pub max_body_bytes: usize,
	pub rate_limit_per_minute: u32,
	pub serve_connect_metadata: bool,
	pub openai_domain_challenge: Option<String>,
	pub provider_metadata: BTreeMap<String, Value>,
	pub levels: Option<LevelSet>,
	pub guide: Option<Guide>,
	pub tools: Vec<ResolvedTool>,
	pub resources: Vec<ResolvedResource>,
	pub prompts: Vec<ResolvedPrompt>,
	pub apps_enabled: bool,
	pub apps: Vec<McpApp>,
	pub tasks_enabled: bool,
	pub task_backend: SharedTaskBackend,
	pub elicitation_sealer: ElicitationSealer,
	pub events_enabled: bool,
	pub event_hub: EventHub,
	pub audit_sink: SharedAuditSink,
	pub bearer_verifier: Option<SharedBearerVerifier>,
	pub rate_limiter: CallerRateLimiter,
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	pub db: Option<leptoskit_db::Db>,
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	pub rpc: Option<leptoskit_rpc::server::Server>,
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	pub idp: Option<leptoskit_idp::Idp>,
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	pub pat: Option<crate::pat::PatService>,
}

/// Configured Model Context Protocol server serving Streamable HTTP (`router`)
/// and `stdio` (`serve_stdio`).
#[derive(Clone)]
pub struct Server {
	pub(crate) inner: Arc<ServerInner>,
}

impl Server {
	/// Starts a standalone [`ServerBuilder`] (no database or RPC required).
	#[must_use]
	pub fn builder() -> ServerBuilder {
		ServerBuilder::new()
	}

	/// Starts a [`ServerBuilder`] wired to an existing `leptoskit_rpc` server
	/// and its database handle so `#[api]` / `#[rpc::*]` operations execute
	/// through 100% of RPC guards, rate limits, transactions, and receipts.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	#[must_use]
	pub fn from_rpc(rpc: &leptoskit_rpc::server::Server) -> ServerBuilder {
		ServerBuilder::new().rpc(rpc.clone())
	}

	/// Mount path of the Streamable HTTP endpoint (e.g. `"/mcp"`).
	#[must_use]
	pub fn path(&self) -> &str {
		&self.inner.path
	}

	/// Configured authentication mode.
	#[must_use]
	pub fn auth_mode(&self) -> McpAuthMode {
		self.inner.auth_mode
	}

	/// Configured `tools/list` scope visibility.
	#[must_use]
	pub fn scope_visibility(&self) -> McpScopeVisibility {
		self.inner.scope_visibility
	}

	/// Configured hierarchical access levels, if registered.
	#[must_use]
	pub fn level_set(&self) -> Option<&LevelSet> {
		self.inner.levels.as_ref()
	}

	/// Configured domain guide, if registered.
	#[must_use]
	pub fn guide(&self) -> Option<&Guide> {
		self.inner.guide.as_ref()
	}

	/// Audit sink receiving secret-free request records.
	#[must_use]
	pub fn audit_sink(&self) -> &dyn AuditSink {
		self.inner.audit_sink.as_ref()
	}

	/// Opt-in [`EventHub`] for publishing `#[mcp::event]` notifications to
	/// subscribed SSE streams and Standard Webhooks.
	#[must_use]
	pub fn event_hub(&self) -> &EventHub {
		&self.inner.event_hub
	}

	/// Configured [`TaskBackend`] driving async MCP Tasks.
	#[must_use]
	pub fn task_backend(&self) -> &dyn TaskBackend {
		self.inner.task_backend.as_ref()
	}

	/// Returns the [`PatService`] when database-backed PATs are enabled.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	#[must_use]
	pub fn pat_service(&self) -> Option<&crate::pat::PatService> {
		self.inner.pat.as_ref()
	}

	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	pub(crate) fn db(&self) -> Option<&leptoskit_db::Db> {
		self.inner.db.as_ref()
	}

	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	pub(crate) fn rpc_server(&self) -> Option<&leptoskit_rpc::server::Server> {
		self.inner.rpc.as_ref()
	}

	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	pub(crate) fn idp_server(&self) -> Option<&leptoskit_idp::Idp> {
		self.inner.idp.as_ref()
	}

	pub(crate) fn elicitation_sealer(&self) -> &ElicitationSealer {
		&self.inner.elicitation_sealer
	}

	pub(crate) fn shared_task_backend(&self) -> SharedTaskBackend {
		Arc::clone(&self.inner.task_backend)
	}

	pub(crate) fn tasks_enabled(&self) -> bool {
		self.inner.tasks_enabled
	}

	pub(crate) fn apps_enabled(&self) -> bool {
		self.inner.apps_enabled
	}

	pub(crate) fn resolved_apps(&self) -> &[McpApp] {
		&self.inner.apps
	}

	pub(crate) fn find_app(&self, uri: &str) -> Option<&McpApp> {
		self.inner.apps.iter().find(|app| app.uri == uri)
	}

	pub(crate) fn events_enabled(&self) -> bool {
		self.inner.events_enabled
	}

	pub(crate) fn resolved_tools(&self) -> &[ResolvedTool] {
		&self.inner.tools
	}

	pub(crate) fn find_tool(&self, name: &str) -> Option<&ResolvedTool> {
		self.inner.tools.iter().find(|tool| tool.name == name)
	}

	pub(crate) fn resolved_resources(&self) -> &[ResolvedResource] {
		&self.inner.resources
	}

	pub(crate) fn resolved_prompts(&self) -> &[ResolvedPrompt] {
		&self.inner.prompts
	}

	pub(crate) fn find_prompt(&self, name: &str) -> Option<&ResolvedPrompt> {
		self.inner.prompts.iter().find(|prompt| prompt.name == name)
	}

	pub(crate) fn server_info(&self) -> ServerInfo {
		let mut info = ServerInfo::new(&self.inner.name, &self.inner.version);
		info.title.clone_from(&self.inner.title);
		info.description.clone_from(&self.inner.description);
		info.website_url.clone_from(&self.inner.site_url);
		info
	}

	pub(crate) fn capabilities(&self) -> ServerCapabilities {
		let mut caps = ServerCapabilities::default();

		if !self.inner.tools.is_empty() {
			caps.tools = Some(ToolsCapability::default());
		}

		let has_apps = self.inner.apps_enabled && !self.inner.apps.is_empty();

		if !self.inner.resources.is_empty()
			|| has_apps
			|| self
				.inner
				.guide
				.as_ref()
				.is_some_and(|g| g.resource.is_some())
		{
			caps.resources = Some(ResourcesCapability::default());
		}

		if !self.inner.prompts.is_empty()
			|| self
				.inner
				.guide
				.as_ref()
				.is_some_and(|g| g.prompt.is_some())
		{
			caps.prompts = Some(PromptsCapability::default());
		}

		if !self.skill_manifests().is_empty() {
			caps.extensions.insert(
				SKILLS_EXTENSION_ID.to_owned(),
				serde_json::to_value(SkillsCapability::default()).unwrap_or(Value::Null),
			);
		}

		if has_apps {
			caps.extensions
				.insert(UI_EXTENSION_ID.to_owned(), ui_capability_json());
		}

		if self.inner.tasks_enabled && self.inner.tools.iter().any(|tool| tool.task) {
			caps.extensions
				.insert(TASKS_EXTENSION_ID.to_owned(), tasks_capability_json());
		}

		caps
	}

	pub(crate) fn instructions_for(&self, caller: &Caller) -> Option<String> {
		let mut parts = Vec::new();

		if let Some(static_text) = &self.inner.instructions
			&& !static_text.trim().is_empty()
		{
			parts.push(static_text.trim().to_owned());
		}

		if let Some(guide) = &self.inner.guide {
			let rendered = guide.render_instructions(&caller.scopes, self.level_set());

			if !rendered.trim().is_empty() {
				parts.push(rendered);
			}
		}

		if parts.is_empty() {
			None
		} else {
			Some(parts.join("\n\n"))
		}
	}

	/// Builds the complete pure-data [`McpManifest`] describing this compiled
	/// server (consumed by `leptoskit mcp spec` and `leptoskit mcp plugin generate`).
	#[must_use]
	pub fn manifest(&self) -> McpManifest {
		let mut tools: Vec<_> = self
			.inner
			.tools
			.iter()
			.map(ResolvedTool::to_manifest_tool)
			.collect();
		tools.sort_by(|a, b| a.name.cmp(&b.name));

		let resources = self.manifest_resources();

		let mut templates: Vec<_> = self
			.inner
			.resources
			.iter()
			.filter(|res| res.is_template)
			.map(ResolvedResource::to_manifest_template)
			.collect();
		templates.sort_by(|a, b| a.uri_template.cmp(&b.uri_template));

		let mut prompts: Vec<_> = self
			.inner
			.prompts
			.iter()
			.map(ResolvedPrompt::to_manifest_prompt)
			.collect();

		if let Some(guide) = &self.inner.guide
			&& let Some(spec) = &guide.prompt
		{
			prompts.push(crate::manifest::ManifestPrompt {
				name: spec.name.clone(),
				title: guide.title.clone(),
				description: spec.description.clone(),
				arguments: Vec::new(),
				scopes: Vec::new(),
			});
		}
		prompts.sort_by(|a, b| a.name.cmp(&b.name));

		let mut extensions = Vec::new();

		if !self.skill_manifests().is_empty() {
			extensions.push(SKILLS_EXTENSION_ID.to_owned());
		}

		if self.inner.apps_enabled && !self.inner.apps.is_empty() {
			extensions.push(UI_EXTENSION_ID.to_owned());
		}

		if self.inner.tasks_enabled && self.inner.tools.iter().any(|tool| tool.task) {
			extensions.push(TASKS_EXTENSION_ID.to_owned());
		}

		McpManifest {
			manifest_version: MANIFEST_VERSION.to_owned(),
			name: self.inner.name.clone(),
			title: self
				.inner
				.title
				.clone()
				.unwrap_or_else(|| self.inner.name.clone()),
			version: self.inner.version.clone(),
			description: self.inner.description.clone(),
			path: self.inner.path.clone(),
			protocol_version: PROTOCOL_VERSION_LATEST.to_owned(),
			supported_versions: SUPPORTED_PROTOCOL_VERSIONS
				.iter()
				.map(|v| (*v).to_owned())
				.collect(),
			auth_mode: auth_mode_str(self.inner.auth_mode).to_owned(),
			expose: self.inner.expose.as_str().to_owned(),
			levels: self
				.inner
				.levels
				.as_ref()
				.map_or_else(Vec::new, |set| set.levels().to_vec()),
			guide: self.inner.guide.clone(),
			tools,
			resources,
			resource_templates: templates,
			prompts,
			extensions,
			providers: self.inner.provider_metadata.clone(),
		}
	}

	fn manifest_resources(&self) -> Vec<crate::manifest::ManifestResource> {
		let mut resources: Vec<_> = self
			.inner
			.resources
			.iter()
			.filter(|res| !res.is_template)
			.map(ResolvedResource::to_manifest_resource)
			.collect();

		if let Some(guide) = &self.inner.guide
			&& let Some(spec) = &guide.resource
		{
			resources.push(crate::manifest::ManifestResource {
				uri: spec.uri.clone(),
				name: guide.name.clone(),
				title: Some(spec.title.clone()),
				description: guide
					.description
					.clone()
					.unwrap_or_else(|| spec.title.clone()),
				mime_type: Some("text/markdown; charset=utf-8".to_owned()),
				scopes: Vec::new(),
			});
		}

		if self.inner.apps_enabled {
			for app in &self.inner.apps {
				resources.push(crate::manifest::ManifestResource {
					uri: app.uri.clone(),
					name: app.name.clone(),
					title: Some(app.title.clone()),
					description: app.description.clone(),
					mime_type: Some(MCP_APP_MIME_TYPE.to_owned()),
					scopes: app.scopes.clone(),
				});
			}
		}

		resources.sort_by(|a, b| a.uri.cmp(&b.uri));

		resources
	}

	/// Writes [`Self::manifest`] to `LEPTOSKIT_MCP_SPEC_OUT` and exits the
	/// process cleanly when that environment variable is set.
	pub fn export_manifest_if_requested(&self) {
		let Ok(path) = std::env::var(SPEC_OUT_ENV) else {
			return;
		};
		let manifest = self.manifest();

		let json = match manifest.to_json_pretty() {
			Ok(text) => text,
			Err(error) => {
				eprintln!("leptoskit_mcp: failed to serialize manifest: {error}");
				std::process::exit(1);
			}
		};

		if let Err(error) = std::fs::write(&path, json) {
			eprintln!("leptoskit_mcp: failed to write manifest to {path}: {error}");
			std::process::exit(1);
		}

		std::process::exit(0);
	}
}

/// Builder for [`Server`].
#[allow(
	clippy::struct_excessive_bools,
	reason = "independent MCP feature flags mirroring McpConfig"
)]
pub struct ServerBuilder {
	name: String,
	title: Option<String>,
	version: String,
	description: Option<String>,
	instructions: Option<String>,
	path: String,
	site_url: Option<String>,
	resource_metadata_url: Option<String>,
	expose: McpExpose,
	exclude: Vec<String>,
	tags: Vec<String>,
	service: Option<String>,
	auth_mode: McpAuthMode,
	scope_visibility: McpScopeVisibility,
	allowed_origins: Vec<String>,
	max_body_bytes: usize,
	rate_limit_per_minute: u32,
	serve_connect_metadata: bool,
	openai_domain_challenge: Option<String>,
	provider_metadata: BTreeMap<String, Value>,
	levels: Option<LevelSet>,
	guide: Option<Guide>,
	dynamic_tools: Vec<DynamicTool>,
	dynamic_resources: Vec<DynamicResource>,
	dynamic_prompts: Vec<DynamicPrompt>,
	apps_enabled: bool,
	dynamic_apps: Vec<McpApp>,
	tasks_enabled: bool,
	task_backend: Option<SharedTaskBackend>,
	elicitation_sealer: Option<ElicitationSealer>,
	events_enabled: bool,
	event_hub: Option<EventHub>,
	collect_inventory: bool,
	audit_sink: SharedAuditSink,
	bearer_verifier: Option<SharedBearerVerifier>,
	pat_prefix: Option<String>,
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	db: Option<leptoskit_db::Db>,
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	rpc: Option<leptoskit_rpc::server::Server>,
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	idp: Option<leptoskit_idp::Idp>,
}

impl Default for ServerBuilder {
	fn default() -> Self {
		Self::new()
	}
}

impl ServerBuilder {
	/// Creates a new [`ServerBuilder`] with secure defaults (`expose = Annotated`,
	/// `1 MiB` body cap, `120/min` rate limit, empty `Origin` allowlist).
	#[must_use]
	pub fn new() -> Self {
		Self {
			name: "leptoskit-app".to_owned(),
			title: None,
			version: env!("CARGO_PKG_VERSION").to_owned(),
			description: None,
			instructions: None,
			path: "/mcp".to_owned(),
			site_url: None,
			resource_metadata_url: None,
			expose: McpExpose::Annotated,
			exclude: Vec::new(),
			tags: Vec::new(),
			service: None,
			auth_mode: McpAuthMode::Auto,
			scope_visibility: McpScopeVisibility::Filtered,
			allowed_origins: Vec::new(),
			max_body_bytes: leptoskit_config::mcp::DEFAULT_MAX_BODY_BYTES,
			rate_limit_per_minute: leptoskit_config::mcp::DEFAULT_RATE_LIMIT_PER_MINUTE,
			serve_connect_metadata: true,
			openai_domain_challenge: None,
			provider_metadata: BTreeMap::new(),
			levels: None,
			guide: None,
			dynamic_tools: Vec::new(),
			dynamic_resources: Vec::new(),
			dynamic_prompts: Vec::new(),
			apps_enabled: true,
			dynamic_apps: Vec::new(),
			tasks_enabled: true,
			task_backend: None,
			elicitation_sealer: None,
			events_enabled: false,
			event_hub: None,
			collect_inventory: true,
			audit_sink: Arc::new(LogAuditSink),
			bearer_verifier: None,
			pat_prefix: None,
			#[cfg(any(feature = "postgres", feature = "sqlite"))]
			db: None,
			#[cfg(any(feature = "postgres", feature = "sqlite"))]
			rpc: None,
			#[cfg(any(feature = "postgres", feature = "sqlite"))]
			idp: None,
		}
	}

	/// Applies settings from a parsed [`LeptoskitConfig`] (`[app]`, `[mcp]`,
	/// and `[auth]` origin).
	///
	/// # Errors
	///
	/// Returns [`McpError::Config`] if `[mcp]` has invalid settings.
	pub fn from_config(mut self, config: &LeptoskitConfig) -> Result<Self> {
		self.name.clone_from(&config.app.name);
		self.version = config.app.version.to_string();

		if let Some(auth) = &config.auth
			&& let Some(origin) = &auth.origin
		{
			self.site_url = Some(origin.clone());
		}

		if let Some(mcp) = &config.mcp {
			self = self.mcp_config(mcp)?;
		}

		Ok(self)
	}

	/// Applies an explicit [`McpConfig`] table.
	///
	/// # Errors
	///
	/// Returns [`McpError::Config`] if validation fails.
	pub fn mcp_config(mut self, mcp: &McpConfig) -> Result<Self> {
		if let Some(problem) = mcp.problem() {
			return Err(McpError::Config(problem));
		}

		if let Some(name) = &mcp.name {
			self.name.clone_from(name);
		}

		self.title.clone_from(&mcp.title);
		self.description.clone_from(&mcp.description);
		self.instructions.clone_from(&mcp.instructions);
		mcp.path.trim_end_matches('/').clone_into(&mut self.path);

		self.expose = mcp.expose;
		self.exclude.clone_from(&mcp.exclude);
		self.tags.clone_from(&mcp.tags);
		self.auth_mode = mcp.auth;
		self.scope_visibility = mcp.scope_visibility;
		self.allowed_origins.clone_from(&mcp.allowed_origins);
		self.max_body_bytes = mcp.max_body_bytes;
		self.rate_limit_per_minute = mcp.rate_limit_per_minute;

		self.apps_enabled = mcp.apps;
		self.tasks_enabled = mcp.tasks;
		self.events_enabled = mcp.events;
		self.serve_connect_metadata = mcp.serve_connect_metadata;

		if let Some(env_var) = &mcp.providers.openai.domain_challenge_env
			&& let Ok(val) = std::env::var(env_var)
			&& !val.trim().is_empty()
		{
			self.openai_domain_challenge = Some(val.trim().to_owned());
		}

		for (provider, table) in &mcp.providers.extra {
			if let Ok(json_val) = serde_json::to_value(table) {
				self.provider_metadata.insert(provider.clone(), json_val);
			}
		}

		Ok(self)
	}

	/// Sets the server implementation name.
	#[must_use]
	pub fn name(mut self, name: impl Into<String>) -> Self {
		self.name = name.into();
		self
	}

	/// Sets the human-readable server title.
	#[must_use]
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = Some(title.into());
		self
	}

	/// Sets the server version string.
	#[must_use]
	pub fn version(mut self, version: impl Into<String>) -> Self {
		self.version = version.into();
		self
	}

	/// Sets the server description.
	#[must_use]
	pub fn description(mut self, description: impl Into<String>) -> Self {
		self.description = Some(description.into());
		self
	}

	/// Sets static server-level instructions.
	#[must_use]
	pub fn instructions(mut self, instructions: impl Into<String>) -> Self {
		self.instructions = Some(instructions.into());
		self
	}

	/// Sets the HTTP endpoint mount path (default `"/mcp"`).
	#[must_use]
	pub fn path(mut self, path: impl Into<String>) -> Self {
		let path = path.into();
		path.trim_end_matches('/').clone_into(&mut self.path);
		self
	}

	/// Sets the public site URL (used for RFC 9728 `resource_metadata` URLs
	/// and same-origin allowlisting).
	#[must_use]
	pub fn site_url(mut self, site_url: impl Into<String>) -> Self {
		self.site_url = Some(site_url.into().trim_end_matches('/').to_owned());
		self
	}

	/// Sets the exact RFC 9728 protected resource metadata URL that `401`
	/// challenges and step-up errors point to.
	///
	/// Without it the URL is `<site>/.well-known/oauth-protected-resource<path>`.
	/// Set it when another service publishes the metadata, as it does when
	/// `auth = "bearer"` verifies tokens from an external authorization server
	/// that is not reachable on this server's origin.
	#[must_use]
	pub fn resource_metadata_url(mut self, url: impl Into<String>) -> Self {
		self.resource_metadata_url = Some(url.into());
		self
	}

	/// Sets the default RPC exposure policy (`Annotated` | `Scoped` | `Public`).
	#[must_use]
	pub const fn expose(mut self, expose: McpExpose) -> Self {
		self.expose = expose;
		self
	}

	/// Excludes an RPC operation name from exposure.
	#[must_use]
	pub fn exclude(mut self, operation: impl Into<String>) -> Self {
		self.exclude.push(operation.into());
		self
	}

	/// Sets the authentication mode (`Auto` | `Idp` | `Pat` | `IdpAndPat` | `Bearer` | `None`).
	#[must_use]
	pub const fn auth(mut self, auth_mode: McpAuthMode) -> Self {
		self.auth_mode = auth_mode;
		self
	}

	/// Sets `tools/list` scope visibility (`Filtered` or `All`).
	#[must_use]
	pub const fn scope_visibility(mut self, visibility: McpScopeVisibility) -> Self {
		self.scope_visibility = visibility;
		self
	}

	/// Adds an allowed browser `Origin` for `/mcp`.
	#[must_use]
	pub fn allowed_origin(mut self, origin: impl Into<String>) -> Self {
		self.allowed_origins.push(origin.into());
		self
	}

	/// Sets the maximum request body size in bytes (enforced pre-auth -> `413`).
	#[must_use]
	pub const fn max_body_bytes(mut self, bytes: usize) -> Self {
		self.max_body_bytes = bytes;
		self
	}

	/// Sets the per-caller request limit per minute (`0` disables limiting).
	#[must_use]
	pub const fn rate_limit_per_minute(mut self, limit: u32) -> Self {
		self.rate_limit_per_minute = limit;
		self
	}

	/// Sets the `OpenAI` domain verification token served at
	/// `GET /.well-known/openai-apps-challenge`.
	#[must_use]
	pub fn openai_domain_challenge(mut self, token: impl Into<String>) -> Self {
		self.openai_domain_challenge = Some(token.into());
		self
	}

	/// Registers hierarchical access levels declared with [`levels!`](crate::levels!).
	#[must_use]
	pub fn levels<L: AccessLevels>(mut self) -> Self {
		self.levels = Some(LevelSet::from_enum::<L>());
		self
	}

	/// Registers a single-source-of-truth domain [`Guide`].
	#[must_use]
	pub fn guide(mut self, guide: Guide) -> Self {
		self.guide = Some(guide);
		self
	}

	/// Installs a custom secret-free [`AuditSink`].
	#[must_use]
	pub fn audit_sink<S: AuditSink>(mut self, sink: S) -> Self {
		self.audit_sink = Arc::new(sink);
		self
	}

	/// Installs a custom [`BearerVerifier`] for `McpAuthMode::Bearer`.
	#[must_use]
	pub fn bearer_verifier<V: BearerVerifier>(mut self, verifier: V) -> Self {
		self.bearer_verifier = Some(Arc::new(verifier));
		self
	}

	/// Programmatically registers an extensible runtime tool.
	#[must_use]
	pub fn tool(mut self, tool: DynamicTool) -> Self {
		self.dynamic_tools.push(tool);
		self
	}

	/// Programmatically registers an extensible runtime resource or URI template.
	#[must_use]
	pub fn resource(mut self, resource: DynamicResource) -> Self {
		self.dynamic_resources.push(resource);
		self
	}

	/// Programmatically registers an extensible runtime prompt.
	#[must_use]
	pub fn prompt(mut self, prompt: DynamicPrompt) -> Self {
		self.dynamic_prompts.push(prompt);
		self
	}

	/// Enables or disables MCP Apps (`io.modelcontextprotocol/ui`).
	#[must_use]
	pub const fn apps_enabled(mut self, enabled: bool) -> Self {
		self.apps_enabled = enabled;
		self
	}

	/// Registers an interactive [`McpApp`] (`ui://...`) resource.
	#[must_use]
	pub fn app(mut self, app: McpApp) -> Self {
		self.dynamic_apps.push(app);
		self
	}

	/// Shows documents agents write with `leptoskit_agent_ui` in MCP Apps
	/// hosts: registers the widget and the render tool it calls. Link the
	/// tools that return documents with `.ui(views.uri())`.
	#[cfg(feature = "agent-ui")]
	#[must_use]
	pub fn agent_ui(self, views: &crate::agent_ui::AgentUiViews) -> Self {
		self.app(views.app()).tool(views.tool())
	}

	/// Enables or disables MCP Tasks (`io.modelcontextprotocol/tasks`).
	#[must_use]
	pub const fn tasks_enabled(mut self, enabled: bool) -> Self {
		self.tasks_enabled = enabled;
		self
	}

	/// Plugs in a custom [`TaskBackend`] (e.g. database or `#[rpc::job]`-backed).
	#[must_use]
	pub fn task_backend<B: TaskBackend>(mut self, backend: B) -> Self {
		self.task_backend = Some(Arc::new(backend));
		self
	}

	/// Configures the shared HMAC-SHA256 secret used to seal and verify
	/// stateless `2026-07-28` MRTR elicitation continuation tokens across
	/// multiple server replicas.
	#[must_use]
	pub fn elicitation_secret(mut self, secret: impl Into<Vec<u8>>) -> Self {
		self.elicitation_sealer = Some(ElicitationSealer::new(secret));
		self
	}

	/// Installs a custom [`ElicitationSealer`] (with custom secret and TTL).
	#[must_use]
	pub fn elicitation_sealer(mut self, sealer: ElicitationSealer) -> Self {
		self.elicitation_sealer = Some(sealer);
		self
	}

	/// Enables or disables opt-in MCP Events (`GET <path>/events` SSE +
	/// `subscriptions/*` Standard Webhooks).
	#[must_use]
	pub const fn events_enabled(mut self, enabled: bool) -> Self {
		self.events_enabled = enabled;
		self
	}

	/// Supplies an existing [`EventHub`] so application code can publish events
	/// from outside the MCP router.
	#[must_use]
	pub fn event_hub(mut self, hub: EventHub) -> Self {
		self.event_hub = Some(hub);
		self
	}

	/// Controls whether compile-time `inventory` macros (`#[mcp::tool]`,
	/// `#[mcp::resource]`, `#[mcp::prompt]`, `#[mcp::app]`, `#[api]`) are
	/// automatically collected (defaults to `true`).
	#[must_use]
	pub const fn collect_inventory(mut self, collect: bool) -> Self {
		self.collect_inventory = collect;
		self
	}

	/// Attaches a database handle (enabling `cx.db()` and scoped PATs).
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	#[must_use]
	pub fn db(mut self, db: leptoskit_db::Db) -> Self {
		self.db = Some(db);
		self
	}

	/// Attaches an `rpc::server::Server` for bridging `#[api]` operations.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	#[must_use]
	pub fn rpc(mut self, rpc: leptoskit_rpc::server::Server) -> Self {
		self.service = rpc.service_name().map(str::to_owned);
		self.db = Some(rpc.db().clone());
		self.rpc = Some(rpc);
		self
	}

	/// Overrides the token prefix for database-backed Personal Access Tokens
	/// (defaults to `"pat_"`).
	#[must_use]
	pub fn pat_prefix(mut self, prefix: impl Into<String>) -> Self {
		self.pat_prefix = Some(prefix.into());
		self
	}

	/// Attaches `leptoskit_idp::Idp` for OAuth 2.1 access token verification
	/// and RFC 9728 protected resource discovery.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	#[must_use]
	pub fn idp(mut self, idp: &leptoskit_idp::Idp) -> Self {
		self.idp = Some(idp.clone());
		self
	}

	/// Finalizes the [`Server`], collecting all tools, resources, prompts, and
	/// apps and checking for duplicate wire names.
	///
	/// # Errors
	///
	/// Returns [`McpError::Config`] on invalid auth wiring or duplicate names.
	pub fn build(self) -> Result<Server> {
		#[cfg(any(feature = "postgres", feature = "sqlite"))]
		let has_idp = self.idp.is_some();
		#[cfg(not(any(feature = "postgres", feature = "sqlite")))]
		let has_idp = false;

		if self.auth_mode.requires_idp() && !has_idp {
			return Err(McpError::Config(
				"MCP auth mode requires an attached `leptoskit_idp::Idp` via `.idp(&idp)`"
					.to_owned(),
			));
		}

		if matches!(self.auth_mode, McpAuthMode::Bearer) && self.bearer_verifier.is_none() {
			return Err(McpError::Config(
				"MCP auth mode `bearer` requires `.bearer_verifier(...)`".to_owned(),
			));
		}

		#[cfg(not(any(feature = "postgres", feature = "sqlite")))]
		let _ = &self.pat_prefix;
		#[cfg(any(feature = "postgres", feature = "sqlite"))]
		let pat = if self.auth_mode.uses_pat() || self.db.is_some() {
			self.db.as_ref().map(|db| {
				let service = crate::pat::PatService::new(db, self.levels.clone());
				match self.pat_prefix.as_deref() {
					Some(prefix) => service.with_prefix(prefix),
					None => service,
				}
			})
		} else {
			None
		};

		#[cfg(any(feature = "postgres", feature = "sqlite"))]
		if self.auth_mode.uses_pat() && pat.is_none() {
			return Err(McpError::Config(
				"MCP PAT auth mode requires a database handle via `Server::from_rpc` or `.db(db)`"
					.to_owned(),
			));
		}

		let tools = self.collect_all_tools(has_idp)?;
		let resources = self.collect_all_resources();
		let prompts = self.collect_all_prompts();
		let apps = self.collect_all_apps()?;
		let task_backend = self
			.task_backend
			.unwrap_or_else(|| Arc::new(InMemoryTaskBackend::new()));
		let elicitation_sealer = self
			.elicitation_sealer
			.unwrap_or_else(ElicitationSealer::ephemeral);
		let event_hub = self.event_hub.unwrap_or_default();

		Ok(Server {
			inner: Arc::new(ServerInner {
				name: self.name,
				title: self.title,
				version: self.version,
				description: self.description,
				instructions: self.instructions,
				path: if self.path.is_empty() {
					"/mcp".to_owned()
				} else {
					self.path
				},

				site_url: self.site_url,
				resource_metadata_url: self.resource_metadata_url,
				expose: self.expose,
				auth_mode: self.auth_mode,
				scope_visibility: self.scope_visibility,
				allowed_origins: self.allowed_origins,
				max_body_bytes: self.max_body_bytes,
				rate_limit_per_minute: self.rate_limit_per_minute,
				serve_connect_metadata: self.serve_connect_metadata,
				openai_domain_challenge: self.openai_domain_challenge,
				provider_metadata: self.provider_metadata,
				levels: self.levels,
				guide: self.guide,
				tools,
				resources,
				prompts,
				apps_enabled: self.apps_enabled,
				apps,
				tasks_enabled: self.tasks_enabled,
				task_backend,
				elicitation_sealer,
				events_enabled: self.events_enabled,
				event_hub,
				audit_sink: self.audit_sink,
				bearer_verifier: self.bearer_verifier,
				rate_limiter: CallerRateLimiter::default(),
				#[cfg(any(feature = "postgres", feature = "sqlite"))]
				db: self.db,
				#[cfg(any(feature = "postgres", feature = "sqlite"))]
				rpc: self.rpc,
				#[cfg(any(feature = "postgres", feature = "sqlite"))]
				idp: self.idp,
				#[cfg(any(feature = "postgres", feature = "sqlite"))]
				pat,
			}),
		})
	}

	fn collect_all_tools(&self, has_idp: bool) -> Result<Vec<ResolvedTool>> {
		let mut by_name: BTreeMap<String, ResolvedTool> = BTreeMap::new();

		if self.collect_inventory {
			let policy = RpcExposurePolicy {
				expose: self.expose,
				exclude: &self.exclude,
				tags: &self.tags,
				auth_mode: self.auth_mode,
				has_idp,
				service: self.service.as_deref(),
			};

			for tool in collect_rpc_tools(&policy) {
				insert_unique_tool(&mut by_name, tool)?;
			}

			for desc in inventory::iter::<StandaloneToolDescriptor>() {
				if self.exclude.iter().any(|name| name == desc.name) {
					continue;
				}

				let resolved = resolve_standalone_tool(desc, self.auth_mode, has_idp);

				insert_unique_tool(&mut by_name, resolved)?;
			}
		}

		for dyn_tool in &self.dynamic_tools {
			let resolved = resolve_dynamic_tool(dyn_tool.clone(), self.auth_mode, has_idp);
			insert_unique_tool(&mut by_name, resolved)?;
		}

		Ok(by_name.into_values().collect())
	}

	fn collect_all_resources(&self) -> Vec<ResolvedResource> {
		let mut out = Vec::new();

		if self.collect_inventory {
			for desc in inventory::iter::<ResourceDescriptor>() {
				let handler = desc.handler;
				out.push(ResolvedResource {
					uri: desc.uri.to_owned(),
					is_template: desc.is_template,
					name: desc.name.to_owned(),
					title: desc.title.map(str::to_owned),
					description: desc.description.to_owned(),
					mime_type: desc.mime_type.map(str::to_owned),
					scopes: desc.scopes.iter().map(|s| (*s).to_owned()).collect(),
					cache_ttl_ms: desc.cache_ttl_ms,
					handler: Arc::new(move |cx, params| handler(cx, params)),
				});
			}
		}

		for dyn_res in &self.dynamic_resources {
			let is_template = dyn_res.uri.contains('{') && dyn_res.uri.contains('}');
			out.push(ResolvedResource {
				uri: dyn_res.uri.clone(),
				is_template,
				name: dyn_res.name.clone(),
				title: dyn_res.title.clone(),
				description: dyn_res.description.clone(),
				mime_type: dyn_res.mime_type.clone(),
				scopes: dyn_res.scopes.clone(),
				cache_ttl_ms: dyn_res.cache_ttl_ms,
				handler: Arc::clone(&dyn_res.handler),
			});
		}

		out
	}

	fn collect_all_prompts(&self) -> Vec<ResolvedPrompt> {
		let mut out = Vec::new();

		if self.collect_inventory {
			for desc in inventory::iter::<PromptDescriptor>() {
				let handler = desc.handler;
				out.push(ResolvedPrompt {
					name: desc.name.to_owned(),
					title: desc.title.map(str::to_owned),
					description: desc.description.to_owned(),
					arguments: desc
						.arguments
						.iter()
						.map(|arg| crate::protocol::PromptArgument {
							name: arg.name.to_owned(),
							description: (!arg.description.is_empty())
								.then(|| arg.description.to_owned()),
							required: arg.required,
						})
						.collect(),
					scopes: desc.scopes.iter().map(|s| (*s).to_owned()).collect(),
					handler: Arc::new(move |cx, args| handler(cx, args)),
				});
			}
		}

		for dyn_prompt in &self.dynamic_prompts {
			out.push(ResolvedPrompt {
				name: dyn_prompt.name.clone(),
				title: dyn_prompt.title.clone(),
				description: dyn_prompt.description.clone(),
				arguments: dyn_prompt.arguments.clone(),
				scopes: dyn_prompt.scopes.clone(),
				handler: Arc::clone(&dyn_prompt.handler),
			});
		}

		out
	}

	fn collect_all_apps(&self) -> Result<Vec<McpApp>> {
		let mut by_uri: BTreeMap<String, McpApp> = BTreeMap::new();

		if self.collect_inventory {
			for desc in inventory::iter::<AppDescriptor>() {
				let mut app = (desc.build)();

				if app.uri.is_empty() {
					desc.uri.clone_into(&mut app.uri);
				}

				if app.description.is_empty() && !desc.description.is_empty() {
					desc.description.clone_into(&mut app.description);
				}

				if let Some(scope) = desc.scope
					&& !app.scopes.iter().any(|existing| existing == scope)
				{
					app.scopes.push(scope.to_owned());
				}
				insert_unique_app(&mut by_uri, app)?;
			}
		}

		for app in &self.dynamic_apps {
			insert_unique_app(&mut by_uri, app.clone())?;
		}

		Ok(by_uri.into_values().collect())
	}
}

fn insert_unique_app(map: &mut BTreeMap<String, McpApp>, app: McpApp) -> Result<()> {
	if map.contains_key(&app.uri) {
		return Err(McpError::Config(format!(
			"duplicate MCP app URI `{}`",
			app.uri
		)));
	}

	map.insert(app.uri.clone(), app);
	Ok(())
}

fn insert_unique_tool(map: &mut BTreeMap<String, ResolvedTool>, tool: ResolvedTool) -> Result<()> {
	if map.contains_key(&tool.name) {
		return Err(McpError::Config(format!(
			"duplicate MCP tool name `{}`",
			tool.name
		)));
	}

	map.insert(tool.name.clone(), tool);
	Ok(())
}

const fn auth_mode_str(mode: McpAuthMode) -> &'static str {
	match mode {
		McpAuthMode::Auto => "auto",
		McpAuthMode::Idp => "idp",
		McpAuthMode::Pat => "pat",
		McpAuthMode::IdpAndPat => "idp_and_pat",
		McpAuthMode::Bearer => "bearer",
		McpAuthMode::None => "none",
	}
}

/// Spec-export helpers called at the start of `main()` before opening
/// databases or reading secrets.
pub mod spec {
	use super::Server;
	use super::ServerBuilder;
	use crate::manifest::SPEC_OUT_ENV;

	/// Exports the inventory-collected [`McpManifest`](crate::McpManifest) to
	/// `LEPTOSKIT_MCP_SPEC_OUT` and exits `0` when that environment variable is
	/// set; otherwise does nothing.
	///
	/// For manifests that include custom [`Guide`](crate::Guide),
	/// [`AccessLevels`](crate::AccessLevels), or `[mcp]` settings from
	/// `leptoskit.toml`, call [`Server::export_manifest_if_requested`] after
	/// building your `Server` or pass a builder to
	/// [`export_with_if_requested`].
	pub fn export_if_requested() {
		if std::env::var_os(SPEC_OUT_ENV).is_none() {
			return;
		}

		if let Ok(server) = ServerBuilder::new().build() {
			server.export_manifest_if_requested();
		}
	}

	/// Exports the manifest produced by `configure(ServerBuilder::new())` when
	/// `LEPTOSKIT_MCP_SPEC_OUT` is set, then exits `0`.
	pub fn export_with_if_requested(configure: impl FnOnce(ServerBuilder) -> ServerBuilder) {
		if std::env::var_os(SPEC_OUT_ENV).is_none() {
			return;
		}

		match configure(Server::builder()).build() {
			Ok(server) => server.export_manifest_if_requested(),
			Err(error) => {
				eprintln!("leptoskit_mcp: failed to build server for spec export: {error}");
				std::process::exit(1);
			}
		}
	}
}
