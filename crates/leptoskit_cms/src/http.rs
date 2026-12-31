//! Embedded Axum HTTP + Streamable HTTP MCP `2026-07-28` CMS router (behind
//! the optional `server` feature so public client/Wasm bundles pay 0 KiB).
//!
//! Serves:
//! - `GET /_leptoskit/cms/api/slots/{key}` (`ETag` `304`, `Cache-Tag`, `Cache-Control`, `LiveOnly` `no-store`)
//! - `GET /_leptoskit/cms/api/search`
//! - `GET /_leptoskit/cms/preview?token=...` (single-use signed preview redemption + `noindex`/`no-store`)
//! - `GET /_leptoskit/cms/media/{id}` (`nosniff` + `Content-Security-Policy: default-src 'none'; sandbox`)
//! - `POST /_leptoskit/cms/mcp` (Streamable HTTP MCP `2026-07-28` with CRDT `CollabRoom` draft merges)

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::RwLock;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use axum::Json;
use axum::Router;
use axum::extract::Path as AxumPath;
use axum::extract::Query;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::HeaderName;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use leptoskit_canvist::CollabRoom;
use leptoskit_config::CmsCacheConfig;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use crate::Actor;
use crate::BlockRegistry;
use crate::CmsSearchIndex;
use crate::FreshnessPolicy;
use crate::MediaPipeline;
use crate::MemoryCmsOrigin;
use crate::OriginFetch;
use crate::PreviewScope;
use crate::PreviewSigner;
use crate::RedirectTable;
use crate::ReleaseManager;
use crate::RichText;
use crate::SlotValue;

/// Latest MCP protocol revision advertised by the CMS Streamable HTTP endpoint.
pub const MCP_PROTOCOL_VERSION: &str = "2026-07-28";

/// Shared runtime state mounted on an Axum router (embedded in-app or inside
/// `leptoskit-cloud-cms`).
#[derive(Clone)]
pub struct CmsServerState {
	pub origin: Arc<MemoryCmsOrigin>,
	pub cache_config: CmsCacheConfig,
	pub preview_signer: Arc<PreviewSigner>,
	pub releases: ReleaseManager,
	pub media: MediaPipeline,
	pub blocks: BlockRegistry,
	pub rooms: Arc<RwLock<BTreeMap<String, CollabRoom>>>,
	pub site_origin: String,
}

impl CmsServerState {
	/// Builds a server state around `origin` with safe defaults.
	#[must_use]
	pub fn new(
		origin: Arc<MemoryCmsOrigin>,
		cache_config: CmsCacheConfig,
		preview_secret: impl Into<Vec<u8>>,
		site_origin: impl Into<String>,
	) -> Self {
		Self {
			origin,
			cache_config,
			preview_signer: Arc::new(PreviewSigner::new(preview_secret)),
			releases: ReleaseManager::new(),
			media: MediaPipeline::default(),
			blocks: BlockRegistry::new(),
			rooms: Arc::new(RwLock::new(BTreeMap::new())),
			site_origin: site_origin.into().trim_end_matches('/').to_owned(),
		}
	}

	/// Applies an agent or human draft edit inside the live Canvist CRDT room
	/// for `patch.key` so concurrent human edits are preserved, never clobbered.
	///
	/// # Errors
	///
	/// Returns an error if the Canvist CRDT room rejects the operation against
	/// relay safety limits.
	pub fn merge_draft_into_room(&self, patch: RoomDraftPatch<'_>) -> Result<String, String> {
		let room_id = format!("{}:{}", patch.key, patch.locale);
		let merged_md = {
			let mut rooms = self.rooms.write().expect("rooms lock");
			let room = rooms
				.entry(room_id.clone())
				.or_insert_with(|| CollabRoom::new(&room_id));
			room.upsert_block(
				patch.peer_id,
				patch.block_id,
				"paragraph",
				patch.markdown_text,
				patch.order_key,
			)
			.map_err(|e| e.to_string())?;
			room.to_markdown()
		};
		self.origin.save_draft(
			patch.key.to_owned(),
			patch.locale.to_owned(),
			SlotValue::RichText(RichText::from_markdown(&merged_md)),
			patch.actor,
			patch.note,
		);
		Ok(merged_md)
	}
}

/// Parameters for applying a collaborative draft edit into a live Canvist CRDT room.
pub struct RoomDraftPatch<'a> {
	pub key: &'a str,
	pub locale: &'a str,
	pub peer_id: &'a str,
	pub block_id: &'a str,
	pub markdown_text: &'a str,
	pub order_key: u64,
	pub actor: Actor,
	pub note: Option<String>,
}

fn current_time_ms() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Resolves a `301 Moved Permanently` response if `path` matches a registered
/// redirect in `redirects`.
#[must_use]
pub fn resolve_redirect_response(redirects: &RedirectTable, path: &str) -> Option<Response> {
	let target = redirects.resolve(path)?;
	let mut headers = HeaderMap::new();
	if let Ok(val) = HeaderValue::from_str(target) {
		headers.insert(HeaderName::from_static("location"), val);
	}
	Some((StatusCode::MOVED_PERMANENTLY, headers).into_response())
}

/// Mounts the complete CMS HTTP + Streamable HTTP MCP `2026-07-28` router under
/// `studio_path` (default `"/_leptoskit/cms"`).
pub fn cms_router(studio_path: &str, state: CmsServerState) -> Router {
	let base = studio_path.trim_end_matches('/');
	let sub = Router::new()
		.route("/api/slots/{key}", get(handle_get_slot))
		.route("/api/search", get(handle_search))
		.route("/preview", get(handle_preview))
		.route("/media/{id}", get(handle_get_media))
		.route("/mcp", post(handle_mcp))
		.with_state(state);
	if base.is_empty() {
		sub
	} else {
		Router::new().nest(base, sub)
	}
}

#[derive(Deserialize)]
struct SlotQuery {
	locale: Option<String>,
	freshness: Option<String>,
}

async fn handle_get_slot(
	State(state): State<CmsServerState>,
	AxumPath(key): AxumPath<String>,
	Query(query): Query<SlotQuery>,
	req_headers: HeaderMap,
) -> Response {
	let locale = query.locale.as_deref().unwrap_or("en");
	let if_none_match = req_headers
		.get("if-none-match")
		.and_then(|v| v.to_str().ok());

	let base_policy = match query.freshness.as_deref() {
		Some("live-only" | "no-stale") => FreshnessPolicy::LiveOnly,
		Some("immutable") => FreshnessPolicy::Immutable,
		_ => FreshnessPolicy::default(),
	};
	let effective_policy = base_policy.resolve(&state.cache_config, &key);
	let cache_control = effective_policy.http_cache_control();

	match state.origin.fetch_sync(&key, locale, if_none_match) {
		OriginFetch::NotModified => {
			let mut headers = HeaderMap::new();
			insert_header(&mut headers, "cache-control", &cache_control);
			(StatusCode::NOT_MODIFIED, headers).into_response()
		}
		OriginFetch::NotFound => (
			StatusCode::NOT_FOUND,
			Json(json!({"error": "not_found", "key": key, "locale": locale})),
		)
			.into_response(),
		OriginFetch::Value(entry) => {
			let mut headers = HeaderMap::new();
			insert_header(&mut headers, "cache-control", &cache_control);
			insert_header(&mut headers, "etag", &entry.etag);
			if !entry.cache_tags.is_empty() && !effective_policy.forbids_stale() {
				insert_header(&mut headers, "cache-tag", &entry.cache_tags.join(","));
			}
			(StatusCode::OK, headers, Json(entry)).into_response()
		}
	}
}

#[derive(Deserialize)]
struct SearchQuery {
	q: String,
	locale: Option<String>,
	prefix: Option<String>,
	limit: Option<usize>,
}

async fn handle_search(
	State(state): State<CmsServerState>,
	Query(query): Query<SearchQuery>,
) -> Response {
	let index = CmsSearchIndex::from_entries(&state.origin.list_published());
	let hits = index.search(
		&query.q,
		query.locale.as_deref(),
		query.prefix.as_deref(),
		query.limit.unwrap_or(20).min(100),
	);
	(StatusCode::OK, Json(json!({ "hits": hits }))).into_response()
}

#[derive(Deserialize)]
struct PreviewQuery {
	token: String,
}

async fn handle_preview(
	State(state): State<CmsServerState>,
	Query(query): Query<PreviewQuery>,
) -> Response {
	let mut headers = HeaderMap::new();
	for (k, v) in PreviewSigner::isolation_headers() {
		insert_header(&mut headers, k, v);
	}
	match state
		.preview_signer
		.redeem_once(&query.token, current_time_ms())
	{
		Ok(session) => {
			let cookie = PreviewSigner::format_cookie_header(
				&session.nonce,
				900,
				state.site_origin.starts_with("https://"),
			);
			insert_header(&mut headers, "set-cookie", &cookie);
			(
				StatusCode::OK,
				headers,
				Json(json!({
					"preview": true,
					"scope": session.scope,
				})),
			)
				.into_response()
		}
		Err(err) => (
			StatusCode::UNAUTHORIZED,
			headers,
			Json(json!({ "error": err.to_string() })),
		)
			.into_response(),
	}
}

async fn handle_get_media(
	State(state): State<CmsServerState>,
	AxumPath(id): AxumPath<String>,
) -> Response {
	let Some((record, bytes)) = state.media.get_blob(&id) else {
		return StatusCode::NOT_FOUND.into_response();
	};
	let mut headers = HeaderMap::new();
	insert_header(&mut headers, "content-type", record.format.mime_type());
	for (k, v) in MediaPipeline::security_headers() {
		insert_header(&mut headers, k, v);
	}
	(StatusCode::OK, headers, bytes).into_response()
}

async fn handle_mcp(State(state): State<CmsServerState>, Json(body): Json<Value>) -> Response {
	let response = dispatch_cms_mcp(&state, &body);
	let mut headers = HeaderMap::new();
	insert_header(&mut headers, "mcp-protocol-version", MCP_PROTOCOL_VERSION);
	(StatusCode::OK, headers, Json(response)).into_response()
}

/// Dispatches one Streamable HTTP MCP `2026-07-28` JSON-RPC request directly
/// against `state` (callable in-process for unit tests and hosted Cloud hubs).
#[must_use]
pub fn dispatch_cms_mcp(state: &CmsServerState, req: &Value) -> Value {
	let id = req.get("id").cloned().unwrap_or(Value::Null);
	let method = req.get("method").and_then(Value::as_str).unwrap_or("");
	let params = req.get("params");

	let result = match method {
		"initialize" => json!({
			"protocolVersion": MCP_PROTOCOL_VERSION,
			"capabilities": {
				"tools": {},
				"resources": {},
			},
			"serverInfo": {
				"name": "leptoskit-cms-mcp",
				"version": env!("CARGO_PKG_VERSION"),
			},
		}),
		"resources/list" => json!({
			"resources": [
				{
					"uri": "cms://schema",
					"name": "CMS Schema",
					"mimeType": "application/json",
				},
				{
					"uri": "ui://cms/preview-card",
					"name": "CMS Preview Card",
					"mimeType": "text/html",
				}
			]
		}),
		"resources/read" => match read_mcp_resource(state, params) {
			Ok(contents) => json!({ "contents": contents }),
			Err(msg) => return mcp_error(&id, -32602, &msg),
		},
		"tools/list" => json!({ "tools": mcp_tool_schemas() }),
		"tools/call" => call_mcp_tool(state, params),
		other => return mcp_error(&id, -32601, &format!("unknown MCP method `{other}`")),
	};

	json!({
		"jsonrpc": "2.0",
		"id": id,
		"result": result,
	})
}

fn read_mcp_resource(state: &CmsServerState, params: Option<&Value>) -> Result<Value, String> {
	let uri = params
		.and_then(|p| p.get("uri"))
		.and_then(Value::as_str)
		.ok_or_else(|| "missing `uri`".to_owned())?;
	if uri == "cms://schema" {
		let payload = json!({
			"blocks": state.blocks.descriptors(),
			"cache": state.cache_config,
			"published_count": state.origin.list_published().len(),
		});
		return Ok(json!([{
			"uri": uri,
			"mimeType": "application/json",
			"text": serde_json::to_string_pretty(&payload).unwrap_or_default(),
		}]));
	}
	if uri == "ui://cms/preview-card" {
		return Ok(json!([{
			"uri": uri,
			"mimeType": "text/html",
			"text": "<section data-lk-cms-preview-card><h1>LeptosKit CMS Preview</h1></section>",
		}]));
	}
	if let Some(key) = uri.strip_prefix("cms://entry/") {
		let entry = state.origin.fetch_sync(key, "en", None);
		let payload = match entry {
			OriginFetch::Value(e) => serde_json::to_string_pretty(&e).unwrap_or_default(),
			_ => return Err(format!("entry `{key}` not found")),
		};
		return Ok(json!([{
			"uri": uri,
			"mimeType": "application/json",
			"text": payload,
		}]));
	}
	Err(format!("unknown CMS resource `{uri}`"))
}

fn mcp_tool_schemas() -> Value {
	json!([
		{ "name": "cms_list_entries", "description": "List published CMS entries" },
		{ "name": "cms_search", "description": "Full-text search across published CMS content" },
		{ "name": "cms_upsert_draft", "description": "Merge a draft block edit via Canvist CRDT without clobbering concurrent human edits" },
		{ "name": "cms_update_slot", "description": "Save a typed draft update for a named slot" },
		{ "name": "cms_create_preview_url", "description": "Mint a short-lived signed single-use preview URL" },
		{ "name": "cms_diff", "description": "Compare active published content against current draft" },
		{ "name": "cms_publish", "description": "Publish a slot or draft (enforces workflow review & allow_agent_publish gates)" },
		{ "name": "cms_schedule", "description": "Schedule a named Content Release for a UTC timestamp" },
		{ "name": "cms_rollback", "description": "Atomically roll back a slot to an earlier immutable revision" }
	])
}

fn call_mcp_tool(state: &CmsServerState, params: Option<&Value>) -> Value {
	let Some(params) = params else {
		return mcp_tool_err("missing params");
	};
	let Some(name) = params.get("name").and_then(Value::as_str) else {
		return mcp_tool_err("missing tool name");
	};
	let args = params
		.get("arguments")
		.cloned()
		.unwrap_or_else(|| json!({}));

	match name {
		"cms_list_entries" => mcp_tool_ok(&json!({ "entries": state.origin.list_published() })),
		"cms_search" => mcp_search(state, &args),
		"cms_upsert_draft" => mcp_upsert_draft(state, &args),
		"cms_update_slot" => mcp_update_slot(state, &args),
		"cms_create_preview_url" => mcp_create_preview_url(state, &args),
		"cms_diff" => mcp_diff(state, &args),
		"cms_publish" => mcp_publish(state, &args),
		"cms_schedule" => mcp_schedule(state, &args),
		"cms_rollback" => mcp_rollback(state, &args),
		other => mcp_tool_err(&format!("unknown CMS MCP tool `{other}`")),
	}
}

fn mcp_search(state: &CmsServerState, args: &Value) -> Value {
	let q = args.get("query").and_then(Value::as_str).unwrap_or("");
	let locale = args.get("locale").and_then(Value::as_str);
	let index = CmsSearchIndex::from_entries(&state.origin.list_published());
	let hits = index.search(q, locale, None, 20);
	mcp_tool_ok(&json!({ "hits": hits }))
}

fn mcp_upsert_draft(state: &CmsServerState, args: &Value) -> Value {
	let Some(key) = args.get("key").and_then(Value::as_str) else {
		return mcp_tool_err("`key` is required");
	};
	let Some(markdown) = args.get("markdown").and_then(Value::as_str) else {
		return mcp_tool_err("`markdown` is required");
	};
	let locale = args.get("locale").and_then(Value::as_str).unwrap_or("en");
	let block_id = args
		.get("block_id")
		.and_then(Value::as_str)
		.unwrap_or("agent-block");
	let order_key = args.get("order_key").and_then(Value::as_u64).unwrap_or(100);
	let token_id = args
		.get("token_id")
		.and_then(Value::as_str)
		.unwrap_or("mcp-agent");
	let peer_id = format!("token:{token_id}");
	match state.merge_draft_into_room(RoomDraftPatch {
		key,
		locale,
		peer_id: &peer_id,
		block_id,
		markdown_text: markdown,
		order_key,
		actor: Actor::Agent {
			token_id: token_id.to_owned(),
		},
		note: args
			.get("note")
			.and_then(Value::as_str)
			.map(ToOwned::to_owned),
	}) {
		Ok(merged) => {
			mcp_tool_ok(&json!({ "key": key, "locale": locale, "merged_markdown": merged }))
		}
		Err(err) => mcp_tool_err(&err),
	}
}

fn mcp_update_slot(state: &CmsServerState, args: &Value) -> Value {
	let Some(key) = args.get("key").and_then(Value::as_str) else {
		return mcp_tool_err("`key` is required");
	};
	let Some(text) = args.get("text").and_then(Value::as_str) else {
		return mcp_tool_err("`text` is required");
	};
	let locale = args.get("locale").and_then(Value::as_str).unwrap_or("en");
	let rec = state.origin.save_draft(
		key.to_owned(),
		locale.to_owned(),
		SlotValue::Text(text.to_owned()),
		Actor::Agent {
			token_id: "mcp-agent".to_owned(),
		},
		None,
	);
	mcp_tool_ok(&json!({ "draft": rec }))
}

fn mcp_create_preview_url(state: &CmsServerState, args: &Value) -> Value {
	let key = args
		.get("key")
		.and_then(Value::as_str)
		.map(ToOwned::to_owned);
	let release = args
		.get("release")
		.and_then(Value::as_str)
		.map(ToOwned::to_owned);
	let now = current_time_ms();
	let nonce = format!("prv-{now}");
	let token = state.preview_signer.mint_token(
		PreviewScope {
			space: "default".to_owned(),
			env: "production".to_owned(),
			key,
			release,
		},
		nonce,
		now,
		15 * 60 * 1_000,
	);
	let url = format!("{}/_leptoskit/cms/preview?token={token}", state.site_origin);
	mcp_tool_ok(&json!({ "preview_url": url, "expires_in_seconds": 900 }))
}

fn mcp_diff(state: &CmsServerState, args: &Value) -> Value {
	let Some(key) = args.get("key").and_then(Value::as_str) else {
		return mcp_tool_err("`key` is required");
	};
	let locale = args.get("locale").and_then(Value::as_str).unwrap_or("en");
	let published = match state.origin.fetch_sync(key, locale, None) {
		OriginFetch::Value(e) => Some(e.value),
		_ => None,
	};
	let draft = state.origin.draft(key, locale).map(|d| d.value);
	mcp_tool_ok(&json!({ "key": key, "locale": locale, "published": published, "draft": draft }))
}

fn mcp_publish(state: &CmsServerState, args: &Value) -> Value {
	let Some(key) = args.get("key").and_then(Value::as_str) else {
		return mcp_tool_err("`key` is required");
	};
	let locale = args.get("locale").and_then(Value::as_str).unwrap_or("en");
	let actor_kind = args
		.get("actor_kind")
		.and_then(Value::as_str)
		.unwrap_or("agent");
	let actor = if actor_kind == "human" {
		Actor::Human {
			id: args
				.get("actor_id")
				.and_then(Value::as_str)
				.unwrap_or("reviewer")
				.to_owned(),
		}
	} else {
		Actor::Agent {
			token_id: args
				.get("actor_id")
				.and_then(Value::as_str)
				.unwrap_or("mcp-agent")
				.to_owned(),
		}
	};
	let val = if let Some(text) = args.get("text").and_then(Value::as_str) {
		SlotValue::Text(text.to_owned())
	} else if let Some(draft) = state.origin.draft(key, locale) {
		draft.value
	} else {
		return mcp_tool_err("no draft or `text` supplied");
	};
	match state
		.origin
		.publish(key.to_owned(), locale.to_owned(), val, actor, None)
	{
		Ok(entry) => mcp_tool_ok(&json!({ "published": entry })),
		Err(err) => mcp_tool_err(&err.to_string()),
	}
}

fn mcp_schedule(state: &CmsServerState, args: &Value) -> Value {
	let Some(release) = args.get("release").and_then(Value::as_str) else {
		return mcp_tool_err("`release` is required");
	};
	let Some(at_ms) = args.get("publish_at_ms").and_then(Value::as_u64) else {
		return mcp_tool_err("`publish_at_ms` is required");
	};
	match state.releases.schedule_release(release, at_ms) {
		Ok(()) => mcp_tool_ok(&json!({ "release": release, "scheduled_at_ms": at_ms })),
		Err(err) => mcp_tool_err(&err.to_string()),
	}
}

fn mcp_rollback(state: &CmsServerState, args: &Value) -> Value {
	let Some(key) = args.get("key").and_then(Value::as_str) else {
		return mcp_tool_err("`key` is required");
	};
	let Some(revision) = args.get("revision").and_then(Value::as_u64) else {
		return mcp_tool_err("`revision` is required");
	};
	let locale = args.get("locale").and_then(Value::as_str).unwrap_or("en");
	match state.origin.rollback(
		key,
		locale,
		revision,
		Actor::Human {
			id: "mcp".to_owned(),
		},
	) {
		Ok(entry) => mcp_tool_ok(&json!({ "rolled_back": entry })),
		Err(err) => mcp_tool_err(&err.to_string()),
	}
}

fn mcp_tool_ok(payload: &Value) -> Value {
	json!({
		"content": [{ "type": "text", "text": serde_json::to_string_pretty(payload).unwrap_or_default() }],
	})
}

fn mcp_tool_err(msg: &str) -> Value {
	json!({
		"content": [{ "type": "text", "text": msg }],
		"isError": true,
	})
}

fn mcp_error(id: &Value, code: i64, message: &str) -> Value {
	json!({
		"jsonrpc": "2.0",
		"id": id,
		"error": { "code": code, "message": message },
	})
}

fn insert_header(headers: &mut HeaderMap, name: &'static str, value: &str) {
	if let (Ok(k), Ok(v)) = (
		HeaderName::from_bytes(name.as_bytes()),
		HeaderValue::from_str(value),
	) {
		headers.insert(k, v);
	}
}
