//! The one-shot HTTP transport: `POST {path}/<name>` for every query and
//! mutation — `/rpc` unless `[rpc].path` says otherwise — and the same
//! calls in process while the server renders.

use std::sync::Arc;
use std::sync::PoisonError;
use std::sync::RwLock;

use axum::Router;
use axum::extract::Request;
use axum::http::HeaderMap;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use base64::Engine as _;
use leptoskit_db::Db;
use sha2::Digest as _;

use super::Anonymous;
use super::Identify;
use super::Invocation;
use super::Registration;
use super::approval;
use super::identity::AgentAccess;
pub(crate) use super::respond::failure;
use crate::Error;
use crate::Kind;
use crate::ProtocolSupport;

/// The header a mutation's request ID travels in.
pub const IDEMPOTENCY_KEY: &str = "idempotency-key";

/// The largest request body a call may send: 2 MiB.
const BODY_LIMIT: usize = 2 * 1024 * 1024;

/// JSON operation routes kept on `/api` while `json` is in `[rpc].transports`.
const LEGACY_ROUTE_PREFIX: &str = "/api";

/// The app's operations, served: the database they run on, and how to tell
/// who is calling.
///
/// ```ignore
/// let rpc = rpc::server::Server::new(db.clone()).identify(auth.clone());
/// let app = Router::new().merge(rpc.router()).layer(auth.layer());
/// ```
#[derive(Clone)]
pub struct Server {
	inner: Arc<Inner>,
}

#[derive(Clone)]
struct Inner {
	db: Db,
	identify: Arc<dyn Identify>,
	approvals: Option<approval::Approvals>,
	/// The service these operations belong to; `None` for the app's own.
	service: Option<&'static str>,
	transports: crate::wire::TransportSet,
	protocol_support: ProtocolSupport,
	route_prefix: String,
	/// Where [`live`](Self::live) serves its socket: the `[rpc]` config's
	/// resolved live path, `/live` by default.
	live_path: String,
	/// What runs before every call a client sends.
	guards: super::Guards,
	/// The largest arguments a call may send, unless its operation says.
	max_body: usize,
}

impl Server {
	/// Operations on `db`, where every caller is anonymous until
	/// [`identify`](Self::identify) says otherwise.
	pub fn new(db: Db) -> Self {
		Self {
			inner: Arc::new(Inner {
				db,
				identify: Arc::new(Anonymous),
				approvals: None,
				service: None,
				transports: crate::wire::TransportSet::default(),
				protocol_support: ProtocolSupport::default(),
				route_prefix: crate::RPC_ROUTE_PREFIX.to_owned(),
				live_path: crate::live::LIVE_PATH.to_owned(),
				guards: super::Guards::default(),
				max_body: BODY_LIMIT,
			}),
		}
	}

	/// A copy with `change` made to its settings.
	fn with(self, change: impl FnOnce(&mut Inner)) -> Self {
		let mut inner = Arc::unwrap_or_clone(self.inner);
		change(&mut inner);
		Self {
			inner: Arc::new(inner),
		}
	}

	/// Applies `[rpc].path`, `[rpc].live_path`, and `[rpc].transports` from
	/// configuration: the operation routes mount at `path` (the JSON ones
	/// keep the legacy `/api` prefix while JSON is a transport), and
	/// [`live`](Self::live) serves at `live_path`, or `{path}/live`.
	#[must_use]
	pub fn rpc_config(self, config: &leptoskit_config::RpcConfig) -> Self {
		let route_prefix = config.path.trim_end_matches('/').to_owned();

		self.with(|inner| {
			inner.transports = crate::wire::TransportSet::from_names(&config.transports);
			inner.route_prefix = route_prefix;
			inner.live_path = super::mount_path(&config.resolved_live_path());
		})
	}

	/// Sets the request generations accepted on HTTP operation routes, including
	/// the legacy JSON routes. Defaults to headerless v1. Raising the minimum
	/// retires older callers, so announce deprecation before doing so.
	#[must_use]
	pub fn protocol_support(self, support: ProtocolSupport) -> Self {
		self.with(|inner| inner.protocol_support = support)
	}

	/// Enables optional LKW v1 binary wire (`application/vnd.leptoskit.wire.v1`)
	/// alongside JSON on every operation route.
	#[must_use]
	pub fn with_wire(self) -> Self {
		self.with(|inner| inner.transports.wire = true)
	}

	/// Sets the exact [`TransportSet`](crate::wire::TransportSet) served on operation routes.
	#[must_use]
	pub fn transports(self, transports: crate::wire::TransportSet) -> Self {
		self.with(|inner| inner.transports = transports)
	}

	/// Tells callers apart with `identify`, such as `leptoskit_auth`'s
	/// `Auth`.
	#[must_use]
	pub fn identify(self, identify: impl Identify) -> Self {
		self.with(|inner| inner.identify = Arc::new(identify))
	}

	/// Enables five-minute, single-use approvals for JSON writes explicitly
	/// marked `cli = true` with a confirmation prompt. Mount behind the app's
	/// session layer. The identifier must distinguish verified user grants
	/// from first-party sessions (as `leptoskit_auth::Auth` does).
	///
	/// Requests, browser review and redemption must reach this same server.
	/// Approval state lives in memory and is lost on restart.
	#[must_use]
	pub fn cli_approvals(self) -> Self {
		self.with(|inner| inner.approvals = Some(approval::Approvals::default()))
	}

	/// Runs `guard` before every call a client sends, over HTTP and over
	/// the [live](Self::live) connections, after the caller is identified
	/// and before the operation's body runs. Guards run in the order they
	/// are added, and the first to refuse answers the call.
	///
	/// ```ignore
	/// let rpc = Server::new(db).identify(auth).guard(SignedInOnly);
	/// ```
	#[must_use]
	pub fn guard(self, guard: impl super::Guard) -> Self {
		self.with(|inner| inner.guards.push(Arc::new(guard)))
	}

	/// Limits how often each caller may call, counted before any
	/// [`guard`](Self::guard) runs: see [`RateLimit`](super::RateLimit). An
	/// operation's own `rate_limit` is counted on top, with this limit's
	/// keys and store. Calling it again replaces the limit.
	///
	/// ```ignore
	/// let rpc = Server::new(db).identify(auth).rate_limit(RateLimit::new());
	/// ```
	#[must_use]
	pub fn rate_limit(self, limit: super::RateLimit) -> Self {
		self.with(|inner| inner.guards.set_rate_limit(limit))
	}

	/// Reads where a call came from from `header`, which the proxy in
	/// front of the server sets, such as `fly-client-ip`, `x-real-ip`, or
	/// `cf-connecting-ip`, instead of the connection's own address. The
	/// last value of the header is read, since a proxy adds its own after
	/// any the client sent, and it must be one address. A request without
	/// it is counted by its connection.
	///
	/// Only set it when a proxy always sets the header: otherwise a client
	/// can write any address it likes there.
	///
	/// # Panics
	///
	/// When `header` isn't a header name.
	#[must_use]
	pub fn client_ip_header(self, header: &str) -> Self {
		let name = http::HeaderName::try_from(header)
			.unwrap_or_else(|_| panic!("`{header}` isn't a header name"));
		self.with(|inner| {
			inner
				.guards
				.set_client_ip(super::guard::ClientIp::Header(name));
		})
	}

	/// How long a call may run before it is answered `504` (`timed_out`),
	/// unless its operation says otherwise with `timeout`. No limit by
	/// default.
	#[must_use]
	pub fn timeout(self, timeout: std::time::Duration) -> Self {
		self.with(|inner| inner.guards.set_timeout(Some(timeout)))
	}

	/// The largest arguments, in bytes, a call over HTTP may send, unless
	/// its operation says otherwise with `max_body`: 2 MiB by default. A
	/// call over it is answered `413` (`too_large`).
	#[must_use]
	pub fn max_body(self, bytes: usize) -> Self {
		self.with(|inner| inner.max_body = bytes)
	}

	/// Serves the operations of the service `name`, declared with
	/// `#[rpc::query(service = "name")]` and the like, instead of the app's
	/// own: what a service's binary builds. Every server also serves the
	/// built-in `rpc.*` operations for its own jobs and inbox.
	///
	/// Nest its [`router`](Self::router) (and its live server's) under
	/// [`service_prefix(name)`](crate::service_prefix), where the app's
	/// clients send the service's operations:
	///
	/// ```ignore
	/// let rpc = Server::new(db).service("analytics").identify(ServiceCallers::for_service(Anonymous));
	/// let live = rpc.live().origin(public_origin);
	/// let app = Router::new().nest(&rpc::service_prefix("analytics"), rpc.router().merge(live.router()));
	/// ```
	///
	/// In this process, a call to one of the service's own operations runs
	/// in process, as the app's do in the app's server.
	///
	/// # Panics
	///
	/// When `name` isn't a service name: see
	/// [`is_service_name`](crate::is_service_name).
	#[must_use]
	pub fn service(self, name: &'static str) -> Self {
		assert!(
			crate::is_service_name(name),
			"`{name}` isn't a service name: a lowercase letter, then lowercase letters, digits, \
			 and `-`"
		);
		self.with(|inner| inner.service = Some(name))
	}

	/// The service these operations belong to, or `None` for the app's.
	#[must_use]
	pub fn service_name(&self) -> Option<&'static str> {
		self.inner.service
	}

	/// The database operations run on, before it acts for anyone.
	pub fn db(&self) -> &Db {
		&self.inner.db
	}

	/// Who `parts` is from, as this server's routes would identify them:
	/// how a page rendered for someone signs that person's calls to a
	/// service.
	pub(crate) fn identify_request<'a>(
		&'a self,
		parts: &'a http::request::Parts,
	) -> leptoskit_query::BoxFuture<'a, crate::Result<super::Identity>> {
		self.inner.identify.identify(parts)
	}

	/// The live server for these operations: the same database, the same way
	/// of telling callers apart, and the same `[rpc].path`/`live_path`
	/// mount. Configure it, then merge its
	/// [`router`](super::Live::router).
	#[cfg(feature = "live")]
	pub fn live(&self) -> super::Live {
		super::Live::new(self.inner.db.clone())
			.identify_arc(Arc::clone(&self.inner.identify))
			.for_service(self.inner.service)
			.with_live_path(self.inner.live_path.clone())
			.with_guards(self.inner.guards.clone())
	}

	/// Makes this the server that in-process calls use, such as
	/// `client::call` while a page renders. [`router`](Self::router) does it
	/// too.
	pub fn install(&self) {
		*INSTALLED.write().unwrap_or_else(PoisonError::into_inner) = Some(self.clone());
	}

	/// `POST {path}/<name>` for every registered query and mutation —
	/// `[rpc].path`, `/rpc` by default, with the legacy JSON routes kept on
	/// `/api` while JSON is a transport — relative to wherever the router is
	/// nested, and [installs](Self::install) this server for in-process
	/// calls.
	///
	/// A call sends its arguments as one JSON object, and gets back its
	/// result as JSON with status `200`, or a `Kind|message` error as
	/// `text/plain` with the status [`Error::status`] gives: the same as a
	/// `#[server]` function with the `Json` encoding, so every generated
	/// client speaks it. A mutation's `Idempotency-Key` header becomes its
	/// request ID.
	///
	/// # Panics
	///
	/// When two operations share a name; see
	/// [`registrations`](super::registrations).
	///
	/// Only this server's own operations get routes: the app's for a
	/// default server, or one service's after [`service`](Self::service).
	/// A service's operation linked into the app's build, as in a
	/// workspace-wide build, is never served by the app.
	pub fn router<S>(&self) -> Router<S>
	where
		S: Clone + Send + Sync + 'static,
	{
		let registrations =
			super::registrations_in(self.inner.service).unwrap_or_else(|error| panic!("{error}"));
		self.install();
		let mut router = Router::new();

		for registration in registrations {
			// Jobs run in the background; a worker claims them, not a route.
			if registration.kind == Kind::Job {
				continue;
			}

			let mut prefixes = vec![self.inner.route_prefix.clone()];

			if self.inner.transports.json && self.inner.route_prefix != LEGACY_ROUTE_PREFIX {
				prefixes.push(LEGACY_ROUTE_PREFIX.to_owned());
			}

			for prefix in prefixes {
				let path = format!("{prefix}/{}", registration.name);
				router = router.route(&path, self.operation_route(registration));
			}
		}

		let router = self.inner.protocol_support.apply(router);
		// Approval pages are browser forms, independent of the RPC client.
		if let Some(approvals) = &self.inner.approvals {
			return router.merge(approvals.routes(self, &self.inner.route_prefix));
		}

		router
	}

	fn operation_route<S: Clone + Send + Sync + 'static>(
		&self,
		registration: &'static Registration,
	) -> axum::routing::MethodRouter<S> {
		let post_server = self.clone();
		let post_handler = move |request: Request| {
			let server = post_server.clone();
			async move { server.serve(registration, request).await }
		};

		if registration.kind == Kind::Query {
			let get_server = self.clone();
			let get_handler = move |request: Request| {
				let server = get_server.clone();
				async move { server.serve(registration, request).await }
			};
			get(get_handler).post(post_handler)
		} else {
			post(post_handler)
		}
	}

	async fn serve(&self, registration: &'static Registration, request: Request) -> Response {
		let (parts, body) = request.into_parts();
		let is_get = parts.method == http::Method::GET;

		// Who is calling, and whether they may, before the body is read: a
		// caller who is refused costs no more than their headers.
		let mut identity = match self.inner.identify.identify(&parts).await {
			Ok(identity) => identity,
			Err(error) => return failure(&error),
		};

		let guards = &self.inner.guards;
		let checked = guards
			.check(&super::Call {
				name: registration.name,
				kind: registration.kind,
				identity: &identity,
				address: guards.address(&parts),
				via: super::Via::Http,
				limits: &registration.limits,
			})
			.await;

		if let Err(error) = checked {
			return failure(&error);
		}

		let limit = registration.limits.max_body.unwrap_or(self.inner.max_body);
		let content_type = parts
			.headers
			.get(header::CONTENT_TYPE)
			.and_then(|value| value.to_str().ok());
		let (request_transport, arguments) = if is_get {
			match parse_get_args(parts.uri.query(), limit, self.inner.transports) {
				Ok(parsed) => parsed,
				Err(error) => return failure(&error),
			}
		} else {
			let Ok(bytes) = axum::body::to_bytes(body, limit).await else {
				return failure(&super::guard::too_large(limit));
			};
			match parse_post_args(content_type, bytes, self.inner.transports) {
				Ok(parsed) => parsed,
				Err(error) => return failure(&error),
			}
		};

		let response_transport = crate::wire::response_transport(
			parts
				.headers
				.get(header::ACCEPT)
				.and_then(|value| value.to_str().ok()),
			self.inner.transports,
			request_transport,
		);

		let request_id = (registration.kind == Kind::Mutation)
			.then(|| {
				parts
					.headers
					.get(IDEMPOTENCY_KEY)
					.map(|value| value.to_str().map(str::to_owned))
			})
			.flatten()
			.transpose();

		let Ok(request_id) = request_id else {
			return failure(&Error::invalid(
				"the idempotency key must be printable ASCII",
			));
		};

		if let Some(approvals) = &self.inner.approvals
			&& matches!(registration.kind, Kind::Mutation | Kind::Action)
			&& content_type.is_some()
			&& request_transport == crate::wire::Transport::Json
			&& response_transport == crate::wire::Transport::Json
			&& matches!(super::run::required_confirmation(registration.service, registration.name, &identity), Ok(Some(agent)) if agent.cli)
		{
			if let Err(error) = approval::Attempt::attach(&mut identity, approvals, &parts) {
				return failure(&error);
			}
		} else if parts.headers.contains_key(approval::HEADER) {
			return failure(&approval::denied());
		}

		let run = Self::invoke(
			&self.inner.db,
			registration,
			identity,
			arguments,
			response_transport,
			request_id,
		);

		match guards.within(&registration.limits, run).await {
			Ok(body) if is_get => body.into_conditional_response(&parts.headers),
			Ok(body) => body.into_response(),
			Err(Error::Refused {
				code,
				message,
				status: 428,
			}) if code == approval::REQUIRED => approval::challenge(&self.inner.route_prefix, &message),
			Err(error) => failure(&error),
		}
	}

	/// Identifies the caller of `parts` using this server's configured
	/// [`Identify`] hook (such as `leptoskit_auth::Auth`).
	///
	/// # Errors
	///
	/// Returns any error produced by the configured [`Identify`] hook.
	pub async fn identify_caller(
		&self,
		parts: &http::request::Parts,
	) -> crate::Result<super::Identity> {
		self.inner.identify.identify(parts).await
	}

	/// Runs a registered query, mutation, or action by `name` with JSON
	/// `arguments` on behalf of the request `parts`, enforcing the same
	/// [`Identify`], [`Guard`](super::Guard), [`RateLimit`](super::RateLimit),
	/// [`OperationLimits`](super::OperationLimits), timeout, transaction, and
	/// mutation idempotency-receipt semantics as HTTP calls.
	///
	/// Intended for non-HTTP RPC frontends such as `leptoskit_mcp` (`Via::Mcp`).
	///
	/// # Errors
	///
	/// Returns [`Error::not_found`] when no non-job operation with `name` is
	/// registered on this server, [`Error::invalid`] when `arguments` is
	/// neither a JSON object nor `null`, or any error from identification,
	/// guards, timeouts, or the operation itself.
	pub async fn dispatch_json(
		&self,
		parts: &http::request::Parts,
		name: &str,
		arguments: serde_json::Value,
		request_id: Option<String>,
		via: super::Via,
	) -> crate::Result<serde_json::Value> {
		let identity = self.inner.identify.identify(parts).await?;
		let address = self.inner.guards.address(parts);
		self.dispatch_json_with_identity(identity, address, name, arguments, request_id, via)
			.await
	}

	/// For the MCP server after it has verified the caller-bound continuation
	/// and accepted confirmation for these exact arguments. A transport tag
	/// alone never establishes approval.
	#[doc(hidden)]
	pub async fn dispatch_confirmed_mcp(
		&self,
		mut identity: super::Identity,
		name: &str,
		arguments: serde_json::Value,
	) -> crate::Result<serde_json::Value> {
		identity.context = identity.context.with(super::run::McpConfirmation {
			name: name.to_owned(),
			arguments: arguments.clone(),
		});
		self.dispatch_json_with_identity(identity, None, name, arguments, None, super::Via::Mcp)
			.await
	}

	/// Like [`dispatch_json`](Self::dispatch_json), when the caller's
	/// [`Identity`] and optional client IP address have already been resolved
	/// (for example over MCP `stdio` or in-process tests).
	///
	/// # Errors
	///
	/// Returns [`Error::not_found`] when no non-job operation with `name` is
	/// registered on this server, [`Error::invalid`] when `arguments` is
	/// neither a JSON object nor `null`, or any error from guards, timeouts,
	/// or the operation itself.
	pub async fn dispatch_json_with_identity(
		&self,
		identity: super::Identity,
		address: Option<std::net::IpAddr>,
		name: &str,
		arguments: serde_json::Value,
		request_id: Option<String>,
		via: super::Via,
	) -> crate::Result<serde_json::Value> {
		// An MCP caller must provide its own verified scopes, even if a
		// first-party session happened to accompany the transport request.
		let identity = if via == super::Via::Mcp
			&& matches!(
				identity.context.get::<AgentAccess>(),
				Some(AgentAccess::Session(_))
			) {
			identity.with_agent_scopes(Vec::new())
		} else {
			identity
		};
		let registration = super::registrations_in(self.inner.service)
			.map_err(|error| Error::server(error.to_string()))?
			.into_iter()
			.find(|reg| reg.name == name && reg.kind != Kind::Job)
			.ok_or_else(|| Error::not_found(format!("no operation named `{name}`")))?;

		let arguments = match arguments {
			serde_json::Value::Null => serde_json::Value::Object(serde_json::Map::new()),
			value @ serde_json::Value::Object(_) => value,
			_ => {
				return Err(Error::invalid(
					"send the arguments as one JSON object, such as `{\"limit\": 10}`",
				));
			}
		};

		let guards = &self.inner.guards;
		guards
			.check(&super::Call {
				name: registration.name,
				kind: registration.kind,
				identity: &identity,
				address,
				via,
				limits: &registration.limits,
			})
			.await?;

		let request_id = (registration.kind == Kind::Mutation)
			.then_some(request_id)
			.flatten();
		let run = Self::invoke(
			&self.inner.db,
			registration,
			identity,
			crate::wire::WireArgs::Json(arguments),
			crate::wire::Transport::Json,
			request_id,
		);

		match guards.within(&registration.limits, run).await? {
			crate::wire::WireBody::Json(value) => Ok(value),
			crate::wire::WireBody::Wire(bytes) => leptoskit_wire::to_json_value(&bytes)
				.map_err(|error| Error::Server(format!("wire decode failed: {error}"))),
		}
	}

	/// Runs `registration` for the request `parts` came with, in process:
	/// a call the server makes while it renders that request, which was
	/// checked when it arrived, so no guard runs again.
	pub(crate) async fn call(
		&self,
		parts: &http::request::Parts,
		registration: &'static Registration,
		arguments: crate::wire::WireArgs,
		response: crate::wire::Transport,
		request_id: Option<String>,
	) -> crate::Result<crate::wire::WireBody> {
		let identity = self.inner.identify.identify(parts).await?;
		Self::invoke(
			&self.inner.db,
			registration,
			identity,
			arguments,
			response,
			request_id,
		)
		.await
	}

	async fn invoke(
		db: &Db,
		registration: &'static Registration,
		identity: super::Identity,
		arguments: crate::wire::WireArgs,
		response: crate::wire::Transport,
		request_id: Option<String>,
	) -> crate::Result<crate::wire::WireBody> {
		let db = db.with_context(identity.context.clone());
		(registration.handler)(Invocation {
			db,
			identity,
			request_id,
			arguments,
			response,
			reads: None,
		})
		.await
	}
}

impl crate::wire::WireBody {
	fn into_parts(self) -> (&'static str, bytes::Bytes) {
		match self {
			Self::Json(value) => (
				crate::JSON_CONTENT_TYPE,
				bytes::Bytes::from(value.to_string().into_bytes()),
			),
			Self::Wire(bytes) => (crate::wire::WIRE_CONTENT_TYPE, bytes.into()),
		}
	}

	pub(crate) fn into_response(self) -> Response {
		let (content_type, bytes) = self.into_parts();
		(
			[(header::CONTENT_TYPE, HeaderValue::from_static(content_type))],
			bytes,
		)
			.into_response()
	}

	/// Builds a cache-revalidatable response for `GET` queries with a weak
	/// content-derived `ETag`, `Cache-Control: private, no-cache`, and
	/// `Vary: accept, authorization, cookie`, returning `304 Not Modified`
	/// when the caller's `If-None-Match` matches.
	pub(crate) fn into_conditional_response(self, request_headers: &HeaderMap) -> Response {
		let (content_type, bytes) = self.into_parts();
		let etag = weak_etag(content_type, &bytes);
		let etag_header = HeaderValue::from_str(&etag).expect("hex weak etag is valid ASCII");
		let cache_control = HeaderValue::from_static("private, no-cache");
		let vary = HeaderValue::from_static("accept, authorization, cookie");

		if if_none_match_matches(request_headers, &etag) {
			return (
				StatusCode::NOT_MODIFIED,
				[
					(header::ETAG, etag_header),
					(header::CACHE_CONTROL, cache_control),
					(header::VARY, vary),
				],
			)
				.into_response();
		}

		(
			StatusCode::OK,
			[
				(header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
				(header::ETAG, etag_header),
				(header::CACHE_CONTROL, cache_control),
				(header::VARY, vary),
			],
			bytes,
		)
			.into_response()
	}
}

/// Decodes `POST` RPC arguments according to `Content-Type`.
fn parse_post_args(
	content_type: Option<&str>,
	bytes: bytes::Bytes,
	transports: crate::wire::TransportSet,
) -> crate::Result<(crate::wire::Transport, crate::wire::WireArgs)> {
	let request_transport =
		crate::wire::request_transport(content_type, transports).map_err(Error::invalid)?;
	let arguments = match request_transport {
		crate::wire::Transport::Json => parse_json_object_bytes(&bytes)?,
		crate::wire::Transport::Wire(_) => crate::wire::WireArgs::Wire(bytes),
	};
	Ok((request_transport, arguments))
}

/// Decodes `GET` RPC query arguments from `?input=<percent-encoded-json>` or
/// `?w=<base64url-lkw-wire>`, or an empty query string as `{}` / empty wire.
fn parse_get_args(
	query: Option<&str>,
	limit: usize,
	transports: crate::wire::TransportSet,
) -> crate::Result<(crate::wire::Transport, crate::wire::WireArgs)> {
	let mut json_param = None;
	let mut wire_param = None;

	if let Some(query) = query {
		for pair in query.split('&').filter(|pair| !pair.is_empty()) {
			if let Some(val) = pair.strip_prefix("input=") {
				json_param = Some(val);
			} else if let Some(val) = pair.strip_prefix("w=") {
				wire_param = Some(val);
			}
		}
	}

	if let Some(encoded) = wire_param {
		if !transports.wire {
			return Err(Error::invalid(
				"this server does not accept LKW wire query arguments",
			));
		}
		if encoded.len() > limit.saturating_mul(2).saturating_add(4) {
			return Err(super::guard::too_large(limit));
		}
		let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
			.decode(encoded)
			.or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(encoded))
			.map_err(|_| Error::invalid("`w` query parameter must be base64url LKW wire bytes"))?;
		if bytes.len() > limit {
			return Err(super::guard::too_large(limit));
		}
		return Ok((
			crate::wire::Transport::WIRE,
			crate::wire::WireArgs::Wire(bytes::Bytes::from(bytes)),
		));
	}

	if let Some(encoded) = json_param {
		if !transports.json {
			return Err(Error::invalid(
				"this server does not accept JSON query arguments",
			));
		}
		let decoded = percent_encoding::percent_decode_str(encoded)
			.decode_utf8()
			.map_err(|_| Error::invalid("`input` query parameter must be valid UTF-8"))?;
		if decoded.len() > limit {
			return Err(super::guard::too_large(limit));
		}
		let args = parse_json_object_bytes(decoded.as_bytes())?;
		return Ok((crate::wire::Transport::Json, args));
	}

	let default_transport = if transports.json {
		crate::wire::Transport::Json
	} else {
		crate::wire::Transport::WIRE
	};
	Ok((
		default_transport,
		crate::wire::WireArgs::empty(default_transport),
	))
}

fn parse_json_object_bytes(bytes: &[u8]) -> crate::Result<crate::wire::WireArgs> {
	if bytes.is_empty() || bytes.iter().all(u8::is_ascii_whitespace) {
		return Ok(crate::wire::WireArgs::empty(crate::wire::Transport::Json));
	}

	match serde_json::from_slice(bytes) {
		Ok(value @ serde_json::Value::Object(_)) => Ok(crate::wire::WireArgs::Json(value)),
		Ok(_) | Err(_) => Err(Error::invalid(
			"send the arguments as one JSON object, such as `{\"limit\": 10}`",
		)),
	}
}

/// Content-derived weak `ETag` (`W/"<32-hex>"`) hashed over `(content_type, body)`
/// so JSON and LKW Wire representations never collide and dynamic HTTP
/// compression preserves `ETag` validity under RFC 9110 weak comparison.
fn weak_etag(content_type: &str, body: &[u8]) -> String {
	use std::fmt::Write as _;

	let mut hasher = sha2::Sha256::new();
	hasher.update(content_type.as_bytes());
	hasher.update([0_u8]);
	hasher.update(body);
	let digest = hasher.finalize();

	let mut tag = String::with_capacity(3 + 32 + 1);
	tag.push_str("W/\"");
	for byte in &digest[..16] {
		let _ = write!(tag, "{byte:02x}");
	}
	tag.push('"');
	tag
}

/// RFC 9110 weak `If-None-Match` comparison against `etag`.
fn if_none_match_matches(headers: &HeaderMap, etag: &str) -> bool {
	let target = strip_weak_prefix(etag);

	for value in headers.get_all(header::IF_NONE_MATCH) {
		let Ok(text) = value.to_str() else {
			continue;
		};
		for candidate in text.split(',').map(str::trim) {
			if candidate == "*" || strip_weak_prefix(candidate) == target {
				return true;
			}
		}
	}

	false
}

fn strip_weak_prefix(tag: &str) -> &str {
	tag.strip_prefix("W/").unwrap_or(tag)
}

impl std::fmt::Debug for Server {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Server").finish_non_exhaustive()
	}
}

static INSTALLED: RwLock<Option<Server>> = RwLock::new(None);

/// The server in-process calls use, once one is installed.
pub(crate) fn installed() -> Option<Server> {
	INSTALLED
		.read()
		.unwrap_or_else(PoisonError::into_inner)
		.clone()
}
