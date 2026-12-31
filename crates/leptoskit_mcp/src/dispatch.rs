//! Stateless dual-era MCP JSON-RPC dispatcher (`2026-07-28` + `2025-*` / `2024-11-05`).

use std::collections::BTreeMap;
use std::time::Instant;

use leptoskit_config::McpScopeVisibility;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::arguments;
use crate::audit::AuditEvent;
use crate::audit::AuditOutcome;
use crate::auth::Caller;
use crate::auth::insufficient_scope_tool_result;
use crate::context::PromptCx;
use crate::context::ResourceCx;
use crate::context::ToolCx;
use crate::elicitation::ElicitationAction;
use crate::elicitation::ElicitationRequest;
use crate::elicitation::ElicitationResponse;
use crate::elicitation::VerifiedElicitation;
use crate::elicitation::build_input_required_result;
use crate::elicitation::cancelled_tool_result;
use crate::elicitation::render_confirm_template;
use crate::error::McpError;
use crate::error::Result;
use crate::protocol::CacheScope;
use crate::protocol::CallToolResult;
use crate::protocol::JsonRpcRequest;
use crate::protocol::JsonRpcResponse;
use crate::protocol::META_PROTOCOL_VERSION;
use crate::protocol::PROTOCOL_VERSION_LATEST;
use crate::protocol::Prompt;
use crate::protocol::PromptMessages;
use crate::protocol::Resource;
use crate::protocol::ResourceContent;
use crate::protocol::ResourceTemplate;
use crate::protocol::ResultType;
use crate::protocol::SKILLS_EXTENSION_ID;
use crate::protocol::SUPPORTED_PROTOCOL_VERSIONS;
use crate::protocol::SkillManifest;
use crate::protocol::SkillResource;
use crate::protocol::TraceContext;
use crate::protocol::is_stateless_v2026;
use crate::protocol::is_supported_protocol_version;
use crate::registry::ResolvedTool;
use crate::registry::ToolExecutor;
use crate::registry::match_uri_template;
use crate::server::Server;
use crate::tasks::TaskOutcome;
use crate::tasks::extract_task_id;
use crate::tasks::requested_task_ttl;
use crate::tasks::task_created_result;

/// HTTP/transport metadata passed alongside a JSON-RPC request for MCP
/// `2026-07-28` protocol-version negotiation and header validation.
#[derive(Debug, Clone, Default)]
pub struct RequestMeta {
	/// `MCP-Protocol-Version` HTTP header, if present.
	pub protocol_version: Option<String>,
	/// `Mcp-Method` HTTP header, if present.
	pub mcp_method: Option<String>,
	/// `Mcp-Name` HTTP header, if present.
	pub mcp_name: Option<String>,
	/// RFC 9728 Protected Resource Metadata URL for step-up challenges.
	pub resource_metadata_url: Option<String>,
}

/// Outcome of dispatching one JSON-RPC message.
#[derive(Debug, Clone)]
pub enum DispatchOutcome {
	/// Normal JSON-RPC response (`200 OK` over HTTP).
	Response(JsonRpcResponse),
	/// Client protocol/header/version error (`400 Bad Request` over HTTP).
	BadRequest(JsonRpcResponse),
	/// Notification accepted with no response payload (`202 Accepted` over HTTP).
	Accepted,
}

/// `_meta` key that names the server in every `2026-07-28` result.
const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

/// `2026-07-28` methods whose results must carry `ttlMs` and `cacheScope`.
const CACHEABLE_METHODS: &[&str] = &[
	"server/discover",
	"tools/list",
	"prompts/list",
	"resources/list",
	"resources/read",
	"resources/templates/list",
];

impl Server {
	/// Dispatches a raw JSON-RPC text payload for `caller`.
	pub async fn dispatch_raw(
		&self,
		body: &str,
		caller: &Caller,
		meta: &RequestMeta,
	) -> DispatchOutcome {
		let request: JsonRpcRequest = match serde_json::from_str(body) {
			Ok(req) => req,
			Err(error) => {
				let err = McpError::ParseError(error.to_string());
				return DispatchOutcome::BadRequest(JsonRpcResponse::err(
					None,
					err.to_json_rpc_error(),
				));
			}
		};

		self.dispatch_request(request, caller, meta).await
	}

	/// Dispatches a parsed [`JsonRpcRequest`] for `caller`.
	pub async fn dispatch_request(
		&self,
		request: JsonRpcRequest,
		caller: &Caller,
		meta: &RequestMeta,
	) -> DispatchOutcome {
		let started = Instant::now();
		let trace = TraceContext::from_params(request.params.as_ref());
		let target = extract_target_name(&request);

		if request.jsonrpc != "2.0" || request.method.trim().is_empty() {
			let err = McpError::InvalidRequest(
				"jsonrpc must be \"2.0\" with a non-empty method".to_owned(),
			);
			self.record_audit(
				&request.method,
				target.as_deref(),
				caller,
				&trace,
				started,
				AuditOutcome::Rejected,
			);
			return DispatchOutcome::BadRequest(JsonRpcResponse::err(
				request.id.as_ref(),
				err.to_json_rpc_error(),
			));
		}

		// Notifications carry no `id` and never emit a JSON-RPC response body.
		if request.id.is_none() || request.method.starts_with("notifications/") {
			self.record_audit(
				&request.method,
				target.as_deref(),
				caller,
				&trace,
				started,
				AuditOutcome::Ok,
			);

			return DispatchOutcome::Accepted;
		}

		let id = request.id.clone().expect("checked above");

		let version = match resolve_protocol_version(&request, meta) {
			Ok(version) => version,
			Err(error) => {
				self.record_audit(
					&request.method,
					target.as_deref(),
					caller,
					&trace,
					started,
					AuditOutcome::Rejected,
				);
				return DispatchOutcome::BadRequest(JsonRpcResponse::err(
					Some(&id),
					error.to_json_rpc_error(),
				));
			}
		};

		if let Err(error) = validate_mcp_headers(&request, meta) {
			self.record_audit(
				&request.method,
				target.as_deref(),
				caller,
				&trace,
				started,
				AuditOutcome::Rejected,
			);
			return DispatchOutcome::BadRequest(JsonRpcResponse::err(
				Some(&id),
				error.to_json_rpc_error(),
			));
		}

		match self
			.dispatch_method(&request, caller, &version, &trace, meta)
			.await
		{
			Ok((mut result, outcome)) => {
				if is_stateless_v2026(&version) {
					finish_v2026_result(self, caller, &request.method, &mut result);
				}

				self.record_audit(
					&request.method,
					target.as_deref(),
					caller,
					&trace,
					started,
					outcome,
				);
				DispatchOutcome::Response(JsonRpcResponse::ok(&id, result))
			}
			Err(error) => {
				let outcome = outcome_for_error(&error);
				self.record_audit(
					&request.method,
					target.as_deref(),
					caller,
					&trace,
					started,
					outcome,
				);
				let mut wire = error.to_json_rpc_error();
				// `2026-07-28` reports an unknown resource as invalid params.
				if is_stateless_v2026(&version)
					&& matches!(error, McpError::ResourceNotFound { .. })
				{
					wire.code = crate::protocol::INVALID_PARAMS;
				}
				let resp = JsonRpcResponse::err(Some(&id), wire);
				if error.is_http_bad_request() {
					DispatchOutcome::BadRequest(resp)
				} else {
					DispatchOutcome::Response(resp)
				}
			}
		}
	}

	async fn dispatch_method(
		&self,
		request: &JsonRpcRequest,
		caller: &Caller,
		version: &str,
		trace: &TraceContext,
		meta: &RequestMeta,
	) -> Result<(Value, AuditOutcome)> {
		if request.method.starts_with("tasks/") {
			return self.dispatch_task_method(
				&request.method,
				request.params.as_ref(),
				caller,
				version,
			);
		}

		if request.method.starts_with("subscriptions/") {
			return self.dispatch_subscription_method(
				&request.method,
				request.params.as_ref(),
				caller,
			);
		}

		match request.method.as_str() {
			"ping" => Ok((json!({}), AuditOutcome::Ok)),
			"initialize" => Ok((self.handle_initialize(caller, version), AuditOutcome::Ok)),
			"server/discover" => Ok((self.handle_discover(caller, version), AuditOutcome::Ok)),
			"tools/list" => Ok((self.handle_tools_list(caller), AuditOutcome::Ok)),
			"tools/call" => {
				self.handle_tools_call(request.params.as_ref(), caller, version, trace, meta)
					.await
			}
			"resources/list" => Ok((self.handle_resources_list(caller), AuditOutcome::Ok)),
			"resources/templates/list" => {
				Ok((self.handle_templates_list(caller), AuditOutcome::Ok))
			}
			"resources/read" => {
				let val = self
					.handle_resources_read(request.params.as_ref(), caller, version, trace)
					.await?;
				Ok((val, AuditOutcome::Ok))
			}
			"prompts/list" => Ok((self.handle_prompts_list(caller), AuditOutcome::Ok)),
			"prompts/get" => {
				let val = self
					.handle_prompts_get(request.params.as_ref(), caller, version, trace)
					.await?;
				Ok((val, AuditOutcome::Ok))
			}
			"skills/list" => Ok((self.handle_skills_list(), AuditOutcome::Ok)),
			"skills/get" => Ok((
				self.handle_skills_get(request.params.as_ref())?,
				AuditOutcome::Ok,
			)),
			"completion/complete" => Ok((
				json!({ "completion": { "values": [], "hasMore": false } }),
				AuditOutcome::Ok,
			)),
			other => Err(McpError::MethodNotFound(format!(
				"unknown method `{other}`"
			))),
		}
	}

	fn handle_initialize(&self, caller: &Caller, version: &str) -> Value {
		let mut out = Map::new();
		out.insert(
			"protocolVersion".to_owned(),
			Value::String(version.to_owned()),
		);
		out.insert(
			"capabilities".to_owned(),
			serde_json::to_value(self.capabilities()).unwrap_or_else(|_| json!({})),
		);
		out.insert(
			"serverInfo".to_owned(),
			serde_json::to_value(self.server_info()).unwrap_or_else(|_| json!({})),
		);

		if let Some(instructions) = self.instructions_for(caller) {
			out.insert("instructions".to_owned(), Value::String(instructions));
		}

		Value::Object(out)
	}

	fn handle_discover(&self, caller: &Caller, version: &str) -> Value {
		let mut out = Map::new();
		out.insert(
			"protocolVersion".to_owned(),
			Value::String(version.to_owned()),
		);
		out.insert(
			"supportedVersions".to_owned(),
			json!(SUPPORTED_PROTOCOL_VERSIONS),
		);
		out.insert(
			"capabilities".to_owned(),
			serde_json::to_value(self.capabilities()).unwrap_or_else(|_| json!({})),
		);

		if let Some(instructions) = self.instructions_for(caller) {
			out.insert("instructions".to_owned(), Value::String(instructions));
		}

		out.insert(
			"cacheScope".to_owned(),
			serde_json::to_value(cache_scope_for(caller)).unwrap_or_else(|_| json!("private")),
		);
		Value::Object(out)
	}

	fn handle_tools_list(&self, caller: &Caller) -> Value {
		let levels = self.level_set();
		let filter_by_scope = matches!(self.scope_visibility(), McpScopeVisibility::Filtered)
			&& caller.is_authenticated();

		let tools: Vec<Value> = self
			.resolved_tools()
			.iter()
			.filter(|tool| !filter_by_scope || caller.has_all_scopes(&tool.scopes, levels))
			.map(|tool| serde_json::to_value(tool.to_wire_tool()).unwrap_or_else(|_| json!({})))
			.collect();

		json!({
			"tools": tools,
			"cacheScope": cache_scope_for(caller),
		})
	}

	async fn handle_tools_call(
		&self,
		params: Option<&Value>,
		caller: &Caller,
		version: &str,
		trace: &TraceContext,
		meta: &RequestMeta,
	) -> Result<(Value, AuditOutcome)> {
		let params_obj = params
			.and_then(Value::as_object)
			.ok_or_else(|| McpError::invalid_params("tools/call requires a params object"))?;
		let name = params_obj
			.get("name")
			.and_then(Value::as_str)
			.ok_or_else(|| McpError::invalid_params("tools/call requires string `name`"))?;
		let arguments = params_obj
			.get("arguments")
			.filter(|arguments| !arguments.is_null())
			.cloned()
			.unwrap_or_else(|| Value::Object(Map::new()));

		let tool = self
			.find_tool(name)
			.ok_or_else(|| McpError::invalid_params(format!("unknown tool `{name}`")))?;

		if !tool.scopes.is_empty() && !caller.has_all_scopes(&tool.scopes, self.level_set()) {
			let mut step_up = insufficient_scope_tool_result(
				&tool.name,
				&tool.scopes,
				caller,
				self.level_set(),
				meta.resource_metadata_url.as_deref(),
			);

			if is_stateless_v2026(version) {
				step_up.result_type = Some(ResultType::Complete);
			}

			let val = serde_json::to_value(step_up).unwrap_or_else(|_| json!({}));

			return Ok((val, AuditOutcome::Denied));
		}

		// Before a confirmation, so nobody is asked to approve a call that
		// cannot run.
		if tool.check_arguments
			&& let Some(problem) = arguments::problem(&tool.input_schema, &arguments)
		{
			return Ok(invalid_arguments(&problem));
		}

		let verified = match ElicitationResponse::from_params(params)? {
			Some(resp) => Some(self.elicitation_sealer().verify(
				&resp,
				&tool.name,
				&caller.identity_key,
				&arguments,
			)?),
			None => None,
		};

		if let Some(early) =
			self.check_declarative_confirm(tool, &arguments, caller, version, verified.as_ref())?
		{
			return Ok(early);
		}

		let explicit_task = requested_task_ttl(params);

		if self.tasks_enabled() && (tool.task || explicit_task.is_some()) {
			let record = self.spawn_tool_task(
				tool,
				arguments,
				caller,
				version,
				trace,
				verified,
				explicit_task.flatten(),
			);
			return Ok((
				task_created_result(&record, is_stateless_v2026(version)),
				AuditOutcome::Ok,
			));
		}

		self.execute_sync_tool(tool, arguments, caller, version, trace, verified)
			.await
	}

	async fn execute_sync_tool(
		&self,
		tool: &ResolvedTool,
		arguments: Value,
		caller: &Caller,
		version: &str,
		trace: &TraceContext,
		verified: Option<VerifiedElicitation>,
	) -> Result<(Value, AuditOutcome)> {
		match self
			.execute_tool(tool, arguments.clone(), caller, version, trace, verified)
			.await
		{
			Ok(mut result) => {
				if is_stateless_v2026(version) && result.result_type.is_none() {
					result.result_type = Some(ResultType::Complete);
				}
				let outcome = if result.is_error {
					AuditOutcome::Error
				} else {
					AuditOutcome::Ok
				};

				Ok((
					serde_json::to_value(result).unwrap_or_else(|_| json!({})),
					outcome,
				))
			}
			Err(McpError::InputRequired(request)) => {
				let token = self.elicitation_sealer().seal(
					&tool.name,
					&caller.identity_key,
					&request.prompt_id,
					&arguments,
				)?;
				Ok((
					build_input_required_result(&request, &token),
					AuditOutcome::Ok,
				))
			}
			Err(McpError::ElicitationCancelled(message)) => Ok((
				cancelled_wire_value(message, is_stateless_v2026(version)),
				AuditOutcome::Ok,
			)),
			Err(McpError::InvalidParams(problem)) => Ok(invalid_arguments(&problem)),
			Err(error) => Err(error),
		}
	}

	fn check_declarative_confirm(
		&self,
		tool: &ResolvedTool,
		arguments: &Value,
		caller: &Caller,
		version: &str,
		verified: Option<&VerifiedElicitation>,
	) -> Result<Option<(Value, AuditOutcome)>> {
		let Some(template) = &tool.confirm else {
			return Ok(None);
		};

		if !is_stateless_v2026(version) {
			if matches!(tool.executor, ToolExecutor::Rpc { shared: true, .. }) {
				return Err(McpError::invalid_params(
					"this operation requires MCP confirmation support",
				));
			}

			return Ok(None);
		}

		if let Some(elicit) = verified
			&& elicit.prompt_id == "confirm"
		{
			if accepted_confirmation(elicit) {
				return Ok(None);
			}
			return Ok(Some((
				cancelled_wire_value("Action was cancelled by the user.", true),
				AuditOutcome::Ok,
			)));
		}
		let message = render_confirm_template(template, arguments);
		let request = ElicitationRequest::confirm("confirm", message);
		let token = self.elicitation_sealer().seal(
			&tool.name,
			&caller.identity_key,
			"confirm",
			arguments,
		)?;
		Ok(Some((
			build_input_required_result(&request, &token),
			AuditOutcome::Ok,
		)))
	}

	#[allow(
		clippy::too_many_arguments,
		reason = "captures owned tool execution context for background task"
	)]
	fn spawn_tool_task(
		&self,
		tool: &ResolvedTool,
		arguments: Value,
		caller: &Caller,
		version: &str,
		trace: &TraceContext,
		verified: Option<VerifiedElicitation>,
		ttl_ms: Option<u64>,
	) -> crate::tasks::TaskRecord {
		let server = self.clone();
		let owned_tool = tool.clone();
		let owned_caller = caller.clone();
		let owned_version = version.to_owned();
		let owned_trace = trace.clone();
		let work = Box::pin(async move {
			server
				.execute_tool(
					&owned_tool,
					arguments,
					&owned_caller,
					&owned_version,
					&owned_trace,
					verified,
				)
				.await
		});
		self.shared_task_backend().spawn(
			caller.identity_key.clone(),
			tool.name.clone(),
			ttl_ms,
			work,
		)
	}

	async fn execute_tool(
		&self,
		tool: &ResolvedTool,
		arguments: Value,
		caller: &Caller,
		version: &str,
		trace: &TraceContext,
		verified: Option<VerifiedElicitation>,
	) -> Result<CallToolResult> {
		match &tool.executor {
			ToolExecutor::Rpc { rpc_name, shared } => {
				// Only the accepted continuation can reach this point for a
				// shared tool with a prompt (including background tasks).
				let confirmed = *shared
					&& tool.confirm.is_some()
					&& verified.as_ref().is_some_and(accepted_confirmation);
				self.execute_rpc_tool(rpc_name, arguments, caller, confirmed)
					.await
			}
			ToolExecutor::Handler(handler) => {
				let cx = self
					.make_tool_cx(caller, version, trace)
					.with_elicitation(verified);
				(handler)(cx, arguments).await
			}
		}
	}

	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	async fn execute_rpc_tool(
		&self,
		rpc_name: &str,
		arguments: Value,
		caller: &Caller,
		confirmed: bool,
	) -> Result<CallToolResult> {
		let rpc = self.rpc_server().ok_or_else(|| {
			McpError::Config(format!(
				"RPC tool `{rpc_name}` cannot run because MCP server was not constructed with Server::from_rpc"
			))
		})?;
		let scopes = self.level_set().map_or_else(
			|| caller.scopes.clone(),
			|levels| levels.expand_scopes(&caller.scopes),
		);
		let identity = caller.rpc_identity().with_agent_scopes(scopes);
		let result = if confirmed {
			rpc.dispatch_confirmed_mcp(identity, rpc_name, arguments)
				.await
		} else {
			rpc.dispatch_json_with_identity(
				identity,
				None,
				rpc_name,
				arguments,
				None,
				leptoskit_rpc::server::Via::Mcp,
			)
			.await
		};

		match result {
			Ok(value) => Ok(CallToolResult::structured(value)),
			Err(leptoskit_rpc::Error::RateLimited { retry_after }) => Err(McpError::RateLimited {
				retry_after_secs: retry_after.as_secs(),
			}),
			Err(error) => Ok(CallToolResult::error(error.to_string())),
		}
	}

	#[cfg(not(any(feature = "postgres", feature = "sqlite")))]
	#[allow(clippy::unused_self)]
	fn execute_rpc_tool(
		&self,
		rpc_name: &str,
		_arguments: Value,
		_caller: &Caller,
		_confirmed: bool,
	) -> std::future::Ready<Result<CallToolResult>> {
		std::future::ready(Err(McpError::Config(format!(
			"RPC tool `{rpc_name}` requires the `sqlite` or `postgres` feature on `leptoskit_mcp`"
		))))
	}

	fn handle_resources_list(&self, caller: &Caller) -> Value {
		let levels = self.level_set();
		let mut items: Vec<Resource> = self
			.resolved_resources()
			.iter()
			.filter(|res| !res.is_template)
			.filter(|res| !caller.is_authenticated() || caller.has_all_scopes(&res.scopes, levels))
			.map(crate::registry::ResolvedResource::to_wire_resource)
			.collect();

		if let Some(guide) = self.guide()
			&& let Some(spec) = &guide.resource
		{
			let body = guide.render_skill_markdown();
			items.push(Resource {
				uri: spec.uri.clone(),
				name: guide.name.clone(),
				title: Some(spec.title.clone()),
				description: guide.description.clone(),
				mime_type: Some("text/markdown; charset=utf-8".to_owned()),
				size: Some(body.len() as u64),
			});
		}

		if self.apps_enabled() {
			for app in self.resolved_apps() {
				if !caller.is_authenticated() || caller.has_all_scopes(&app.scopes, levels) {
					items.push(app.to_wire_resource());
				}
			}
		}

		json!({
			"resources": items,
			"cacheScope": cache_scope_for(caller),
		})
	}

	fn handle_templates_list(&self, caller: &Caller) -> Value {
		let levels = self.level_set();
		let templates: Vec<ResourceTemplate> = self
			.resolved_resources()
			.iter()
			.filter(|res| res.is_template)
			.filter(|res| !caller.is_authenticated() || caller.has_all_scopes(&res.scopes, levels))
			.map(crate::registry::ResolvedResource::to_wire_template)
			.collect();
		json!({
			"resourceTemplates": templates,
			"cacheScope": cache_scope_for(caller),
		})
	}

	async fn handle_resources_read(
		&self,
		params: Option<&Value>,
		caller: &Caller,
		version: &str,
		trace: &TraceContext,
	) -> Result<Value> {
		let uri = params
			.and_then(|value| value.get("uri"))
			.and_then(Value::as_str)
			.ok_or_else(|| McpError::invalid_params("resources/read requires string `uri`"))?;

		if let Some(guide) = self.guide()
			&& let Some(spec) = &guide.resource
			&& spec.uri == uri
		{
			let content = ResourceContent::markdown(guide.render_skill_markdown())
				.into_contents(uri, Some("text/markdown; charset=utf-8"));
			return Ok(json!({
				"contents": [content],
				"cacheScope": cache_scope_for(caller),
			}));
		}

		if self.apps_enabled()
			&& let Some(app) = self.find_app(uri)
		{
			if !app.scopes.is_empty() && !caller.has_all_scopes(&app.scopes, self.level_set()) {
				return Err(McpError::InsufficientScope {
					required: app.scopes.clone(),
					message: format!("insufficient scope to read app `{uri}`"),
				});
			}
			return Ok(json!({
				"contents": [app.to_read_response()],
				"cacheScope": cache_scope_for(caller),
			}));
		}

		for resource in self.resolved_resources() {
			let matched = if resource.is_template {
				match_uri_template(&resource.uri, uri)
			} else if resource.uri == uri {
				Some(BTreeMap::new())
			} else {
				None
			};

			let Some(uri_params) = matched else {
				continue;
			};

			if !resource.scopes.is_empty()
				&& !caller.has_all_scopes(&resource.scopes, self.level_set())
			{
				return Err(McpError::InsufficientScope {
					required: resource.scopes.clone(),
					message: format!("insufficient scope to read resource `{uri}`"),
				});
			}

			let cx = ResourceCx::new(self.make_tool_cx(caller, version, trace), uri.to_owned());
			let content = (resource.handler)(cx, uri_params).await?;
			let contents = content.into_contents(uri, resource.mime_type.as_deref());
			let mut out = Map::new();
			out.insert("contents".to_owned(), json!([contents]));
			out.insert(
				"cacheScope".to_owned(),
				serde_json::to_value(cache_scope_for(caller)).unwrap_or_else(|_| json!("private")),
			);

			if let Some(ttl_ms) = resource.cache_ttl_ms {
				out.insert("ttlMs".to_owned(), Value::from(ttl_ms));
			}

			return Ok(Value::Object(out));
		}

		Err(McpError::resource_not_found(uri))
	}

	fn handle_prompts_list(&self, caller: &Caller) -> Value {
		let levels = self.level_set();
		let mut prompts: Vec<Prompt> = self
			.resolved_prompts()
			.iter()
			.filter(|p| !caller.is_authenticated() || caller.has_all_scopes(&p.scopes, levels))
			.map(crate::registry::ResolvedPrompt::to_wire_prompt)
			.collect();

		if let Some(guide) = self.guide()
			&& let Some(spec) = &guide.prompt
		{
			prompts.push(Prompt {
				name: spec.name.clone(),
				title: guide.title.clone(),
				description: Some(spec.description.clone()),
				arguments: Vec::new(),
			});
		}

		json!({ "prompts": prompts })
	}

	async fn handle_prompts_get(
		&self,
		params: Option<&Value>,
		caller: &Caller,
		version: &str,
		trace: &TraceContext,
	) -> Result<Value> {
		let params_obj = params
			.and_then(Value::as_object)
			.ok_or_else(|| McpError::invalid_params("prompts/get requires a params object"))?;
		let name = params_obj
			.get("name")
			.and_then(Value::as_str)
			.ok_or_else(|| McpError::invalid_params("prompts/get requires string `name`"))?;

		if let Some(guide) = self.guide()
			&& let Some(spec) = &guide.prompt
			&& spec.name == name
		{
			let text = guide.render_instructions(&caller.scopes, self.level_set());
			let messages = PromptMessages::user(text).with_description(spec.description.clone());

			return Ok(serde_json::to_value(messages).unwrap_or_else(|_| json!({})));
		}

		let prompt = self
			.find_prompt(name)
			.ok_or_else(|| McpError::invalid_params(format!("unknown prompt `{name}`")))?;

		if !prompt.scopes.is_empty() && !caller.has_all_scopes(&prompt.scopes, self.level_set()) {
			return Err(McpError::InsufficientScope {
				required: prompt.scopes.clone(),
				message: format!("insufficient scope for prompt `{name}`"),
			});
		}

		let mut args = BTreeMap::new();

		if let Some(raw_args) = params_obj.get("arguments").and_then(Value::as_object) {
			for (key, value) in raw_args {
				let text = match value {
					Value::String(s) => s.clone(),
					other => other.to_string(),
				};

				args.insert(key.clone(), text);
			}
		}

		let cx = PromptCx::new(self.make_tool_cx(caller, version, trace));
		let messages = (prompt.handler)(cx, args).await?;
		Ok(serde_json::to_value(messages).unwrap_or_else(|_| json!({})))
	}

	fn handle_skills_list(&self) -> Value {
		let skills = self.skill_manifests();
		json!({
			"skills": skills,
			"extension": SKILLS_EXTENSION_ID,
		})
	}

	fn handle_skills_get(&self, params: Option<&Value>) -> Result<Value> {
		let name = params
			.and_then(|v| v.get("name"))
			.and_then(Value::as_str)
			.ok_or_else(|| McpError::invalid_params("skills/get requires string `name`"))?;
		let skill = self
			.skill_manifests()
			.into_iter()
			.find(|item| item.name == name)
			.ok_or_else(|| McpError::invalid_params(format!("unknown skill `{name}`")))?;
		Ok(serde_json::to_value(skill).unwrap_or_else(|_| json!({})))
	}

	pub(crate) fn skill_manifests(&self) -> Vec<SkillManifest> {
		let Some(guide) = self.guide() else {
			return Vec::new();
		};
		let Some(spec) = &guide.resource else {
			return Vec::new();
		};
		let markdown = guide.render_skill_markdown();
		vec![SkillManifest {
			name: guide.name.clone(),
			description: guide
				.description
				.clone()
				.or_else(|| guide.title.clone())
				.unwrap_or_else(|| guide.name.clone()),
			resources: vec![SkillResource::from_bytes(&spec.uri, markdown.as_bytes())],
		}]
	}

	fn dispatch_task_method(
		&self,
		method: &str,
		params: Option<&Value>,
		caller: &Caller,
		version: &str,
	) -> Result<(Value, AuditOutcome)> {
		if !self.tasks_enabled() {
			return Err(McpError::MethodNotFound(format!(
				"unknown method `{method}`"
			)));
		}

		match method {
			"tasks/get" => {
				let task_id = extract_task_id(params)?;
				let record = self
					.task_backend()
					.get(&caller.identity_key, task_id)
					.ok_or_else(|| McpError::invalid_params(format!("unknown task `{task_id}`")))?;
				Ok((
					serde_json::to_value(record).unwrap_or_else(|_| json!({})),
					AuditOutcome::Ok,
				))
			}
			"tasks/result" => self.handle_tasks_result(params, caller, version),
			"tasks/list" => {
				let tasks = self.task_backend().list(&caller.identity_key);
				Ok((json!({ "tasks": tasks }), AuditOutcome::Ok))
			}
			"tasks/cancel" => {
				let task_id = extract_task_id(params)?;
				let record = self
					.task_backend()
					.cancel(&caller.identity_key, task_id)
					.ok_or_else(|| McpError::invalid_params(format!("unknown task `{task_id}`")))?;
				Ok((
					serde_json::to_value(record).unwrap_or_else(|_| json!({})),
					AuditOutcome::Ok,
				))
			}
			other => Err(McpError::MethodNotFound(format!(
				"unknown method `{other}`"
			))),
		}
	}

	fn handle_tasks_result(
		&self,
		params: Option<&Value>,
		caller: &Caller,
		version: &str,
	) -> Result<(Value, AuditOutcome)> {
		let task_id = extract_task_id(params)?;
		let (record, outcome) = self
			.task_backend()
			.result(&caller.identity_key, task_id)
			.ok_or_else(|| McpError::invalid_params(format!("unknown task `{task_id}`")))?;

		match outcome {
			TaskOutcome::Completed(mut result) => {
				if is_stateless_v2026(version) && result.result_type.is_none() {
					result.result_type = Some(ResultType::Complete);
				}

				attach_related_task_meta(&mut result, &record.task_id);
				let audit = if result.is_error {
					AuditOutcome::Error
				} else {
					AuditOutcome::Ok
				};

				Ok((
					serde_json::to_value(result).unwrap_or_else(|_| json!({})),
					audit,
				))
			}
			TaskOutcome::Failed(message) => {
				let mut result = CallToolResult::error(message);
				if is_stateless_v2026(version) {
					result.result_type = Some(ResultType::Complete);
				}

				attach_related_task_meta(&mut result, &record.task_id);
				Ok((
					serde_json::to_value(result).unwrap_or_else(|_| json!({})),
					AuditOutcome::Error,
				))
			}
			TaskOutcome::Cancelled => Err(McpError::invalid_params(format!(
				"task `{task_id}` was cancelled"
			))),
			TaskOutcome::Pending => Err(McpError::invalid_params(format!(
				"task `{task_id}` is still running"
			))),
		}
	}

	fn dispatch_subscription_method(
		&self,
		method: &str,
		params: Option<&Value>,
		caller: &Caller,
	) -> Result<(Value, AuditOutcome)> {
		if !self.events_enabled() {
			return Err(McpError::MethodNotFound(format!(
				"unknown method `{method}`"
			)));
		}

		match method {
			"subscriptions/list" => {
				let subs = self.event_hub().list_subscriptions(&caller.identity_key);
				Ok((json!({ "subscriptions": subs }), AuditOutcome::Ok))
			}
			"subscriptions/create" => {
				let obj = params.and_then(Value::as_object).ok_or_else(|| {
					McpError::invalid_params("subscriptions/create requires a params object")
				})?;
				let url = obj
					.get("url")
					.and_then(Value::as_str)
					.ok_or_else(|| {
						McpError::invalid_params("subscriptions/create requires string `url`")
					})?
					.to_owned();
				let topics: Vec<String> = obj
					.get("topics")
					.and_then(Value::as_array)
					.map(|arr| {
						arr.iter()
							.filter_map(|v| v.as_str().map(str::to_owned))
							.collect()
					})
					.unwrap_or_default();
				let (subscription, signing_secret) =
					self.event_hub()
						.create_subscription(&caller.identity_key, url, topics)?;
				Ok((
					json!({
						"subscription": subscription,
						"signingSecret": signing_secret,
					}),
					AuditOutcome::Ok,
				))
			}
			"subscriptions/delete" => {
				let id = params
					.and_then(|v| v.get("id"))
					.and_then(Value::as_str)
					.ok_or_else(|| {
						McpError::invalid_params("subscriptions/delete requires string `id`")
					})?;
				if !self
					.event_hub()
					.delete_subscription(&caller.identity_key, id)
				{
					return Err(McpError::invalid_params(format!(
						"unknown subscription `{id}`"
					)));
				}
				Ok((json!({ "deleted": true, "id": id }), AuditOutcome::Ok))
			}
			other => Err(McpError::MethodNotFound(format!(
				"unknown method `{other}`"
			))),
		}
	}

	fn make_tool_cx(&self, caller: &Caller, version: &str, trace: &TraceContext) -> ToolCx {
		ToolCx::new(
			caller.clone(),
			trace.clone(),
			version.to_owned(),
			self.level_set().cloned(),
			#[cfg(any(feature = "postgres", feature = "sqlite"))]
			self.db().cloned(),
		)
	}

	fn record_audit(
		&self,
		method: &str,
		target: Option<&str>,
		caller: &Caller,
		trace: &TraceContext,
		started: Instant,
		outcome: AuditOutcome,
	) {
		let level = self
			.level_set()
			.and_then(|set| set.highest_granted(&caller.scopes))
			.map(|desc| desc.scope.clone());
		self.audit_sink().record(AuditEvent {
			method: method.to_owned(),
			target: target.map(str::to_owned),
			client_id: caller.client_id.clone(),
			client_name: caller.client_name.clone(),
			grant_id: caller.grant_id.clone(),
			auth_kind: caller.auth_kind,
			level,
			duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
			outcome,
			traceparent: trace.traceparent.clone(),
		});
	}
}

fn accepted_confirmation(response: &VerifiedElicitation) -> bool {
	response.prompt_id == "confirm"
		&& response.action == ElicitationAction::Accept
		&& response
			.content
			.as_ref()
			.and_then(|value| value.get("confirmed"))
			.and_then(Value::as_bool)
			== Some(true)
}

fn attach_related_task_meta(result: &mut CallToolResult, task_id: &str) {
	result.meta.get_or_insert_with(Map::new).insert(
		"io.modelcontextprotocol/related-task".to_owned(),
		json!({ "taskId": task_id }),
	);
}

/// Arguments a tool cannot run with. They are a tool error, which agents read
/// and correct their call from, rather than a JSON-RPC error, which clients
/// keep from them (SEP-1303).
fn invalid_arguments(problem: &str) -> (Value, AuditOutcome) {
	let result = CallToolResult::error(format!("Invalid arguments: {problem}."));

	(
		serde_json::to_value(result).unwrap_or_else(|_| json!({})),
		AuditOutcome::Rejected,
	)
}

fn cancelled_wire_value(message: impl Into<String>, is_v2026: bool) -> Value {
	let mut result = cancelled_tool_result(message);

	if is_v2026 {
		result.result_type = Some(ResultType::Complete);
	}

	serde_json::to_value(result).unwrap_or_else(|_| json!({}))
}

/// Adds the fields every `2026-07-28` result carries: `resultType`
/// (`"complete"` unless a handler already chose one), the server's identity
/// under `_meta["io.modelcontextprotocol/serverInfo"]`, and on the cacheable
/// methods `cacheScope` plus `ttlMs` (`0` when nothing chose a lifetime, so
/// clients refetch rather than guess).
fn finish_v2026_result(server: &Server, caller: &Caller, method: &str, result: &mut Value) {
	let Value::Object(out) = result else {
		return;
	};
	out.entry("resultType")
		.or_insert_with(|| json!(ResultType::Complete));
	let meta = out
		.entry("_meta")
		.or_insert_with(|| Value::Object(Map::new()));

	if let Value::Object(meta) = meta {
		meta.entry(META_SERVER_INFO).or_insert_with(|| {
			serde_json::to_value(server.server_info()).unwrap_or_else(|_| json!({}))
		});
	}

	if CACHEABLE_METHODS.contains(&method) {
		out.entry("cacheScope")
			.or_insert_with(|| json!(cache_scope_for(caller)));
		out.entry("ttlMs").or_insert_with(|| Value::from(0_u64));
	}
}

fn cache_scope_for(caller: &Caller) -> CacheScope {
	if caller.is_authenticated() {
		CacheScope::Private
	} else {
		CacheScope::Public
	}
}

fn extract_target_name(request: &JsonRpcRequest) -> Option<String> {
	let obj = request.params.as_ref()?.as_object()?;
	obj.get("name")
		.or_else(|| obj.get("uri"))
		.or_else(|| obj.get("taskId"))
		.or_else(|| obj.get("id"))
		.and_then(Value::as_str)
		.map(str::to_owned)
}

fn resolve_protocol_version(request: &JsonRpcRequest, meta: &RequestMeta) -> Result<String> {
	let from_meta = request
		.params
		.as_ref()
		.and_then(|p| p.get("_meta"))
		.and_then(|m| m.get(META_PROTOCOL_VERSION))
		.and_then(Value::as_str);

	let from_init = (request.method == "initialize")
		.then(|| {
			request
				.params
				.as_ref()
				.and_then(|p| p.get("protocolVersion"))
				.and_then(Value::as_str)
		})
		.flatten();

	let from_header = meta.protocol_version.as_deref();

	if let (Some(header), Some(body)) = (from_header, from_meta)
		&& header != body
	{
		return Err(McpError::HeaderMismatch(format!(
			"MCP-Protocol-Version header `{header}` disagrees with params._meta `{body}`"
		)));
	}

	let requested = from_meta
		.or(from_header)
		.or(from_init)
		.unwrap_or(PROTOCOL_VERSION_LATEST);

	if !is_supported_protocol_version(requested) {
		// On legacy `initialize`, negotiate down to the latest supported version
		// if the client asked for an unknown older/newer string without header;
		// on `2026-07-28` header/meta, strictly return `-32022`.
		if from_header.is_none() && from_meta.is_none() && request.method == "initialize" {
			return Ok(PROTOCOL_VERSION_LATEST.to_owned());
		}
		return Err(McpError::UnsupportedProtocolVersion {
			requested: requested.to_owned(),
			supported: SUPPORTED_PROTOCOL_VERSIONS
				.iter()
				.map(|v| (*v).to_owned())
				.collect(),
		});
	}

	Ok(requested.to_owned())
}

fn validate_mcp_headers(request: &JsonRpcRequest, meta: &RequestMeta) -> Result<()> {
	if let Some(header_method) = &meta.mcp_method
		&& header_method != &request.method
	{
		return Err(McpError::HeaderMismatch(format!(
			"Mcp-Method header `{header_method}` does not match body method `{}`",
			request.method
		)));
	}

	if let Some(header_name) = &meta.mcp_name {
		let body_name = request
			.params
			.as_ref()
			.and_then(|p| p.get("name").or_else(|| p.get("uri")))
			.and_then(Value::as_str);

		if body_name != Some(header_name.as_str()) {
			return Err(McpError::HeaderMismatch(format!(
				"Mcp-Name header `{header_name}` does not match body name"
			)));
		}
	}

	Ok(())
}

const fn outcome_for_error(error: &McpError) -> AuditOutcome {
	match error {
		McpError::Unauthorized(_) | McpError::InsufficientScope { .. } => AuditOutcome::Denied,
		McpError::ParseError(_)
		| McpError::InvalidRequest(_)
		| McpError::MethodNotFound(_)
		| McpError::InvalidParams(_)
		| McpError::HeaderMismatch(_)
		| McpError::UnsupportedProtocolVersion { .. }
		| McpError::RateLimited { .. } => AuditOutcome::Rejected,
		_ => AuditOutcome::Error,
	}
}
