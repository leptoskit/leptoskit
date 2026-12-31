//! Compile-time (`inventory`) and programmatic runtime registries for MCP
//! tools, resources, and prompts.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::str::FromStr;
use std::sync::Arc;

use leptoskit_config::McpAuthMode;
use leptoskit_config::McpExpose;
use leptoskit_rpc::spec::AgentEffect;
use leptoskit_rpc::spec::ApiFnDescriptor;
use leptoskit_rpc::spec::ApiKind;
use schemars::JsonSchema;
use schemars::SchemaGenerator;
use schemars::generate::SchemaSettings;
use serde::de::DeserializeOwned;
use serde_json::Map;
use serde_json::Value;

use crate::context::PromptCx;
use crate::context::ResourceCx;
use crate::context::ToolCx;
use crate::error::McpError;
use crate::error::Result;
use crate::manifest::ManifestPrompt;
use crate::manifest::ManifestResource;
use crate::manifest::ManifestResourceTemplate;
use crate::manifest::ManifestTool;
use crate::manifest::ToolSource;
use crate::protocol::CallToolResult;
use crate::protocol::Prompt;
use crate::protocol::PromptArgument;
use crate::protocol::PromptMessages;
use crate::protocol::Resource;
use crate::protocol::ResourceContent;
use crate::protocol::ResourceTemplate;
use crate::protocol::ReviewClass;
use crate::protocol::SecurityScheme;
use crate::protocol::Tool;
use crate::protocol::ToolAnnotations;

/// Boxed future returned by standalone/dynamic MCP tool handlers.
pub type BoxToolFuture = Pin<Box<dyn Future<Output = Result<CallToolResult>> + Send>>;

/// Boxed future returned by MCP resource handlers.
pub type BoxResourceFuture = Pin<Box<dyn Future<Output = Result<ResourceContent>> + Send>>;

/// Boxed future returned by MCP prompt handlers.
pub type BoxPromptFuture = Pin<Box<dyn Future<Output = Result<PromptMessages>> + Send>>;

/// Handler function pointer emitted by standalone `#[mcp::tool]`.
pub type ToolHandlerFn = fn(ToolCx, Value) -> BoxToolFuture;

/// Handler function pointer emitted by `#[mcp::resource]`.
pub type ResourceHandlerFn = fn(ResourceCx, BTreeMap<String, String>) -> BoxResourceFuture;

/// Handler function pointer emitted by `#[mcp::prompt]`.
pub type PromptHandlerFn = fn(PromptCx, BTreeMap<String, String>) -> BoxPromptFuture;

/// Overlay submitted by `#[mcp::tool]` or `#[mcp::hidden]` when stacked above
/// an `#[api]` / `#[rpc::*]` operation.
#[derive(Debug)]
pub struct RpcToolOverlay {
	/// Underlying RPC operation name.
	pub rpc_name: &'static str,
	/// `module_path!()` at the declaration site.
	pub module_path: &'static str,
	/// `true` when produced by `#[mcp::hidden]`.
	pub hidden: bool,
	/// Optional MCP wire name overriding `rpc_name`.
	pub tool_name: Option<&'static str>,
	/// Optional display title.
	pub title: Option<&'static str>,
	/// Optional description overriding the RPC doc comment.
	pub description: Option<&'static str>,
	/// Explicit `readOnlyHint` override.
	pub read_only: Option<bool>,
	/// Explicit `destructiveHint` override.
	pub destructive: Option<bool>,
	/// Explicit `idempotentHint` override.
	pub idempotent: Option<bool>,
	/// Explicit `openWorldHint` override.
	pub open_world: Option<bool>,
	/// Optional MRTR confirmation message template.
	pub confirm: Option<&'static str>,
	/// Optional MCP Apps `ui://` resource URI.
	pub ui: Option<&'static str>,
	/// Whether to run as an async MCP Task (`#[rpc::job]`).
	pub task: bool,
	/// Additional scopes required beyond `#[api(scope = ...)]`.
	pub scopes: &'static [&'static str],
	/// Optional cache TTL hint in milliseconds.
	pub cache_ttl_ms: Option<u64>,
	/// Optional explicit Meta Muse review class (`"read"`, `"write"`, `"sensitive_write"`).
	pub review_class: Option<&'static str>,
	/// Whether `#[deprecated]` is on the function.
	pub deprecated: bool,
}

inventory::collect!(RpcToolOverlay);

/// Descriptor submitted by a standalone `#[mcp::tool]` function.
pub struct StandaloneToolDescriptor {
	/// Wire tool name.
	pub name: &'static str,
	/// `module_path!()` at the declaration site.
	pub module_path: &'static str,
	/// Optional display title.
	pub title: Option<&'static str>,
	/// Tool description.
	pub description: &'static str,
	/// Generates the tool's JSON Schema input object.
	pub input_schema: fn() -> Value,
	/// Explicit `readOnlyHint`.
	pub read_only: Option<bool>,
	/// Explicit `destructiveHint`.
	pub destructive: Option<bool>,
	/// Explicit `idempotentHint`.
	pub idempotent: Option<bool>,
	/// Explicit `openWorldHint`.
	pub open_world: Option<bool>,
	/// Optional MRTR confirmation message template.
	pub confirm: Option<&'static str>,
	/// Optional MCP Apps `ui://` resource URI.
	pub ui: Option<&'static str>,
	/// Whether this tool runs as an async MCP Task.
	pub task: bool,
	/// Required scopes.
	pub scopes: &'static [&'static str],
	/// Optional cache TTL hint in milliseconds.
	pub cache_ttl_ms: Option<u64>,
	/// Optional explicit review class.
	pub review_class: Option<&'static str>,
	/// Whether `#[deprecated]` is on the function.
	pub deprecated: bool,
	/// Async handler function.
	pub handler: ToolHandlerFn,
}

inventory::collect!(StandaloneToolDescriptor);

/// Descriptor submitted by `#[mcp::resource]`.
pub struct ResourceDescriptor {
	/// Static URI or `{param}` URI template.
	pub uri: &'static str,
	/// `true` when `uri` contains `{param}` template variables.
	pub is_template: bool,
	/// Machine name.
	pub name: &'static str,
	/// Optional display title.
	pub title: Option<&'static str>,
	/// Description.
	pub description: &'static str,
	/// Optional MIME type.
	pub mime_type: Option<&'static str>,
	/// Required scopes.
	pub scopes: &'static [&'static str],
	/// Optional cache TTL hint in milliseconds.
	pub cache_ttl_ms: Option<u64>,
	/// Async handler function.
	pub handler: ResourceHandlerFn,
}

inventory::collect!(ResourceDescriptor);

/// Descriptor for one argument of `#[mcp::prompt]`.
#[derive(Debug, Clone, Copy)]
pub struct PromptArgDescriptor {
	/// Argument name.
	pub name: &'static str,
	/// Argument description.
	pub description: &'static str,
	/// Whether the argument is required.
	pub required: bool,
}

/// Descriptor submitted by `#[mcp::prompt]`.
pub struct PromptDescriptor {
	/// Wire prompt name.
	pub name: &'static str,
	/// Optional display title.
	pub title: Option<&'static str>,
	/// Prompt description.
	pub description: &'static str,
	/// Declared prompt arguments.
	pub arguments: &'static [PromptArgDescriptor],
	/// Required scopes.
	pub scopes: &'static [&'static str],
	/// Async handler function.
	pub handler: PromptHandlerFn,
}

inventory::collect!(PromptDescriptor);

/// Programmatic (runtime-registered) MCP tool for extensible/plugin use cases.
#[derive(Clone)]
pub struct DynamicTool {
	/// Wire tool name.
	pub name: String,
	/// Optional display title.
	pub title: Option<String>,
	/// Tool description.
	pub description: String,
	/// JSON Schema for tool arguments. Arguments that do not fit it are
	/// refused before the handler or a confirmation; see [`Self::new`].
	pub input_schema: Value,
	/// Optional JSON Schema for structured output.
	pub output_schema: Option<Value>,
	/// MCP annotations.
	pub annotations: ToolAnnotations,
	/// Required scopes.
	pub scopes: Vec<String>,
	/// Review classification.
	pub review_class: ReviewClass,
	/// Optional confirmation message.
	pub confirm: Option<String>,
	/// Optional MCP Apps `ui://` resource URI.
	pub ui: Option<String>,
	/// Who may call this tool: the model, an MCP App, or both (the default).
	pub visibility: ToolVisibility,
	/// Whether this tool runs as an asynchronous MCP Task (SEP-2663).
	pub task: bool,
	/// Async handler closure.
	pub handler: Arc<dyn Fn(ToolCx, Value) -> BoxToolFuture + Send + Sync>,
}

impl DynamicTool {
	/// Creates a new programmatic tool with a JSON Schema and async handler.
	///
	/// The handler only runs with arguments that fit the schema's types,
	/// required and additional properties, `enum` and `const` values,
	/// numeric ranges, and lengths of text and lists, also inside nested
	/// objects, lists, and `#/$defs`. Otherwise the agent gets a tool error
	/// that names the first problem, and can correct its call. Other
	/// keywords, such as `pattern`, `format`, and `anyOf`, are for the
	/// handler to check.
	pub fn new<F, Fut>(
		name: impl Into<String>,
		description: impl Into<String>,
		input_schema: Value,
		handler: F,
	) -> Self
	where
		F: Fn(ToolCx, Value) -> Fut + Send + Sync + 'static,
		Fut: Future<Output = Result<CallToolResult>> + Send + 'static,
	{
		Self {
			name: name.into(),
			title: None,
			description: description.into(),
			input_schema,
			output_schema: None,
			annotations: ToolAnnotations::default(),
			scopes: Vec::new(),
			review_class: ReviewClass::Write,
			confirm: None,
			ui: None,
			visibility: ToolVisibility::ModelAndApp,
			task: false,
			handler: Arc::new(move |cx, args| Box::pin(handler(cx, args))),
		}
	}

	/// Sets a human-readable display title.
	#[must_use]
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = Some(title.into());
		self
	}

	/// Marks this tool read-only (`readOnlyHint: true`, `ReviewClass::Read`).
	#[must_use]
	pub const fn read_only(mut self) -> Self {
		self.annotations.read_only_hint = Some(true);
		self.annotations.destructive_hint = Some(false);
		self.annotations.idempotent_hint = Some(true);
		self.review_class = ReviewClass::Read;
		self
	}

	/// Marks this tool destructive (`destructiveHint: true`, `ReviewClass::SensitiveWrite`).
	#[must_use]
	pub const fn destructive(mut self) -> Self {
		self.annotations.read_only_hint = Some(false);
		self.annotations.destructive_hint = Some(true);
		self.review_class = ReviewClass::SensitiveWrite;
		self
	}

	/// Requires explicit MRTR confirmation with `message` on `2026-07-28`
	/// clients (and sets `destructiveHint: true` for legacy clients).
	#[must_use]
	pub fn confirm(mut self, message: impl Into<String>) -> Self {
		self.confirm = Some(message.into());
		self.annotations.destructive_hint.get_or_insert(true);
		self
	}

	/// Links this tool to an interactive MCP App (`ui://...`) resource.
	#[must_use]
	pub fn ui(mut self, uri: impl Into<String>) -> Self {
		self.ui = Some(uri.into());
		self
	}

	/// Sets who may call this tool. [`ToolVisibility::App`] keeps it out of
	/// the model's tool list in MCP Apps hosts, for a tool only a widget
	/// calls, such as one that draws the widget again.
	#[must_use]
	pub const fn visibility(mut self, visibility: ToolVisibility) -> Self {
		self.visibility = visibility;
		self
	}

	/// Runs this tool asynchronously via MCP Tasks (`io.modelcontextprotocol/tasks`).
	#[must_use]
	pub const fn as_task(mut self, enabled: bool) -> Self {
		self.task = enabled;
		self
	}

	/// Requires `scope` to call this tool.
	#[must_use]
	pub fn scope(mut self, scope: impl Into<String>) -> Self {
		self.scopes.push(scope.into());
		self
	}
}

/// Who may call a tool in an MCP Apps host (`_meta.ui.visibility`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ToolVisibility {
	/// The model and MCP Apps widgets (the default, sent as nothing).
	#[default]
	ModelAndApp,
	/// Only the model: widgets cannot call it.
	Model,
	/// Only MCP Apps widgets on this server: hosts leave it out of the
	/// model's tool list. Hosts without MCP Apps still list it, so it must
	/// be safe for a model to call.
	App,
}

impl ToolVisibility {
	/// The `_meta.ui.visibility` list, or `None` for the default.
	#[must_use]
	pub const fn wire(self) -> Option<&'static [&'static str]> {
		match self {
			Self::ModelAndApp => None,
			Self::Model => Some(&["model"]),
			Self::App => Some(&["app"]),
		}
	}
}

/// Programmatic (runtime-registered) MCP resource or URI template.
#[derive(Clone)]
pub struct DynamicResource {
	/// Static URI or `{param}` URI template.
	pub uri: String,
	/// Machine name.
	pub name: String,
	/// Optional display title.
	pub title: Option<String>,
	/// Description.
	pub description: String,
	/// Optional MIME type.
	pub mime_type: Option<String>,
	/// Required scopes.
	pub scopes: Vec<String>,
	/// Optional cache TTL hint in milliseconds.
	pub cache_ttl_ms: Option<u64>,
	/// Async handler closure.
	pub handler:
		Arc<dyn Fn(ResourceCx, BTreeMap<String, String>) -> BoxResourceFuture + Send + Sync>,
}

impl DynamicResource {
	/// Creates a programmatic resource (static URI or `{param}` template).
	pub fn new<F, Fut>(
		uri: impl Into<String>,
		name: impl Into<String>,
		description: impl Into<String>,
		handler: F,
	) -> Self
	where
		F: Fn(ResourceCx, BTreeMap<String, String>) -> Fut + Send + Sync + 'static,
		Fut: Future<Output = Result<ResourceContent>> + Send + 'static,
	{
		Self {
			uri: uri.into(),
			name: name.into(),
			title: None,
			description: description.into(),
			mime_type: None,
			scopes: Vec::new(),
			cache_ttl_ms: None,
			handler: Arc::new(move |cx, params| Box::pin(handler(cx, params))),
		}
	}

	/// Sets the MIME type.
	#[must_use]
	pub fn mime_type(mut self, mime_type: impl Into<String>) -> Self {
		self.mime_type = Some(mime_type.into());
		self
	}

	/// Requires `scope` to read this resource.
	#[must_use]
	pub fn scope(mut self, scope: impl Into<String>) -> Self {
		self.scopes.push(scope.into());
		self
	}
}

/// Programmatic (runtime-registered) MCP prompt.
#[derive(Clone)]
pub struct DynamicPrompt {
	/// Wire prompt name.
	pub name: String,
	/// Optional display title.
	pub title: Option<String>,
	/// Prompt description.
	pub description: String,
	/// Declared arguments.
	pub arguments: Vec<PromptArgument>,
	/// Required scopes.
	pub scopes: Vec<String>,
	/// Async handler closure.
	pub handler: Arc<dyn Fn(PromptCx, BTreeMap<String, String>) -> BoxPromptFuture + Send + Sync>,
}

impl DynamicPrompt {
	/// Creates a programmatic prompt.
	pub fn new<F, Fut>(name: impl Into<String>, description: impl Into<String>, handler: F) -> Self
	where
		F: Fn(PromptCx, BTreeMap<String, String>) -> Fut + Send + Sync + 'static,
		Fut: Future<Output = Result<PromptMessages>> + Send + 'static,
	{
		Self {
			name: name.into(),
			title: None,
			description: description.into(),
			arguments: Vec::new(),
			scopes: Vec::new(),
			handler: Arc::new(move |cx, args| Box::pin(handler(cx, args))),
		}
	}

	/// Adds a declared argument to the prompt.
	#[must_use]
	pub fn argument(
		mut self,
		name: impl Into<String>,
		description: impl Into<String>,
		required: bool,
	) -> Self {
		self.arguments.push(PromptArgument {
			name: name.into(),
			description: Some(description.into()),
			required,
		});
		self
	}

	/// Requires `scope` to retrieve this prompt.
	#[must_use]
	pub fn scope(mut self, scope: impl Into<String>) -> Self {
		self.scopes.push(scope.into());
		self
	}
}

/// Resolved executable tool held inside `Server`.
#[derive(Clone)]
pub(crate) struct ResolvedTool {
	pub name: String,
	pub title: Option<String>,
	pub description: String,
	pub input_schema: Value,
	pub output_schema: Option<Value>,
	pub annotations: ToolAnnotations,
	pub security_schemes: Vec<SecurityScheme>,
	pub scopes: Vec<String>,
	pub review_class: ReviewClass,
	pub confirm: Option<String>,
	pub ui: Option<String>,
	pub visibility: ToolVisibility,
	pub task: bool,
	pub deprecated: bool,
	pub source: ToolSource,
	/// Whether `input_schema` is checked before the tool runs. The other
	/// tools decode their arguments into the types their schema comes from.
	pub check_arguments: bool,
	pub executor: ToolExecutor,
}

#[derive(Clone)]
pub(crate) enum ToolExecutor {
	Rpc { rpc_name: String, shared: bool },
	Handler(Arc<dyn Fn(ToolCx, Value) -> BoxToolFuture + Send + Sync>),
}

impl ResolvedTool {
	pub(crate) fn to_wire_tool(&self) -> Tool {
		let mut meta = Map::new();
		let mut ui_meta = Map::new();

		if let Some(ui) = &self.ui {
			ui_meta.insert("resourceUri".to_owned(), Value::String(ui.clone()));
			meta.insert("ui/resourceUri".to_owned(), Value::String(ui.clone()));
		}

		if let Some(visibility) = self.visibility.wire() {
			ui_meta.insert("visibility".to_owned(), serde_json::json!(visibility));
		}

		if !ui_meta.is_empty() {
			meta.insert("ui".to_owned(), Value::Object(ui_meta));
		}

		if self.task {
			meta.insert(
				crate::protocol::TASKS_EXTENSION_ID.to_owned(),
				serde_json::json!({ "supported": true }),
			);
		}

		Tool {
			name: self.name.clone(),
			title: self.title.clone(),
			description: (!self.description.is_empty()).then(|| self.description.clone()),
			input_schema: self.input_schema.clone(),
			output_schema: self.output_schema.clone(),
			annotations: Some(self.annotations.clone()),
			security_schemes: self.security_schemes.clone(),
			icons: None,
			meta: (!meta.is_empty()).then_some(meta),
		}
	}

	pub(crate) fn to_manifest_tool(&self) -> ManifestTool {
		ManifestTool {
			name: self.name.clone(),
			title: self.title.clone(),
			description: self.description.clone(),
			input_schema: self.input_schema.clone(),
			output_schema: self.output_schema.clone(),
			annotations: self.annotations.clone(),
			security_schemes: self.security_schemes.clone(),
			scopes: self.scopes.clone(),
			review_class: self.review_class,
			confirm: self.confirm.clone(),
			ui: self.ui.clone(),
			task: self.task,
			deprecated: self.deprecated,
			source: self.source,
		}
	}
}

/// Resolved executable resource held inside `Server`.
#[derive(Clone)]
pub(crate) struct ResolvedResource {
	pub uri: String,
	pub is_template: bool,
	pub name: String,
	pub title: Option<String>,
	pub description: String,
	pub mime_type: Option<String>,
	pub scopes: Vec<String>,
	pub cache_ttl_ms: Option<u64>,
	pub handler:
		Arc<dyn Fn(ResourceCx, BTreeMap<String, String>) -> BoxResourceFuture + Send + Sync>,
}

impl ResolvedResource {
	pub(crate) fn to_wire_resource(&self) -> Resource {
		Resource {
			uri: self.uri.clone(),
			name: self.name.clone(),
			title: self.title.clone(),
			description: (!self.description.is_empty()).then(|| self.description.clone()),
			mime_type: self.mime_type.clone(),
			size: None,
		}
	}

	pub(crate) fn to_wire_template(&self) -> ResourceTemplate {
		ResourceTemplate {
			uri_template: self.uri.clone(),
			name: self.name.clone(),
			title: self.title.clone(),
			description: (!self.description.is_empty()).then(|| self.description.clone()),
			mime_type: self.mime_type.clone(),
		}
	}

	pub(crate) fn to_manifest_resource(&self) -> ManifestResource {
		ManifestResource {
			uri: self.uri.clone(),
			name: self.name.clone(),
			title: self.title.clone(),
			description: self.description.clone(),
			mime_type: self.mime_type.clone(),
			scopes: self.scopes.clone(),
		}
	}

	pub(crate) fn to_manifest_template(&self) -> ManifestResourceTemplate {
		ManifestResourceTemplate {
			uri_template: self.uri.clone(),
			name: self.name.clone(),
			title: self.title.clone(),
			description: self.description.clone(),
			mime_type: self.mime_type.clone(),
			scopes: self.scopes.clone(),
		}
	}
}

/// Resolved executable prompt held inside `Server`.
#[derive(Clone)]
pub(crate) struct ResolvedPrompt {
	pub name: String,
	pub title: Option<String>,
	pub description: String,
	pub arguments: Vec<PromptArgument>,
	pub scopes: Vec<String>,
	pub handler: Arc<dyn Fn(PromptCx, BTreeMap<String, String>) -> BoxPromptFuture + Send + Sync>,
}

impl ResolvedPrompt {
	pub(crate) fn to_wire_prompt(&self) -> Prompt {
		Prompt {
			name: self.name.clone(),
			title: self.title.clone(),
			description: (!self.description.is_empty()).then(|| self.description.clone()),
			arguments: self.arguments.clone(),
		}
	}

	pub(crate) fn to_manifest_prompt(&self) -> ManifestPrompt {
		ManifestPrompt {
			name: self.name.clone(),
			title: self.title.clone(),
			description: self.description.clone(),
			arguments: self.arguments.clone(),
			scopes: self.scopes.clone(),
		}
	}
}

/// Parameters controlling how `#[api]` operations are selected into MCP tools.
pub(crate) struct RpcExposurePolicy<'a> {
	pub expose: McpExpose,
	pub exclude: &'a [String],
	pub tags: &'a [String],
	pub auth_mode: McpAuthMode,
	pub has_idp: bool,
	pub service: Option<&'a str>,
}

/// Collects RPC-backed MCP tools from `leptoskit_rpc::spec::ApiFnDescriptor`
/// and `RpcToolOverlay` inventory entries.
pub(crate) fn collect_rpc_tools(policy: &RpcExposurePolicy<'_>) -> Vec<ResolvedTool> {
	let overlays: BTreeMap<_, _> = inventory::iter::<RpcToolOverlay>()
		.map(|overlay| ((overlay.module_path, overlay.rpc_name), overlay))
		.collect();

	let mut tools = Vec::new();

	for descriptor in inventory::iter::<ApiFnDescriptor>() {
		if !descriptor.rpc_operation || descriptor.service != policy.service {
			continue;
		}

		let overlay = overlays
			.get(&(descriptor.module_path, descriptor.name))
			.copied();

		if !should_expose_rpc(descriptor, overlay, policy) {
			continue;
		}

		tools.push(build_rpc_tool(descriptor, overlay, policy));
	}

	tools
}

fn should_expose_rpc(
	descriptor: &ApiFnDescriptor,
	overlay: Option<&RpcToolOverlay>,
	policy: &RpcExposurePolicy<'_>,
) -> bool {
	if overlay.is_some_and(|item| item.hidden) {
		return false;
	}

	if policy.exclude.iter().any(|name| {
		name == descriptor.name || overlay.and_then(|o| o.tool_name) == Some(name.as_str())
	}) {
		return false;
	}
	if descriptor.agent.is_some_and(|agent| !agent.mcp) {
		return false;
	}

	// Keep the legacy overlay opt-in. Shared operations respect tag filters.
	if descriptor.agent.is_none() && overlay.is_some() {
		return true;
	}

	if descriptor.internal {
		return false;
	}

	if !policy.tags.is_empty()
		&& !descriptor
			.tags
			.iter()
			.any(|tag| policy.tags.iter().any(|wanted| wanted == tag))
	{
		return false;
	}

	match policy.expose {
		McpExpose::Annotated => descriptor.agent.is_some(),
		McpExpose::Scoped => !descriptor.scopes.is_empty(),
		McpExpose::Public => true,
	}
}

fn build_rpc_tool(
	descriptor: &ApiFnDescriptor,
	overlay: Option<&RpcToolOverlay>,
	policy: &RpcExposurePolicy<'_>,
) -> ResolvedTool {
	let name = overlay
		.and_then(|o| o.tool_name)
		.unwrap_or(descriptor.name)
		.to_owned();
	let title = overlay.and_then(|o| o.title).map(str::to_owned);
	let description = overlay
		.and_then(|o| o.description)
		.map_or_else(|| descriptor.docs.trim().to_owned(), str::to_owned);

	let mut scopes: Vec<String> = descriptor.scopes.iter().map(|s| (*s).to_owned()).collect();

	if let Some(ov) = overlay {
		for extra in ov.scopes {
			if !scopes.iter().any(|existing| existing == extra) {
				scopes.push((*extra).to_owned());
			}
		}
	}

	let mut annotations = derive_rpc_annotations(descriptor.kind, title.clone(), overlay);
	if let Some(agent) = descriptor.agent {
		annotations.read_only_hint = Some(agent.effect == AgentEffect::Read);
		annotations.destructive_hint = Some(agent.effect == AgentEffect::Destructive);
	}
	let review_class = derive_review_class(&annotations, overlay.and_then(|o| o.review_class));
	let security_schemes = build_security_schemes(&scopes, policy.auth_mode, policy.has_idp);

	ResolvedTool {
		name,
		title,
		description,
		input_schema: build_rpc_input_schema(descriptor),
		output_schema: Some(build_rpc_output_schema(descriptor)),
		annotations,
		security_schemes,
		scopes,
		review_class,
		confirm: descriptor
			.agent
			.and_then(|a| a.confirm)
			.or_else(|| overlay.and_then(|o| o.confirm))
			.map(str::to_owned),
		ui: overlay.and_then(|o| o.ui).map(str::to_owned),
		visibility: ToolVisibility::ModelAndApp,
		task: overlay.is_some_and(|o| o.task),
		deprecated: descriptor.deprecated || overlay.is_some_and(|o| o.deprecated),
		source: ToolSource::Rpc,
		check_arguments: false,
		executor: ToolExecutor::Rpc {
			rpc_name: descriptor.name.to_owned(),
			shared: descriptor.agent.is_some(),
		},
	}
}

fn derive_rpc_annotations(
	kind: ApiKind,
	title: Option<String>,
	overlay: Option<&RpcToolOverlay>,
) -> ToolAnnotations {
	let (def_ro, def_dest, def_idem, def_open) = match kind {
		ApiKind::Query => (true, false, true, false),
		ApiKind::Mutation => (false, false, true, false),
		ApiKind::Action | ApiKind::Call => (false, false, false, true),
		_ => (false, false, false, false),
	};

	ToolAnnotations {
		title,
		read_only_hint: Some(overlay.and_then(|o| o.read_only).unwrap_or(def_ro)),
		destructive_hint: Some(overlay.and_then(|o| o.destructive).unwrap_or(def_dest)),
		idempotent_hint: Some(overlay.and_then(|o| o.idempotent).unwrap_or(def_idem)),
		open_world_hint: Some(overlay.and_then(|o| o.open_world).unwrap_or(def_open)),
	}
}

pub(crate) fn derive_review_class(
	annotations: &ToolAnnotations,
	explicit: Option<&str>,
) -> ReviewClass {
	if let Some(value) = explicit {
		return match value {
			"read" => ReviewClass::Read,
			"sensitive_write" => ReviewClass::SensitiveWrite,
			_ => ReviewClass::Write,
		};
	}

	if annotations.read_only_hint == Some(true) {
		ReviewClass::Read
	} else if annotations.destructive_hint == Some(true) {
		ReviewClass::SensitiveWrite
	} else {
		ReviewClass::Write
	}
}

pub(crate) fn build_security_schemes(
	scopes: &[String],
	auth_mode: McpAuthMode,
	has_idp: bool,
) -> Vec<SecurityScheme> {
	let requires_auth = match auth_mode {
		McpAuthMode::None => false,
		McpAuthMode::Auto => has_idp,
		McpAuthMode::Idp | McpAuthMode::Pat | McpAuthMode::IdpAndPat | McpAuthMode::Bearer => true,
	};

	if !requires_auth && scopes.is_empty() {
		vec![SecurityScheme::NoAuth]
	} else {
		vec![SecurityScheme::OAuth2 {
			scopes: scopes.to_vec(),
		}]
	}
}

pub(crate) fn build_rpc_input_schema(descriptor: &ApiFnDescriptor) -> Value {
	let mut generator = SchemaGenerator::new(SchemaSettings::draft2020_12());
	let mut properties = Map::new();
	let mut required = Vec::new();

	for param in descriptor.params {
		let mut schema_val = serde_json::to_value((param.schema)(&mut generator))
			.unwrap_or_else(|_| Value::Object(Map::new()));

		if !param.docs.trim().is_empty()
			&& let Value::Object(ref mut obj) = schema_val
		{
			obj.entry("description".to_owned())
				.or_insert_with(|| Value::String(param.docs.trim().to_owned()));
		}
		properties.insert(param.name.to_owned(), schema_val);

		if param.required {
			required.push(Value::String(param.name.to_owned()));
		}
	}

	let mut root = Map::new();
	root.insert("type".to_owned(), Value::String("object".to_owned()));
	root.insert("properties".to_owned(), Value::Object(properties));

	if !required.is_empty() {
		root.insert("required".to_owned(), Value::Array(required));
	}

	if !generator.definitions().is_empty() {
		root.insert(
			"$defs".to_owned(),
			Value::Object(generator.definitions().clone()),
		);
	}

	Value::Object(root)
}

fn build_rpc_output_schema(descriptor: &ApiFnDescriptor) -> Value {
	let mut generator = SchemaGenerator::new(SchemaSettings::draft2020_12());
	let schema_val = serde_json::to_value((descriptor.output_schema)(&mut generator))
		.unwrap_or_else(|_| Value::Object(Map::new()));
	// Wrap non-object output schemas to match `CallToolResult::structured`.
	let is_object = schema_val
		.get("type")
		.and_then(Value::as_str)
		.is_some_and(|ty| ty == "object");

	if is_object {
		return schema_val;
	}

	let mut props = Map::new();
	props.insert("result".to_owned(), schema_val);
	let mut root = Map::new();

	root.insert("type".to_owned(), Value::String("object".to_owned()));
	root.insert("properties".to_owned(), Value::Object(props));
	root.insert(
		"required".to_owned(),
		Value::Array(vec![Value::String("result".to_owned())]),
	);
	Value::Object(root)
}

/// Converts a standalone inventory descriptor into a [`ResolvedTool`].
pub(crate) fn resolve_standalone_tool(
	descriptor: &StandaloneToolDescriptor,
	auth_mode: McpAuthMode,
	has_idp: bool,
) -> ResolvedTool {
	let annotations = ToolAnnotations {
		title: descriptor.title.map(str::to_owned),
		read_only_hint: descriptor.read_only,
		destructive_hint: descriptor.destructive,
		idempotent_hint: descriptor.idempotent,
		open_world_hint: descriptor.open_world,
	};
	let review_class = derive_review_class(&annotations, descriptor.review_class);
	let scopes: Vec<String> = descriptor.scopes.iter().map(|s| (*s).to_owned()).collect();
	let security_schemes = build_security_schemes(&scopes, auth_mode, has_idp);
	let handler = descriptor.handler;
	ResolvedTool {
		name: descriptor.name.to_owned(),
		title: descriptor.title.map(str::to_owned),
		description: descriptor.description.to_owned(),
		input_schema: (descriptor.input_schema)(),
		output_schema: None,
		annotations,
		security_schemes,
		scopes,
		review_class,
		confirm: descriptor.confirm.map(str::to_owned),
		ui: descriptor.ui.map(str::to_owned),
		visibility: ToolVisibility::ModelAndApp,
		task: descriptor.task,
		deprecated: descriptor.deprecated,
		source: ToolSource::Standalone,
		check_arguments: false,
		executor: ToolExecutor::Handler(Arc::new(move |cx, args| handler(cx, args))),
	}
}

/// Converts a programmatic [`DynamicTool`] into a [`ResolvedTool`].
pub(crate) fn resolve_dynamic_tool(
	tool: DynamicTool,
	auth_mode: McpAuthMode,
	has_idp: bool,
) -> ResolvedTool {
	let security_schemes = build_security_schemes(&tool.scopes, auth_mode, has_idp);
	ResolvedTool {
		name: tool.name,
		title: tool.title,
		description: tool.description,
		input_schema: tool.input_schema,
		output_schema: tool.output_schema,
		annotations: tool.annotations,
		security_schemes,
		scopes: tool.scopes,
		review_class: tool.review_class,
		confirm: tool.confirm,
		ui: tool.ui,
		visibility: tool.visibility,
		task: tool.task,
		deprecated: false,
		source: ToolSource::Standalone,
		check_arguments: true,
		executor: ToolExecutor::Handler(tool.handler),
	}
}

/// Matches a simple RFC 6570 `{param}` URI template against a concrete `uri`,
/// returning extracted parameter values.
#[must_use]
pub fn match_uri_template(template: &str, uri: &str) -> Option<BTreeMap<String, String>> {
	let mut params = BTreeMap::new();
	let mut tpl = template;
	let mut rem = uri;

	while let Some(open) = tpl.find('{') {
		let literal = &tpl[..open];
		rem = rem.strip_prefix(literal)?;
		let after_open = &tpl[open + 1..];
		let close = after_open.find('}')?;
		let var_name = after_open[..close].trim();
		tpl = &after_open[close + 1..];

		let next_literal = tpl.split('{').next().unwrap_or("");
		let value = if next_literal.is_empty() {
			let rest = rem;
			rem = "";
			rest
		} else {
			let pos = rem.find(next_literal)?;
			let val = &rem[..pos];

			rem = &rem[pos..];
			val
		};

		if value.is_empty() || value.contains('/') {
			return None;
		}

		params.insert(var_name.to_owned(), value.to_owned());
	}

	if rem == tpl { Some(params) } else { None }
}

/// Generates an MCP-ready JSON Schema object for a standalone `#[mcp::tool]`
/// arguments struct.
#[doc(hidden)]
#[must_use]
pub fn schema_for<T: JsonSchema>() -> Value {
	let mut generator = SchemaGenerator::new(SchemaSettings::draft2020_12());
	let mut val = serde_json::to_value(generator.root_schema_for::<T>())
		.unwrap_or_else(|_| Value::Object(Map::new()));

	if let Value::Object(ref mut obj) = val {
		obj.remove("$schema");
		obj.remove("title");
		obj.entry("type".to_owned())
			.or_insert_with(|| Value::String("object".to_owned()));
		obj.entry("properties".to_owned())
			.or_insert_with(|| Value::Object(Map::new()));
	}

	val
}

/// Decodes raw JSON arguments into a standalone tool's typed args struct.
///
/// # Errors
///
/// Returns [`McpError::InvalidParams`] if deserialization fails.
#[doc(hidden)]
pub fn decode_args<T: DeserializeOwned>(raw: Value) -> Result<T> {
	let normalized = if raw.is_null() {
		Value::Object(Map::new())
	} else {
		raw
	};

	serde_json::from_value(normalized).map_err(|error| McpError::invalid_params(error.to_string()))
}

/// Parses a URI template parameter via [`FromStr`].
///
/// # Errors
///
/// Returns [`McpError::InvalidParams`] if missing or unparseable.
#[doc(hidden)]
pub fn parse_uri_param<T>(params: &BTreeMap<String, String>, name: &str) -> Result<T>
where
	T: FromStr,
	T::Err: std::fmt::Display,
{
	let raw = params
		.get(name)
		.ok_or_else(|| McpError::invalid_params(format!("missing URI parameter `{name}`")))?;
	raw.parse::<T>().map_err(|error| {
		McpError::invalid_params(format!("invalid URI parameter `{name}`: {error}"))
	})
}

/// Parses a required prompt argument via [`FromStr`].
///
/// # Errors
///
/// Returns [`McpError::InvalidParams`] if missing or unparseable.
#[doc(hidden)]
pub fn parse_required_prompt_arg<T>(args: &BTreeMap<String, String>, name: &str) -> Result<T>
where
	T: FromStr,
	T::Err: std::fmt::Display,
{
	let raw = args
		.get(name)
		.ok_or_else(|| McpError::invalid_params(format!("missing prompt argument `{name}`")))?;
	raw.parse::<T>().map_err(|error| {
		McpError::invalid_params(format!("invalid prompt argument `{name}`: {error}"))
	})
}

/// Parses an optional prompt argument via [`FromStr`].
///
/// # Errors
///
/// Returns [`McpError::InvalidParams`] if present but unparseable.
#[doc(hidden)]
pub fn parse_optional_prompt_arg<T>(
	args: &BTreeMap<String, String>,
	name: &str,
) -> Result<Option<T>>
where
	T: FromStr,
	T::Err: std::fmt::Display,
{
	let Some(raw) = args.get(name) else {
		return Ok(None);
	};
	raw.parse::<T>().map(Some).map_err(|error| {
		McpError::invalid_params(format!("invalid prompt argument `{name}`: {error}"))
	})
}
