//! Axum Streamable HTTP router for `leptoskit_mcp` (`POST /mcp`, CORS,
//! pre-auth body cap, browser `Origin` allowlist, per-caller rate limit,
//! dual OAuth 2.1 + PAT auth, `/.well-known/openai-apps-challenge`,
//! `/.well-known/mcp-connect.json`, and `/mcp/tokens` PAT management).

use std::convert::Infallible;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::HeaderName;
use axum::http::HeaderValue;
use axum::http::Method;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::response::sse::Event as SseEvent;
use axum::response::sse::Sse;
use axum::routing::get;
use axum::routing::post;
use leptoskit_config::McpAuthMode;
use serde_json::json;
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::BroadcastStream;

#[cfg(any(feature = "postgres", feature = "sqlite"))]
use crate::auth::AuthKind;
use crate::auth::Caller;
use crate::auth::extract_bearer;
use crate::auth::format_www_authenticate;
use crate::dispatch::DispatchOutcome;
use crate::dispatch::RequestMeta;
use crate::error::McpError;
use crate::protocol::PROTOCOL_VERSION_LATEST;
use crate::server::Server;

const MCP_ALLOW_HEADERS: &str = "authorization, content-type, dpop, mcp-protocol-version, \
	mcp-session-id, mcp-method, mcp-name, last-event-id";
const MCP_EXPOSE_HEADERS: &str = "www-authenticate, mcp-protocol-version";

impl Server {
	/// Builds the Axum [`Router`] serving:
	///
	/// - `POST <path>` (Streamable HTTP MCP `2026-07-28` + legacy stateless)
	/// - `OPTIONS <path>` (MCP CORS preflight)
	/// - `GET` / `DELETE <path>` (`405 Method Not Allowed` with `Allow: POST, OPTIONS`)
	/// - `GET <path>/events` (caller-scoped SSE event stream when `events_enabled`)
	/// - `GET /.well-known/openai-apps-challenge` (when configured)
	/// - `GET /.well-known/mcp-connect.json` (when `serve_connect_metadata` is enabled)
	/// - `GET`/`POST /mcp-tokens` and `DELETE /mcp-tokens/{id}` (when DB-backed PATs are enabled)
	pub fn router(&self) -> Router {
		self.router_for()
	}

	/// Builds the Axum [`Router<S>`] for merging directly into an application
	/// router with custom state `S`, serving the same endpoints as
	/// [`Self::router`].
	pub fn router_for<S>(&self) -> Router<S>
	where
		S: Clone + Send + Sync + 'static,
	{
		let path = self.inner.path.clone();
		let mut router = Router::new()
			.route(
				&path,
				post(handle_mcp_post)
					.options(handle_mcp_options)
					.get(handle_method_not_allowed)
					.delete(handle_method_not_allowed),
			)
			.route(
				"/.well-known/openai-apps-challenge",
				get(handle_openai_challenge),
			)
			.route(
				"/.well-known/mcp-connect.json",
				get(handle_connect_metadata),
			);

		if self.inner.events_enabled {
			let events_path = format!("{path}/events");
			router = router.route(
				&events_path,
				get(handle_mcp_events).options(handle_mcp_options),
			);
		}

		#[cfg(any(feature = "postgres", feature = "sqlite"))]
		if self.inner.pat.is_some() {
			router = router
				.route("/mcp-tokens", get(handle_list_pats).post(handle_create_pat))
				.route("/mcp-tokens/{id}", axum::routing::delete(handle_revoke_pat));
		}

		router.with_state(self.clone())
	}

	/// Tower layer that verifies Personal Access Tokens on [`Self::path`]
	/// ahead of `IdpLayer` and attaches a [`leptoskit_auth::Delegation`], allowing
	/// both OAuth 2.1 tokens and PATs to share the same `/mcp` endpoint.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	#[must_use]
	pub fn layer(&self) -> McpLayer {
		McpLayer {
			server: self.clone(),
		}
	}
}

/// Tower layer returned by [`Server::layer`] for dual OAuth + PAT composition.
#[cfg(any(feature = "postgres", feature = "sqlite"))]
#[derive(Clone)]
pub struct McpLayer {
	server: Server,
}

#[cfg(any(feature = "postgres", feature = "sqlite"))]
impl<S> tower::Layer<S> for McpLayer {
	type Service = McpService<S>;

	fn layer(&self, inner: S) -> Self::Service {
		McpService {
			inner,
			server: self.server.clone(),
		}
	}
}

/// Tower service produced by [`McpLayer`].
#[cfg(any(feature = "postgres", feature = "sqlite"))]
#[derive(Clone)]
pub struct McpService<S> {
	inner: S,
	server: Server,
}

#[cfg(any(feature = "postgres", feature = "sqlite"))]
impl<S> tower::Service<Request<Body>> for McpService<S>
where
	S: tower::Service<Request<Body>, Response = Response> + Clone + Send + 'static,
	S::Future: Send + 'static,
{
	type Error = S::Error;
	type Future =
		std::pin::Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;
	type Response = Response;

	fn poll_ready(
		&mut self,
		cx: &mut std::task::Context<'_>,
	) -> std::task::Poll<Result<(), Self::Error>> {
		self.inner.poll_ready(cx)
	}

	fn call(&mut self, mut request: Request<Body>) -> Self::Future {
		let mut inner = self.inner.clone();
		let server = self.server.clone();
		Box::pin(async move {
			let req_path = request.uri().path();
			let matches_mcp = req_path == server.inner.path
				|| (server.inner.events_enabled
					&& req_path.strip_prefix(&server.inner.path) == Some("/events"));
			if matches_mcp
				&& server.inner.auth_mode.uses_pat()
				&& let Some(pat) = server.pat_service()
				&& let Some(token) = extract_bearer(request.headers())
				&& token.starts_with(pat.prefix())
			{
				let token = token.to_owned();
				let headers = request.headers().clone();
				if let Some(rejected) = check_origin(&server, &headers) {
					return Ok(rejected);
				}

				let metadata_url = resource_metadata_url(&server, &headers);
				match pat.verify(&token).await {
					Ok(Some(verified)) => {
						request.extensions_mut().insert(verified.to_delegation());
					}
					Ok(None) => {
						let mut resp = invalid_token_response(
							metadata_url.as_deref(),
							"invalid or revoked token",
						);
						apply_cors_headers(&headers, resp.headers_mut());
						return Ok(resp);
					}
					Err(_) => return Ok(StatusCode::INTERNAL_SERVER_ERROR.into_response()),
				}
			}
			inner.call(request).await
		})
	}
}

async fn handle_mcp_options(State(server): State<Server>, headers: HeaderMap) -> Response {
	if let Some(rejected) = check_origin(&server, &headers) {
		return rejected;
	}

	let mut response = StatusCode::NO_CONTENT.into_response();
	apply_cors_headers(&headers, response.headers_mut());
	response
}

async fn handle_method_not_allowed(State(server): State<Server>, headers: HeaderMap) -> Response {
	if let Some(rejected) = check_origin(&server, &headers) {
		return rejected;
	}

	let mut response = (
		StatusCode::METHOD_NOT_ALLOWED,
		[(header::ALLOW, "POST, OPTIONS")],
	)
		.into_response();
	apply_cors_headers(&headers, response.headers_mut());
	response
}

async fn handle_mcp_post(State(server): State<Server>, request: Request<Body>) -> Response {
	let headers = request.headers().clone();

	// 1. Strict browser Origin allowlist check BEFORE auth or body reads.
	if let Some(rejected) = check_origin(&server, &headers) {
		return rejected;
	}

	// 2. Pre-auth body size cap -> 413 Payload Too Large.
	let max_bytes = server.inner.max_body_bytes;

	if let Some(len) = headers
		.get(header::CONTENT_LENGTH)
		.and_then(|v| v.to_str().ok())
		.and_then(|v| v.parse::<usize>().ok())
		&& len > max_bytes
	{
		return payload_too_large(&headers, max_bytes);
	}
	let (parts, body) = request.into_parts();
	let Ok(bytes) = axum::body::to_bytes(body, max_bytes).await else {
		return payload_too_large(&headers, max_bytes);
	};

	// 3. Resolve caller identity (IdpLayer Delegation, direct IdP JWT, PAT, or BearerVerifier).
	let metadata_url = resource_metadata_url(&server, &parts.headers);

	let caller = match resolve_caller(&server, &parts, metadata_url.as_deref()).await {
		Ok(caller) => caller,
		Err(mut response) => {
			apply_cors_headers(&headers, response.headers_mut());
			return *response;
		}
	};

	// 4. Per-caller sliding-window rate limit -> 429 Too Many Requests.
	if let Err(retry_after) = server
		.inner
		.rate_limiter
		.check(&caller.identity_key, server.inner.rate_limit_per_minute)
	{
		let mut response = (
			StatusCode::TOO_MANY_REQUESTS,
			[
				(header::RETRY_AFTER, retry_after.to_string()),
				(header::CACHE_CONTROL, "no-store".to_owned()),
			],
			Json(json!({
				"jsonrpc": "2.0",
				"id": null,
				"error": {
					"code": -32603,
					"message": format!("rate limited; retry after {retry_after}s"),
					"data": { "retryAfterSecs": retry_after }
				}
			})),
		)
			.into_response();
		apply_cors_headers(&headers, response.headers_mut());

		return response;
	}

	// 5. Decode UTF-8 body and dispatch JSON-RPC.
	let Ok(text) = std::str::from_utf8(&bytes) else {
		let mut response = (
			StatusCode::BAD_REQUEST,
			Json(json!({
				"jsonrpc": "2.0",
				"id": null,
				"error": { "code": -32700, "message": "request body must be valid UTF-8" }
			})),
		)
			.into_response();
		apply_cors_headers(&headers, response.headers_mut());

		return response;
	};

	let meta = extract_request_meta(&headers, metadata_url);

	let mut response = match server.dispatch_raw(text, &caller, &meta).await {
		DispatchOutcome::Response(body) => (StatusCode::OK, Json(body)).into_response(),
		DispatchOutcome::BadRequest(body) => (StatusCode::BAD_REQUEST, Json(body)).into_response(),
		DispatchOutcome::Accepted => StatusCode::ACCEPTED.into_response(),
	};

	response.headers_mut().insert(
		HeaderName::from_static("mcp-protocol-version"),
		HeaderValue::from_static(PROTOCOL_VERSION_LATEST),
	);
	response
		.headers_mut()
		.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	apply_cors_headers(&headers, response.headers_mut());
	response
}

async fn handle_mcp_events(State(server): State<Server>, request: Request<Body>) -> Response {
	let headers = request.headers().clone();

	if let Some(rejected) = check_origin(&server, &headers) {
		return rejected;
	}

	let (parts, _body) = request.into_parts();
	let metadata_url = resource_metadata_url(&server, &parts.headers);

	let caller = match resolve_caller(&server, &parts, metadata_url.as_deref()).await {
		Ok(caller) => caller,
		Err(mut response) => {
			apply_cors_headers(&headers, response.headers_mut());
			return *response;
		}
	};

	let caller_key = caller.identity_key;
	let rx = server.event_hub().subscribe_stream();
	let stream = BroadcastStream::new(rx).filter_map(move |item| {
		let envelope = item.ok()?;
		if envelope
			.owner_key
			.as_deref()
			.is_some_and(|owner| owner != caller_key)
		{
			return None;
		}
		let payload = serde_json::to_string(&envelope).ok()?;
		Some(Ok::<SseEvent, Infallible>(
			SseEvent::default()
				.id(envelope.id)
				.event(envelope.topic)
				.data(payload),
		))
	});

	let mut response = Sse::new(stream).into_response();
	response
		.headers_mut()
		.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	apply_cors_headers(&headers, response.headers_mut());
	response
}

async fn handle_openai_challenge(State(server): State<Server>) -> Response {
	match &server.inner.openai_domain_challenge {
		Some(token) => (
			StatusCode::OK,
			[(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
			token.clone(),
		)
			.into_response(),
		None => StatusCode::NOT_FOUND.into_response(),
	}
}

async fn handle_connect_metadata(State(server): State<Server>, headers: HeaderMap) -> Response {
	if !server.inner.serve_connect_metadata {
		return StatusCode::NOT_FOUND.into_response();
	}

	let manifest = server.manifest();
	let base_url = resolve_site_origin(&server, &headers);
	let endpoint = base_url.as_deref().map_or_else(
		|| manifest.path.clone(),
		|origin| format!("{origin}{}", manifest.path),
	);

	Json(crate::manifest::ConnectMetadata {
		name: manifest.name,
		title: manifest.title,
		version: manifest.version,
		description: manifest.description,
		endpoint,
		path: manifest.path,
		protocol_version: manifest.protocol_version,
		supported_versions: manifest.supported_versions,
		auth_mode: manifest.auth_mode,
		pat_enabled: server.inner.auth_mode.uses_pat(),
		oauth_enabled: server.inner.auth_mode.uses_idp(),
		levels: manifest.levels,
		tool_count: manifest.tools.len(),
	})
	.into_response()
}

fn check_origin(server: &Server, headers: &HeaderMap) -> Option<Response> {
	let origin = headers
		.get(header::ORIGIN)
		.and_then(|v| v.to_str().ok())
		.map(str::trim)
		.filter(|v| !v.is_empty())?;

	let own_origin = server
		.inner
		.site_url
		.as_deref()
		.and_then(extract_origin_from_url);

	let allowed = server
		.inner
		.allowed_origins
		.iter()
		.any(|candidate| candidate.trim().eq_ignore_ascii_case(origin))
		|| own_origin
			.as_deref()
			.is_some_and(|own| own.eq_ignore_ascii_case(origin));

	if allowed {
		None
	} else {
		Some(
			(
				StatusCode::FORBIDDEN,
				Json(json!({
					"error": "forbidden_origin",
					"error_description": format!("origin `{origin}` is not in [mcp].allowed_origins")
				})),
			)
				.into_response(),
		)
	}
}

fn apply_cors_headers(request_headers: &HeaderMap, response_headers: &mut HeaderMap) {
	if let Some(origin) = request_headers.get(header::ORIGIN) {
		response_headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
		response_headers.insert(header::VARY, HeaderValue::from_static("Origin"));
	}

	response_headers.insert(
		header::ACCESS_CONTROL_ALLOW_METHODS,
		HeaderValue::from_static("POST, OPTIONS"),
	);
	response_headers.insert(
		header::ACCESS_CONTROL_ALLOW_HEADERS,
		HeaderValue::from_static(MCP_ALLOW_HEADERS),
	);
	response_headers.insert(
		header::ACCESS_CONTROL_EXPOSE_HEADERS,
		HeaderValue::from_static(MCP_EXPOSE_HEADERS),
	);
}

fn payload_too_large(headers: &HeaderMap, max_bytes: usize) -> Response {
	let mut response = (
		StatusCode::PAYLOAD_TOO_LARGE,
		Json(json!({
			"jsonrpc": "2.0",
			"id": null,
			"error": {
				"code": -32600,
				"message": format!("request body exceeds {max_bytes} bytes")
			}
		})),
	)
		.into_response();
	apply_cors_headers(headers, response.headers_mut());
	response
}

fn extract_request_meta(headers: &HeaderMap, resource_metadata_url: Option<String>) -> RequestMeta {
	RequestMeta {
		protocol_version: headers
			.get("mcp-protocol-version")
			.and_then(|v| v.to_str().ok())
			.map(|s| s.trim().to_owned()),
		mcp_method: headers
			.get("mcp-method")
			.and_then(|v| v.to_str().ok())
			.map(|s| s.trim().to_owned()),
		mcp_name: headers
			.get("mcp-name")
			.and_then(|v| v.to_str().ok())
			.map(|s| s.trim().to_owned()),
		resource_metadata_url,
	}
}

async fn resolve_caller(
	server: &Server,
	parts: &http::request::Parts,
	metadata_url: Option<&str>,
) -> Result<Caller, Box<Response>> {
	// If `McpLayer` (PAT) or `IdpLayer` (OAuth 2.1) already verified this request, reuse it!
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	if let Some(delegation) = parts.extensions.get::<leptoskit_auth::Delegation>() {
		let auth_kind = if delegation
			.grant_id
			.as_deref()
			.is_some_and(|grant| grant.starts_with("pat:"))
		{
			AuthKind::Pat
		} else {
			AuthKind::OAuth
		};

		return Ok(Caller::from_delegation(delegation, auth_kind));
	}

	let mode = server.inner.auth_mode;
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	let has_idp = server.inner.idp.is_some();
	#[cfg(not(any(feature = "postgres", feature = "sqlite")))]
	let has_idp = false;

	let effective_auth_required = match mode {
		McpAuthMode::None => false,
		McpAuthMode::Auto => has_idp,
		McpAuthMode::Idp | McpAuthMode::Pat | McpAuthMode::IdpAndPat | McpAuthMode::Bearer => true,
	};

	if !effective_auth_required {
		return Ok(Caller::anonymous());
	}

	let Some(token) = extract_bearer(&parts.headers) else {
		return Err(Box::new(unauthorized_response(
			metadata_url,
			"missing bearer token",
		)));
	};

	// 1. Personal Access Token when PAT auth is enabled.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	if mode.uses_pat()
		&& let Some(pat) = server.pat_service()
		&& token.starts_with(pat.prefix())
	{
		return match pat.verify(token).await {
			Ok(Some(verified)) => Ok(verified.to_caller()),
			Ok(None) => Err(Box::new(invalid_token_response(
				metadata_url,
				"invalid or revoked token",
			))),
			Err(_) => Err(Box::new(StatusCode::INTERNAL_SERVER_ERROR.into_response())),
		};
	}

	// 2. Custom BearerVerifier when in `Bearer` mode.
	if matches!(mode, McpAuthMode::Bearer)
		&& let Some(verifier) = &server.inner.bearer_verifier
	{
		// `Unauthorized` means the token itself was refused. Anything else means
		// the verifier could not decide, such as an upstream outage, and must
		// not make clients throw away a token that may still be good.
		return verifier.verify(token).await.map_err(|error| match error {
			McpError::Unauthorized(_) => {
				Box::new(invalid_token_response(metadata_url, "invalid bearer token"))
			}
			_ => Box::new(verifier_unavailable_response()),
		});
	}

	// 3. Direct OAuth 2.1 verification via `leptoskit_idp` (works even without `idp.layer()`).
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	if mode.uses_idp()
		&& let Some(idp) = server.idp_server()
	{
		let resource = idp_resource_uri(server, &parts.headers);

		return match idp.verify_access_token_for(token, &resource).await {
			Ok(Some(access)) => {
				let delegation = leptoskit_auth::Delegation {
					signed_in: access.signed_in(),
					client_id: access.client_id,
					scopes: access.scopes,
					grant_id: Some(access.family.to_string()),
				};
				Ok(Caller::from_delegation(&delegation, AuthKind::OAuth))
			}
			Ok(None) => Err(Box::new(invalid_token_response(
				metadata_url,
				"invalid or expired token",
			))),
			Err(_) => Err(Box::new(StatusCode::INTERNAL_SERVER_ERROR.into_response())),
		};
	}

	Err(Box::new(unauthorized_response(
		metadata_url,
		"unauthorized",
	)))
}

/// A `401` for a request with no bearer token: the challenge carries no error
/// code (RFC 6750 section 3.1).
fn unauthorized_response(metadata_url: Option<&str>, description: &str) -> Response {
	challenge_response(None, metadata_url, description)
}

/// A `401` for a bearer token that was presented and refused, with
/// `error="invalid_token"` so clients refresh or sign in again.
fn invalid_token_response(metadata_url: Option<&str>, description: &str) -> Response {
	challenge_response(Some("invalid_token"), metadata_url, description)
}

/// A `503` for a verifier that could not reach its source of truth: the token
/// may be fine, so clients retry instead of discarding it.
fn verifier_unavailable_response() -> Response {
	(
		StatusCode::SERVICE_UNAVAILABLE,
		[
			(header::RETRY_AFTER, "5".to_owned()),
			(header::CACHE_CONTROL, "no-store".to_owned()),
		],
		Json(json!({
			"error": "temporarily_unavailable",
			"error_description": "the token could not be checked; retry shortly"
		})),
	)
		.into_response()
}

fn challenge_response(
	error: Option<&str>,
	metadata_url: Option<&str>,
	description: &str,
) -> Response {
	let challenge = format_www_authenticate(error, None, metadata_url);
	(
		StatusCode::UNAUTHORIZED,
		[
			(header::WWW_AUTHENTICATE, challenge),
			(header::CACHE_CONTROL, "no-store".to_owned()),
		],
		Json(json!({
			"error": "unauthorized",
			"error_description": description
		})),
	)
		.into_response()
}

fn resource_metadata_url(server: &Server, headers: &HeaderMap) -> Option<String> {
	if let Some(url) = &server.inner.resource_metadata_url {
		return Some(url.clone());
	}

	let origin = resolve_site_origin(server, headers)?;
	Some(format!(
		"{origin}/.well-known/oauth-protected-resource{}",
		server.inner.path
	))
}

#[cfg(any(feature = "postgres", feature = "sqlite"))]
fn idp_resource_uri(server: &Server, headers: &HeaderMap) -> String {
	resolve_site_origin(server, headers).map_or_else(
		|| server.inner.path.clone(),
		|origin| format!("{origin}{}", server.inner.path),
	)
}

fn resolve_site_origin(server: &Server, headers: &HeaderMap) -> Option<String> {
	if let Some(site) = &server.inner.site_url {
		return Some(site.trim_end_matches('/').to_owned());
	}

	let host = headers.get(header::HOST)?.to_str().ok()?.trim();

	if host.is_empty() {
		return None;
	}
	let scheme = if host.starts_with("localhost") || host.starts_with("127.0.0.1") {
		"http"
	} else {
		"https"
	};

	Some(format!("{scheme}://{host}"))
}

fn extract_origin_from_url(raw: &str) -> Option<String> {
	let parsed = url::Url::parse(raw).ok()?;
	Some(parsed.origin().ascii_serialization())
}

// ---------------------------------------------------------------------------
// Authenticated Personal Access Token management endpoints (`/mcp-tokens`)
// ---------------------------------------------------------------------------

#[cfg(any(feature = "postgres", feature = "sqlite"))]
fn require_first_party_session(
	current: Option<&axum::Extension<leptoskit_auth::CurrentSession>>,
) -> Result<leptoskit_db::Id<leptoskit_auth::Account>, Box<Response>> {
	let Some(axum::Extension(session)) = current else {
		return Err(Box::new(StatusCode::UNAUTHORIZED.into_response()));
	};
	// Never allow delegated OAuth tokens or PATs to mint or revoke PATs!
	if session.delegation.is_some() {
		return Err(Box::new(
			(
				StatusCode::FORBIDDEN,
				Json(json!({
					"error": "forbidden",
					"error_description": "Personal Access Tokens can only be managed from a signed-in user session"
				})),
			)
				.into_response(),
		));
	}

	session
		.signed_in
		.as_ref()
		.map(|me| me.account)
		.ok_or_else(|| Box::new(StatusCode::UNAUTHORIZED.into_response()))
}

#[cfg(any(feature = "postgres", feature = "sqlite"))]
async fn handle_list_pats(
	State(server): State<Server>,
	current: Option<axum::Extension<leptoskit_auth::CurrentSession>>,
) -> Response {
	let account = match require_first_party_session(current.as_ref()) {
		Ok(account) => account,
		Err(response) => return *response,
	};

	let Some(pat) = server.pat_service() else {
		return StatusCode::NOT_FOUND.into_response();
	};

	match pat.list(account).await {
		Ok(items) => (
			StatusCode::OK,
			[(header::CACHE_CONTROL, "no-store")],
			Json(items),
		)
			.into_response(),
		Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
	}
}

#[cfg(any(feature = "postgres", feature = "sqlite"))]
async fn handle_create_pat(
	State(server): State<Server>,
	current: Option<axum::Extension<leptoskit_auth::CurrentSession>>,
	Json(request): Json<crate::tables::CreatePersonalAccessTokenRequest>,
) -> Response {
	let account = match require_first_party_session(current.as_ref()) {
		Ok(account) => account,
		Err(response) => return *response,
	};

	let Some(pat) = server.pat_service() else {
		return StatusCode::NOT_FOUND.into_response();
	};

	match pat.create(account, request).await {
		Ok(created) => (
			StatusCode::CREATED,
			[(header::CACHE_CONTROL, "no-store")],
			Json(created),
		)
			.into_response(),
		Err(McpError::InvalidParams(message)) => (
			StatusCode::BAD_REQUEST,
			Json(json!({ "error": "invalid_request", "error_description": message })),
		)
			.into_response(),
		Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
	}
}

#[cfg(any(feature = "postgres", feature = "sqlite"))]
async fn handle_revoke_pat(
	State(server): State<Server>,
	current: Option<axum::Extension<leptoskit_auth::CurrentSession>>,
	axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
	let account = match require_first_party_session(current.as_ref()) {
		Ok(account) => account,
		Err(response) => return *response,
	};

	let Some(pat) = server.pat_service() else {
		return StatusCode::NOT_FOUND.into_response();
	};
	let Ok(token_id) = leptoskit_db::Id::parse(&id) else {
		return StatusCode::BAD_REQUEST.into_response();
	};

	match pat.revoke(account, token_id).await {
		Ok(true) => StatusCode::NO_CONTENT.into_response(),
		Ok(false) => StatusCode::NOT_FOUND.into_response(),
		Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
	}
}

// Keep Method import used if needed in future SSE/method routing.
const _: Method = Method::POST;
