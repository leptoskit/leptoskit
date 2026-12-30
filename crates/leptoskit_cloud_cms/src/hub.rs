//! Multi-tenant cluster CMS Hub managing isolated per-environment CMS spaces,
//! hosted Streamable HTTP MCP `2026-07-28` with scope enforcement,
//! mirror/fork/promote environments, Cloudflare `Cache-Tag` purge hooks,
//! and spend-cap write pausing (keeping public reads and exports always live).

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::RwLock;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::Path as AxumPath;
use axum::extract::Request;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::response::IntoResponse as _;
use axum::response::Response;
use axum::routing::any;
use axum::routing::get;
use axum::routing::post;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::access::TokenScope;
use leptoskit_cloud::cms::CmsQuotaLimits;
use leptoskit_cloud::cms::CmsSpaceSummary;
use leptoskit_cloud::cms::CmsTenantState;
use leptoskit_cloud::cms::CmsUsageReport;
use leptoskit_cloud::cms::EditorialRole;
use leptoskit_cloud::cms::mcp_path;
use leptoskit_cms::Actor;
use leptoskit_cms::CmsServerState;
use leptoskit_cms::MCP_PROTOCOL_VERSION;
use leptoskit_cms::MemoryCmsOrigin;
use leptoskit_cms::OriginFetch;
use leptoskit_cms::SlotValue;
use leptoskit_cms::cms_router;
use leptoskit_cms::dispatch_cms_mcp;
use leptoskit_config::CmsCacheConfig;
use leptoskit_config::CmsEnvironmentBinding;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use thiserror::Error;
use tower::ServiceExt as _;
use uuid::Uuid;

/// Errors returned by [`CmsHub`] control operations.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CmsHubError {
	#[error("CMS tenant `{0}` not found")]
	TenantNotFound(Uuid),
	#[error("CMS space `{0}/{1}/{2}` not found")]
	EnvironmentNotFound(String, String, String),
	#[error("CMS writes paused for tenant `{0}`: {1}")]
	WritesPaused(Uuid, String),
	#[error("authorization denied: {0}")]
	Forbidden(String),
	#[error("cannot promote from tenant `{0}` to itself")]
	SameTenantPromote(Uuid),
	#[error("CMS operation failed: {0}")]
	Operation(String),
}

/// Hook notified with edge `Cache-Tag` values whenever a tenant publishes or
/// rolls back content (wired to Cloudflare `purge_cache` in production).
pub trait CachePurger: Send + Sync {
	fn purge_tags(&self, tenant: Uuid, tags: &[String]);
}

/// In-memory [`CachePurger`] recording every purge batch for observability & tests.
#[derive(Default, Debug)]
pub struct RecordingCachePurger {
	events: RwLock<Vec<(Uuid, Vec<String>)>>,
}

impl RecordingCachePurger {
	/// Returns all recorded `(tenant, cache_tags)` purge batches in order.
	#[must_use]
	pub fn events(&self) -> Vec<(Uuid, Vec<String>)> {
		self.events.read().expect("purger lock").clone()
	}
}

impl CachePurger for RecordingCachePurger {
	fn purge_tags(&self, tenant: Uuid, tags: &[String]) {
		self.events
			.write()
			.expect("purger lock")
			.push((tenant, tags.to_vec()));
	}
}

/// Bearer token credential registered for hosted `/api/{org}/{project}/{env}/cms-mcp`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HubCredential {
	pub bearer: String,
	pub tenant: Uuid,
	pub role: EditorialRole,
	pub scopes: Vec<TokenScope>,
	pub actor_id: String,
}

/// Provisioning request for one environment's tenant on the hub.
#[derive(Clone, Debug)]
pub struct TenantRegistration {
	pub tenant: Uuid,
	pub organization: String,
	pub project: String,
	pub environment: String,
	pub space: String,
	pub site_origin: String,
	pub preview_secret: Vec<u8>,
	pub cache_config: CmsCacheConfig,
	pub binding: CmsEnvironmentBinding,
	/// Optional production tenant UUID when `binding` is `MirrorProduction` or `ForkProduction`.
	pub upstream_production: Option<Uuid>,
	pub quota: CmsQuotaLimits,
}

/// One change surfaced by [`CmsHub::promote`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromoteDiffItem {
	pub key: String,
	pub locale: String,
	pub source_revision: u64,
	pub target_previous_revision: Option<u64>,
	pub applied: bool,
}

#[derive(Clone)]
struct TenantSlot {
	reg: TenantRegistration,
	state: CmsServerState,
	spend_cap_hit: bool,
	api_requests: u64,
}

impl TenantSlot {
	fn usage(&self) -> CmsUsageReport {
		let entries = self.state.origin.list_published();
		CmsUsageReport {
			tenant: self.reg.tenant,
			entry_count: u64::try_from(entries.len()).unwrap_or(u64::MAX),
			media_bytes: 0,
			api_requests: self.api_requests,
			active_editors: 1,
		}
	}

	fn write_pause_reason(&self) -> Option<String> {
		let usage = self.usage();
		self.reg
			.quota
			.write_pause_reason(&usage, self.spend_cap_hit)
	}

	fn summary(&self) -> CmsSpaceSummary {
		let usage = self.usage();
		let pause = self.write_pause_reason();
		let writes_paused = pause.is_some();
		let state = match pause {
			Some(reason) => CmsTenantState::WritesPaused { reason },
			None => CmsTenantState::Serving,
		};
		CmsSpaceSummary {
			tenant: self.reg.tenant,
			space: self.reg.space.clone(),
			database: format!("cms_{}", self.reg.tenant.simple()),
			state,
			mcp_endpoint: mcp_path(
				&self.reg.organization,
				&self.reg.project,
				&self.reg.environment,
			),
			writes_paused,
			usage,
		}
	}
}

type EnvRouteKey = (String, String, String);

/// Shared multi-tenant cluster CMS Hub.
#[derive(Clone)]
pub struct CmsHub {
	tenants: Arc<RwLock<BTreeMap<Uuid, TenantSlot>>>,
	env_index: Arc<RwLock<BTreeMap<EnvRouteKey, Uuid>>>,
	credentials: Arc<RwLock<BTreeMap<String, HubCredential>>>,
	purger: Arc<dyn CachePurger>,
}

impl CmsHub {
	/// Creates an empty multi-tenant CMS Hub with the supplied `purger`.
	#[must_use]
	pub fn new(purger: Arc<dyn CachePurger>) -> Self {
		Self {
			tenants: Arc::new(RwLock::new(BTreeMap::new())),
			env_index: Arc::new(RwLock::new(BTreeMap::new())),
			credentials: Arc::new(RwLock::new(BTreeMap::new())),
			purger,
		}
	}

	/// Registers a tenant, applying its [`CmsEnvironmentBinding`] (`MirrorProduction`,
	/// `ForkProduction`, or `Isolated`).
	///
	/// # Errors
	///
	/// Returns [`CmsHubError::TenantNotFound`] if `upstream_production` is specified
	/// but not registered.
	pub fn register_tenant(&self, reg: TenantRegistration) -> Result<CmsSpaceSummary, CmsHubError> {
		let origin = Arc::new(MemoryCmsOrigin::new());

		if matches!(
			reg.binding,
			CmsEnvironmentBinding::MirrorProduction | CmsEnvironmentBinding::ForkProduction
		) && let Some(prod_id) = reg.upstream_production
		{
			let prod_entries = {
				let guard = self.tenants.read().expect("tenants lock");
				let prod = guard
					.get(&prod_id)
					.ok_or(CmsHubError::TenantNotFound(prod_id))?;
				prod.state.origin.list_published()
			};
			for entry in prod_entries {
				let _ = origin.publish(
					entry.key,
					entry.locale,
					entry.value,
					Actor::System,
					Some(format!("seeded from production tenant {prod_id}")),
				);
			}
		}

		let state = CmsServerState::new(
			origin,
			reg.cache_config.clone(),
			reg.preview_secret.clone(),
			reg.site_origin.clone(),
		);
		let env_key = (
			reg.organization.clone(),
			reg.project.clone(),
			reg.environment.clone(),
		);
		let tenant_id = reg.tenant;
		let slot = TenantSlot {
			reg,
			state,
			spend_cap_hit: false,
			api_requests: 0,
		};
		let summary = slot.summary();
		self.tenants
			.write()
			.expect("tenants lock")
			.insert(tenant_id, slot);
		self.env_index
			.write()
			.expect("env index lock")
			.insert(env_key, tenant_id);
		Ok(summary)
	}

	/// Registers a scoped bearer credential for hosted `/api/{org}/{project}/{env}/cms-mcp`.
	pub fn register_credential(&self, cred: HubCredential) {
		self.credentials
			.write()
			.expect("credentials lock")
			.insert(cred.bearer.clone(), cred);
	}

	/// Toggles spend-cap write pausing for `tenant`. Public reads and `/export`
	/// stay 100% available even while writes are paused.
	///
	/// # Errors
	///
	/// Returns [`CmsHubError::TenantNotFound`] if `tenant` does not exist.
	pub fn set_spend_cap_hit(
		&self,
		tenant: Uuid,
		hit: bool,
	) -> Result<CmsSpaceSummary, CmsHubError> {
		let mut guard = self.tenants.write().expect("tenants lock");
		let slot = guard
			.get_mut(&tenant)
			.ok_or(CmsHubError::TenantNotFound(tenant))?;
		slot.spend_cap_hit = hit;
		Ok(slot.summary())
	}

	/// Returns the current [`CmsSpaceSummary`] for `tenant`.
	#[must_use]
	pub fn tenant_summary(&self, tenant: Uuid) -> Option<CmsSpaceSummary> {
		self.tenants
			.read()
			.expect("tenants lock")
			.get(&tenant)
			.map(TenantSlot::summary)
	}

	/// Publishes a slot inside `tenant`, enforcing spend-cap/quota write pause
	/// and firing the edge `Cache-Tag` purge hook.
	///
	/// # Errors
	///
	/// Returns [`CmsHubError::WritesPaused`] if writes are paused, or
	/// [`CmsHubError::Operation`] if workflow gates reject the publish.
	pub fn publish_entry(
		&self,
		tenant: Uuid,
		key: &str,
		locale: &str,
		value: SlotValue,
		actor: Actor,
		note: Option<String>,
	) -> Result<u64, CmsHubError> {
		let state = {
			let guard = self.tenants.read().expect("tenants lock");
			let slot = guard
				.get(&tenant)
				.ok_or(CmsHubError::TenantNotFound(tenant))?;
			if let Some(reason) = slot.write_pause_reason() {
				return Err(CmsHubError::WritesPaused(tenant, reason));
			}
			slot.state.clone()
		};
		let published = state
			.origin
			.publish(key.to_owned(), locale.to_owned(), value, actor, note)
			.map_err(|e| CmsHubError::Operation(e.to_string()))?;
		if !published.cache_tags.is_empty() {
			self.purger.purge_tags(tenant, &published.cache_tags);
		}
		Ok(published.revision)
	}

	/// Reads a slot directly from `tenant`, automatically falling back to its
	/// `upstream_production` tenant when `binding == MirrorProduction` and the
	/// preview scratch overlay has not overridden the key.
	///
	/// # Errors
	///
	/// Returns [`CmsHubError::TenantNotFound`] if `tenant` does not exist.
	pub fn read_slot(
		&self,
		tenant: Uuid,
		key: &str,
		locale: &str,
	) -> Result<Option<SlotValue>, CmsHubError> {
		let (state, mirror_upstream) = {
			let guard = self.tenants.read().expect("tenants lock");
			let slot = guard
				.get(&tenant)
				.ok_or(CmsHubError::TenantNotFound(tenant))?;
			let upstream = if slot.reg.binding == CmsEnvironmentBinding::MirrorProduction {
				slot.reg.upstream_production
			} else {
				None
			};
			(slot.state.clone(), upstream)
		};

		if let OriginFetch::Value(entry) = state.origin.fetch_sync(key, locale, None) {
			return Ok(Some(entry.value));
		}
		if let Some(prod_id) = mirror_upstream {
			return self.read_slot(prod_id, key, locale);
		}
		Ok(None)
	}

	/// Promotes selected keys (or all published entries when `keys` is empty)
	/// from `from_tenant` (e.g. `staging`) into `to_tenant` (e.g. `production`).
	/// When `dry_run` is `true`, computes the exact diff without mutating `to_tenant`.
	///
	/// # Errors
	///
	/// Returns an error if either tenant is missing, writes are paused on
	/// `to_tenant`, or `from_tenant == to_tenant`.
	pub fn promote(
		&self,
		from_tenant: Uuid,
		to_tenant: Uuid,
		keys: &[String],
		actor: &Actor,
		dry_run: bool,
	) -> Result<Vec<PromoteDiffItem>, CmsHubError> {
		if from_tenant == to_tenant {
			return Err(CmsHubError::SameTenantPromote(from_tenant));
		}

		let (src_entries, dst_state, dst_pause) = {
			let guard = self.tenants.read().expect("tenants lock");
			let src = guard
				.get(&from_tenant)
				.ok_or(CmsHubError::TenantNotFound(from_tenant))?;
			let dst = guard
				.get(&to_tenant)
				.ok_or(CmsHubError::TenantNotFound(to_tenant))?;
			(
				src.state.origin.list_published(),
				dst.state.clone(),
				dst.write_pause_reason(),
			)
		};

		if !dry_run && let Some(reason) = dst_pause {
			return Err(CmsHubError::WritesPaused(to_tenant, reason));
		}

		let filter: BTreeSet<&str> = keys.iter().map(String::as_str).collect();
		let mut report = Vec::new();
		let mut purged_tags = Vec::new();

		for entry in src_entries {
			if !filter.is_empty() && !filter.contains(entry.key.as_str()) {
				continue;
			}
			let target_prev = match dst_state.origin.fetch_sync(&entry.key, &entry.locale, None) {
				OriginFetch::Value(existing) => Some(existing.revision),
				_ => None,
			};
			if !dry_run {
				let published = dst_state
					.origin
					.publish(
						entry.key.clone(),
						entry.locale.clone(),
						entry.value,
						actor.clone(),
						Some(format!("promoted from tenant {from_tenant}")),
					)
					.map_err(|e| CmsHubError::Operation(e.to_string()))?;
				purged_tags.extend(published.cache_tags);
			}
			report.push(PromoteDiffItem {
				key: entry.key,
				locale: entry.locale,
				source_revision: entry.revision,
				target_previous_revision: target_prev,
				applied: !dry_run,
			});
		}

		if !dry_run && !purged_tags.is_empty() {
			self.purger.purge_tags(to_tenant, &purged_tags);
		}
		Ok(report)
	}

	/// Builds the Axum HTTP router serving:
	/// - `GET /healthz`
	/// - `GET /t/{tenant_hex}/export` (always available even when writes are paused)
	/// - `ANY /t/{tenant_hex}/_leptoskit/cms/{*rest}` (isolated per-tenant CMS API)
	/// - `POST /api/{org}/{project}/{env}/cms-mcp` (scoped Streamable HTTP MCP `2026-07-28`)
	pub fn router(self) -> Router {
		Router::new()
			.route("/healthz", get(|| async { (StatusCode::OK, "ok") }))
			.route("/t/{tenant_hex}/export", get(handle_tenant_export))
			.route(
				"/t/{tenant_hex}/_leptoskit/cms/{*rest}",
				any(handle_tenant_cms_proxy),
			)
			.route(
				"/api/{org}/{project}/{env}/cms-mcp",
				post(handle_hosted_cms_mcp),
			)
			.with_state(self)
	}
}

async fn handle_tenant_export(
	State(hub): State<CmsHub>,
	AxumPath(tenant_hex): AxumPath<String>,
) -> Response {
	let Ok(tenant) = Uuid::parse_str(&tenant_hex) else {
		return (StatusCode::BAD_REQUEST, "invalid tenant id").into_response();
	};
	let maybe_state = {
		let guard = hub.tenants.read().expect("tenants lock");
		guard
			.get(&tenant)
			.map(|slot| (slot.summary(), slot.state.clone()))
	};
	let Some((summary, state)) = maybe_state else {
		return (StatusCode::NOT_FOUND, "tenant not found").into_response();
	};
	let entries = state.origin.list_published();
	(
		StatusCode::OK,
		Json(json!({
			"tenant": summary.tenant,
			"space": summary.space,
			"writes_paused": summary.writes_paused,
			"entries": entries,
		})),
	)
		.into_response()
}

async fn handle_tenant_cms_proxy(
	State(hub): State<CmsHub>,
	AxumPath((tenant_hex, rest)): AxumPath<(String, String)>,
	req: Request<Body>,
) -> Response {
	let Ok(tenant) = Uuid::parse_str(&tenant_hex) else {
		return (StatusCode::BAD_REQUEST, "invalid tenant id").into_response();
	};
	let (state, writes_paused) = {
		let mut guard = hub.tenants.write().expect("tenants lock");
		let Some(slot) = guard.get_mut(&tenant) else {
			return (StatusCode::NOT_FOUND, "tenant not found").into_response();
		};
		slot.api_requests = slot.api_requests.saturating_add(1);
		(slot.state.clone(), slot.write_pause_reason())
	};

	if req.method() != axum::http::Method::GET
		&& let Some(reason) = writes_paused
	{
		return (
			StatusCode::PAYMENT_REQUIRED,
			Json(json!({ "error": "writes_paused", "reason": reason })),
		)
			.into_response();
	}

	let query = req
		.uri()
		.query()
		.map(|q| format!("?{q}"))
		.unwrap_or_default();
	let forwarded_uri = format!("/_leptoskit/cms/{rest}{query}");
	let (parts, body) = req.into_parts();
	let mut builder = Request::builder().method(parts.method).uri(forwarded_uri);
	if let Some(headers) = builder.headers_mut() {
		*headers = parts.headers;
	}
	let Ok(forwarded) = builder.body(body) else {
		return StatusCode::BAD_REQUEST.into_response();
	};
	let sub_router = cms_router("/_leptoskit/cms", state);
	sub_router
		.oneshot(forwarded)
		.await
		.unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn handle_hosted_cms_mcp(
	State(hub): State<CmsHub>,
	AxumPath((org, project, env)): AxumPath<(String, String, String)>,
	headers: HeaderMap,
	Json(body): Json<Value>,
) -> Response {
	let Some(bearer) = headers
		.get("authorization")
		.and_then(|v| v.to_str().ok())
		.and_then(|raw| raw.strip_prefix("Bearer "))
	else {
		return (
			StatusCode::UNAUTHORIZED,
			Json(json!({ "error": "missing_bearer_token" })),
		)
			.into_response();
	};

	let tenant_id = {
		let idx = hub.env_index.read().expect("env index lock");
		idx.get(&(org, project, env)).copied()
	};
	let Some(tenant_id) = tenant_id else {
		return (
			StatusCode::NOT_FOUND,
			Json(json!({ "error": "space_not_found" })),
		)
			.into_response();
	};

	let cred = {
		let creds = hub.credentials.read().expect("credentials lock");
		creds.get(bearer).cloned()
	};
	let Some(cred) = cred else {
		return (
			StatusCode::UNAUTHORIZED,
			Json(json!({ "error": "invalid_token" })),
		)
			.into_response();
	};
	if cred.tenant != tenant_id {
		return (
			StatusCode::FORBIDDEN,
			Json(json!({ "error": "tenant_mismatch" })),
		)
			.into_response();
	}

	let required = required_permission_for_mcp(&body);
	if !cred.role.allows_with_scopes(required, Some(&cred.scopes)) {
		return (
			StatusCode::FORBIDDEN,
			Json(json!({
				"error": "insufficient_scope",
				"required_permission": required.name(),
			})),
		)
			.into_response();
	}

	let (state, writes_paused) = {
		let guard = hub.tenants.read().expect("tenants lock");
		let Some(slot) = guard.get(&tenant_id) else {
			return (StatusCode::NOT_FOUND, "tenant not found").into_response();
		};
		(slot.state.clone(), slot.write_pause_reason())
	};

	if matches!(required, Permission::CmsDraft | Permission::CmsPublish)
		&& let Some(reason) = writes_paused
	{
		return (
			StatusCode::PAYMENT_REQUIRED,
			Json(json!({ "error": "writes_paused", "reason": reason })),
		)
			.into_response();
	}

	let reply = dispatch_cms_mcp(&state, &body);
	if required == Permission::CmsPublish {
		let key = body["params"]["arguments"]["key"]
			.as_str()
			.unwrap_or_default();
		let locale = body["params"]["arguments"]["locale"]
			.as_str()
			.unwrap_or("en");
		if let OriginFetch::Value(entry) = state.origin.fetch_sync(key, locale, None)
			&& !entry.cache_tags.is_empty()
		{
			hub.purger.purge_tags(tenant_id, &entry.cache_tags);
		}
	}

	let mut resp_headers = HeaderMap::new();
	resp_headers.insert(
		axum::http::header::HeaderName::from_static("mcp-protocol-version"),
		HeaderValue::from_static(MCP_PROTOCOL_VERSION),
	);
	(StatusCode::OK, resp_headers, Json(reply)).into_response()
}

fn required_permission_for_mcp(body: &Value) -> Permission {
	let method = body.get("method").and_then(Value::as_str).unwrap_or("");
	if method != "tools/call" {
		return Permission::CmsRead;
	}
	let tool = body["params"]["name"].as_str().unwrap_or("");
	match tool {
		"cms_upsert_draft" | "cms_update_slot" | "cms_create_preview_url" => Permission::CmsDraft,
		"cms_publish" | "cms_schedule" | "cms_rollback" => Permission::CmsPublish,
		_ => Permission::CmsRead,
	}
}
