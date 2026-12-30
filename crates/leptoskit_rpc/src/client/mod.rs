//! The client: calls queries and mutations by their argument structs, the
//! same way on every platform.
//!
//! ```ignore
//! rpc::client::configure(ClientConfig::new().origin("https://myapp.com"));   // once, at startup
//!
//! let latest = rpc::client::call(Messages { channel, limit: 50 }).await?;
//!
//! // Cached, shared, and refetched like any `leptoskit_query` query:
//! let messages = use_rpc_query(move || Messages { channel: channel.get(), limit: 50 });
//! let send = use_mutation(mutation_scope::<SendMessage>());
//! send.mutate(SendMessage { channel, body });
//! ```
//!
//! Every target speaks the same protocol, `POST /rpc/<name>` — `/rpc`
//! unless the build's `[rpc].path` moved it — with the arguments as JSON,
//! and the client picks how to send it:
//!
//! - **In the browser** (`web`), a same-origin `fetch`, which carries the
//!   session cookie.
//! - **In a native app** (`guest`), the HTTP plugin, with the credentials
//!   [`ClientConfig::credentials`] supplies, such as `leptoskit_auth`'s bearer
//!   tokens.
//! - **While the server renders** (`server`), in process: the request being
//!   rendered is identified as the routes would identify it, with no HTTP hop.
//!
//! A v1 mutation is sent with an idempotency key, the same one for every
//! attempt, so when its answer is lost and the client sends it again, it
//! still runs once. While the app holds a live connection, the same
//! mutation goes over it instead, and resolves only once the screen's live
//! queries show its writes.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::PoisonError;
use std::sync::RwLock;

use leptoskit_query::BoxFuture;
use leptoskit_query::MutationHandle;
use leptoskit_query::MutationScope;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryScope;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query;
use serde_json::Value;

use crate::FnError;
use crate::Operation;

#[cfg_attr(
	all(feature = "guest", target_arch = "wasm32"),
	allow(dead_code, reason = "a native app sends through the HTTP plugin")
)]
mod browser;
mod keys;
pub mod live;
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
mod native;
mod offline;
mod paginated;

mod protocol;
#[cfg(all(feature = "services", not(target_arch = "wasm32")))]
mod reqwest;
pub mod routes;
#[cfg(all(
	feature = "server",
	any(feature = "postgres", feature = "sqlite"),
	not(target_arch = "wasm32")
))]
mod server;
mod services;
mod stream;
#[cfg(test)]
mod tests;

pub use live::ChannelEvent;
pub use live::ChannelHandle;
pub use live::LiveClient;
pub use live::LiveState;
pub use live::LiveStatus;
pub use live::LiveStream;
pub use live::StreamEvent;
pub use live::WireStats;
pub use live::flush_offline_queue;
pub use live::live_mutation_scope;
pub use live::notify_network_change;
pub use live::reauthenticate;
pub use live::use_channel;
pub use live::use_live;
pub use live::use_live_action;
pub use live::use_live_mutation;
pub use live::use_live_status;
pub use offline::MAX_OFFLINE_QUEUE_BYTES;
pub use offline::MAX_OFFLINE_QUEUE_CALLS;
pub use offline::MemoryQueue;
pub use offline::OfflinePrecondition;
pub use offline::QueueStore;
pub use offline::QueuedCall;
pub use offline::QueuedKind;
pub use offline::decode_queue_bytes;
pub use offline::encode_queue_bytes;
pub use paginated::PaginatedHandle;
pub use paginated::use_live_paginated;
pub use protocol::Credentials;
pub use routes::DEFAULT_PREFLIGHT_TIMEOUT_MS;
pub use routes::DEFAULT_SILENT_BACKOFF_BASE_MS;
pub use routes::DEFAULT_SILENT_BACKOFF_MAX_MS;
pub use routes::DEFAULT_UPGRADE_COOLDOWN_MS;
pub use routes::EgressIpTracker;
pub use routes::NoopPreflight;
pub use routes::PreflightResult;
pub use routes::RouteEndpoint;
pub use routes::RouteKind;
pub use routes::RouteMetrics;
pub use routes::RoutePolicy;
pub use routes::RoutePreflight;
#[cfg(not(target_arch = "wasm32"))]
pub use routes::detect_local_egress_ip;
pub use stream::StreamHandle;
pub use stream::StreamState;
pub use stream::use_stream;

/// Where the client finds the server, and how this device proves who it
/// is. Pass it to [`configure`] once, when the app starts; the same call
/// works on every platform.
#[derive(Clone)]
pub struct ClientConfig {
	/// The server's origin, such as `https://myapp.com`. A native app needs
	/// it. In the browser, leave it unset: the page's own origin is the one
	/// its session cookie belongs to.
	pub origin: Option<String>,
	/// What signs each request, such as a native app's bearer token. In the
	/// browser the session cookie needs none.
	pub credentials: Option<Arc<dyn Credentials>>,
	/// Whether mutations and actions dispatched while the live connection
	/// is down wait for it, kept on the device so they still go out after
	/// a restart. Off by default: without it, a mutation sent while the
	/// connection is down goes over HTTP.
	pub offline_queue: bool,
	/// Where the offline queue is kept, in place of the platform's own.
	pub offline_store: Option<Arc<dyn QueueStore>>,
	/// What signs requests to each service, by the service's name. A
	/// service gets no credentials unless it is named here: the app's own
	/// [`credentials`](Self::credentials), such as a native app's access
	/// token, never go to a service by default, and a service refusing a
	/// request never renews them.
	pub service_credentials: std::collections::BTreeMap<String, Arc<dyn Credentials>>,
	/// Where the operations mount, relative to the origin: `/rpc` unless
	/// `LEPTOSKIT_RPC_PATH` was set when this crate was compiled — which
	/// `leptoskit dev` and `leptoskit build` do from `[rpc].path` — or
	/// [`rpc_path`](Self::rpc_path) says otherwise. It must match the
	/// server's `[rpc].path`. A service's operations keep the default
	/// mounts under the service's prefix whatever this says.
	pub rpc_path: String,
	/// Where the live socket mounts, relative to the origin: `/live`
	/// unless `LEPTOSKIT_RPC_LIVE_PATH` was set when this crate was
	/// compiled — which `leptoskit dev` and `leptoskit build` do from the
	/// `[rpc]` live mount — or [`live_path`](Self::live_path) says
	/// otherwise. It must match where the server's live router is nested.
	pub live_path: String,
	/// Wire transport for HTTP RPC calls: [`crate::wire::Transport::Json`]
	/// by default, or [`crate::wire::Transport::WIRE`] / `WIRE_LZ4` /
	/// `WIRE_DEFLATE` for LKW v1 binary columnar frames when the server
	/// enables `wire`.
	pub transport: crate::wire::Transport,
}

impl Default for ClientConfig {
	fn default() -> Self {
		Self {
			origin: None,
			credentials: None,
			offline_queue: false,
			offline_store: None,
			service_credentials: std::collections::BTreeMap::new(),
			rpc_path: mount(option_env!("LEPTOSKIT_RPC_PATH"), crate::RPC_ROUTE_PREFIX),
			live_path: mount(
				option_env!("LEPTOSKIT_RPC_LIVE_PATH"),
				crate::live::LIVE_PATH,
			),
			transport: default_transport(option_env!("LEPTOSKIT_RPC_DEFAULT_TRANSPORT")),
		}
	}
}

/// Resolves the compile-time `[rpc].default_transport` value (`wire` or `json`).
fn default_transport(value: Option<&str>) -> crate::wire::Transport {
	if value.is_some_and(|v| v.trim().eq_ignore_ascii_case("wire")) {
		crate::wire::Transport::WIRE
	} else {
		crate::wire::Transport::Json
	}
}

/// The mount `value` names, trimmed and beginning with a slash the way the
/// server mounts it, or `default` when the build set nothing.
fn mount(value: Option<&str>, default: &str) -> String {
	let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
		return default.to_owned();
	};

	let trimmed = value.trim_matches('/');

	if trimmed.is_empty() {
		default.to_owned()
	} else {
		format!("/{trimmed}")
	}
}

impl ClientConfig {
	/// No origin and no credentials: the page's own origin, in the browser.
	pub fn new() -> Self {
		Self::default()
	}

	/// The server's origin, such as `https://myapp.com`.
	#[must_use]
	pub fn origin(mut self, origin: impl Into<String>) -> Self {
		self.origin = Some(origin.into());
		self
	}

	/// Signs each request with `credentials`. `leptoskit_auth`'s client
	/// sets this itself when its `rpc` feature is on.
	#[must_use]
	pub fn credentials(mut self, credentials: impl Credentials) -> Self {
		self.credentials = Some(Arc::new(credentials));
		self
	}

	/// Where the operations mount, such as `/gateway`: the same
	/// `[rpc].path` the server applies.
	#[must_use]
	pub fn rpc_path(mut self, path: impl Into<String>) -> Self {
		self.rpc_path = mount(Some(&path.into()), crate::RPC_ROUTE_PREFIX);
		self
	}

	/// Where the live socket mounts, such as `/realtime`: the same live
	/// mount the server nests.
	#[must_use]
	pub fn live_path(mut self, path: impl Into<String>) -> Self {
		self.live_path = mount(Some(&path.into()), crate::live::LIVE_PATH);
		self
	}

	/// Selects the HTTP RPC wire transport (JSON by default, or LKW v1 binary).
	#[must_use]
	pub fn transport(mut self, transport: crate::wire::Transport) -> Self {
		self.transport = transport;
		self
	}

	/// Uses LKW v1 binary columnar wire (`application/vnd.leptoskit.wire.v1`) with
	/// smart Auto-LZ4 compression (skips payloads < 384 B and incompressible data).
	#[must_use]
	pub fn wire(self) -> Self {
		self.transport(crate::wire::Transport::WIRE)
	}

	/// Uses uncompressed LKW v1 binary columnar wire (`compress=none`).
	#[must_use]
	pub fn wire_raw(self) -> Self {
		self.transport(crate::wire::Transport::WIRE_RAW)
	}

	/// Alias for [`Self::wire`] (smart Auto-LZ4).
	#[must_use]
	pub fn wire_lz4(self) -> Self {
		self.transport(crate::wire::Transport::WIRE_LZ4)
	}

	/// Uses Raw-Deflate-compressed LKW v1 binary columnar wire. Needs the
	/// `deflate` feature.
	#[cfg(feature = "deflate")]
	#[must_use]
	pub fn wire_deflate(self) -> Self {
		self.transport(crate::wire::Transport::WIRE_DEFLATE)
	}

	/// Keeps mutations and actions dispatched while the live connection is
	/// down, in order, until it comes back: in `localStorage` in the
	/// browser and in the store plugin in a native app, so they go out
	/// even after the app restarts. A mutation replays with the idempotency
	/// key it was dispatched with, so it runs once; an action is never sent
	/// twice.
	#[must_use]
	pub fn offline_queue(mut self, enabled: bool) -> Self {
		self.offline_queue = enabled;
		self
	}

	/// Signs requests to the service `service`, and its live connection,
	/// with `credentials`. Without this, a service's operations go with no
	/// credentials at all, whatever [`credentials`](Self::credentials)
	/// says: a service that should see the app's own token is one the app
	/// trusts with it, and says so here.
	#[must_use]
	pub fn service_credentials(
		mut self,
		service: impl Into<String>,
		credentials: impl Credentials,
	) -> Self {
		self.service_credentials
			.insert(service.into(), Arc::new(credentials));
		self
	}

	/// Keeps the offline queue in `store`, such as a [`MemoryQueue`] in a
	/// test, and turns it on.
	#[must_use]
	pub fn offline_store(mut self, store: impl QueueStore) -> Self {
		self.offline_queue = true;
		self.offline_store = Some(Arc::new(store));
		self
	}
}

impl std::fmt::Debug for ClientConfig {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("ClientConfig")
			.field("origin", &self.origin)
			.field("credentials", &self.credentials.is_some())
			.field("offline_queue", &self.offline_queue)
			.field("rpc_path", &self.rpc_path)
			.field("live_path", &self.live_path)
			.field("transport", &self.transport)
			.field(
				"service_credentials",
				&self.service_credentials.keys().collect::<Vec<_>>(),
			)
			.finish_non_exhaustive()
	}
}

/// Options for one call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallOptions {
	/// A mutation's idempotency key: a repeat with the same key and
	/// arguments returns the first call's result instead of running again.
	/// [`call`] makes a fresh one for every mutation.
	pub idempotency_key: Option<String>,
}

impl CallOptions {
	/// No options.
	pub fn new() -> Self {
		Self::default()
	}

	/// Sends `key` as the idempotency key.
	#[must_use]
	pub fn idempotency_key(mut self, key: impl Into<String>) -> Self {
		self.idempotency_key = Some(key.into());
		self
	}
}

/// The idempotency key a call goes with.
pub(crate) enum Key {
	/// None: a query, or a call the app sends without one.
	None,
	/// A fresh one, made where the call is sent.
	Fresh,
	/// The app's own.
	Given(String),
}

impl Key {
	/// The key itself, made now if it is to be fresh.
	pub(crate) async fn resolve(self) -> Option<String> {
		match self {
			Self::None => None,
			Self::Fresh => Some(keys::new_key().await),
			Self::Given(key) => Some(key),
		}
	}
}

/// What every target's client can do: call an operation by name, with its
/// arguments as JSON or LKW v1 binary wire. Whatever the call needs from
/// where it was made, such as the request being rendered, is read before
/// this returns.
pub(crate) trait Api: Send + Sync + 'static {
	fn call(
		&self,
		name: &'static str,
		arguments: Value,
		key: Key,
	) -> BoxFuture<'static, Result<Value, FnError>>;

	/// Calls a read-only `Kind::Query` operation, allowing HTTP clients to
	/// issue cacheable `GET` requests with `If-None-Match` / `ETag`
	/// revalidation. Defaults to [`call`](Self::call).
	fn call_query(
		&self,
		name: &'static str,
		arguments: Value,
	) -> BoxFuture<'static, Result<Value, FnError>> {
		self.call(name, arguments, Key::None)
	}

	/// Preferred HTTP wire transport for typed RPC calls. Defaults to JSON.
	fn transport(&self) -> crate::wire::Transport {
		crate::wire::Transport::Json
	}

	/// Calls an operation with an LKW v1 binary wire frame, bypassing
	/// `serde_json::Value` completely.
	fn call_wire(
		&self,
		name: &'static str,
		arguments: bytes::Bytes,
		key: Key,
	) -> BoxFuture<'static, Result<bytes::Bytes, FnError>> {
		let _ = (name, arguments, key);
		Box::pin(std::future::ready(Err(FnError::Other(
			"this client does not support LKW wire transport".to_owned(),
		))))
	}

	/// Calls a read-only `Kind::Query` operation with an LKW v1 binary wire
	/// frame, allowing HTTP clients to issue cacheable `GET` requests with
	/// `If-None-Match` / `ETag` revalidation. Defaults to
	/// [`call_wire`](Self::call_wire).
	fn call_wire_query(
		&self,
		name: &'static str,
		arguments: bytes::Bytes,
	) -> BoxFuture<'static, Result<bytes::Bytes, FnError>> {
		self.call_wire(name, arguments, Key::None)
	}
}

// Publish the app, its HTTP generation and its service cache together. A call
// already holding a client keeps its original settings across reconfiguration.
struct Clients {
	config: ClientConfig,
	protocol: NonZeroU32,
	app: Arc<dyn Api>,
	services: HashMap<&'static str, Arc<dyn Api>>,
	#[cfg(all(feature = "services", not(target_arch = "wasm32")))]
	app_services: HashMap<&'static str, Arc<dyn Api>>,
}

impl Clients {
	fn new(
		config: ClientConfig,
		protocol: NonZeroU32,
		active_origin: Option<Arc<RwLock<Option<String>>>>,
	) -> Self {
		Self {
			app: backend(config.clone(), protocol, active_origin),
			config,
			protocol,
			services: HashMap::new(),
			#[cfg(all(feature = "services", not(target_arch = "wasm32")))]
			app_services: HashMap::new(),
		}
	}
}

static CLIENTS: LazyLock<RwLock<Clients>> =
	LazyLock::new(|| RwLock::new(Clients::new(ClientConfig::default(), NonZeroU32::MIN, None)));

fn clients() -> std::sync::RwLockReadGuard<'static, Clients> {
	CLIENTS.read().unwrap_or_else(PoisonError::into_inner)
}

/// Tells the client where the server is, and how to sign requests. Call it
/// once, when the app starts. Calling it again starts a fresh client using
/// headerless HTTP v1. See [`configure_http_protocol`] to opt into a later generation.
/// Without it, the client uses the page's own origin, which works in the
/// browser; a native app answers each call with a configuration error until
/// it has an origin.
///
/// In the browser (`web` feature on `wasm32`), this initializes
/// [`leptoskit_reactive::Executor`] with `wasm-bindgen` if no local executor
/// has been set yet, so calling `configure` before `hydrate_body` or
/// `hydrate_lazy` does not panic when starting the live client.
pub fn configure(config: ClientConfig) {
	install(config, NonZeroU32::MIN);
}

/// Like [`configure`], selecting an HTTP generation for the app and its services.
/// Generation 1 stays headerless. Later generations send `Leptoskit-Protocol`
/// once, without automatic retries or downgrade. Confirm server support first,
/// since older servers may ignore the header.
///
/// # Errors
///
/// Zero is invalid and leaves the installed clients unchanged.
pub fn configure_http_protocol(config: ClientConfig, generation: u32) -> crate::Result<()> {
	let protocol = NonZeroU32::new(generation)
		.ok_or_else(|| crate::Error::invalid("HTTP protocol generation must be positive"))?;
	install(config, protocol);
	Ok(())
}

/// Configures the app's RPC client with ranked multi-route failover endpoints
/// (`Loopback -> Lan -> Tailnet -> Public -> Relay`) without changing
/// [`ClientConfig`]'s struct layout.
pub fn configure_routes(config: ClientConfig, routes: Vec<RouteEndpoint>, policy: RoutePolicy) {
	configure_routes_with_preflight(config, routes, policy, NoopPreflight);
}

/// Like [`configure_routes`], installing a custom [`RoutePreflight`] probe
/// that verifies server environment identity (`expected_env_id`) before
/// credentials are sent over any candidate route.
pub fn configure_routes_with_preflight(
	mut config: ClientConfig,
	routes: Vec<RouteEndpoint>,
	policy: RoutePolicy,
	preflight: impl RoutePreflight,
) {
	if config.origin.is_none()
		&& let Some(first) = routes.iter().min_by_key(|route| route.kind)
	{
		config.origin = Some(first.origin.clone());
	}
	let active_origin = Arc::new(RwLock::new(
		config
			.origin
			.as_deref()
			.map(|origin| origin.trim_end_matches('/').to_owned()),
	));
	live::install_routes(
		&config,
		routes,
		policy,
		Arc::new(preflight),
		Arc::clone(&active_origin),
	);
	let clients = Clients::new(config, NonZeroU32::MIN, Some(active_origin));
	*CLIENTS.write().unwrap_or_else(PoisonError::into_inner) = clients;
}

fn install(config: ClientConfig, protocol: NonZeroU32) {
	live::install(&config);
	let clients = Clients::new(config, protocol, None);
	*CLIENTS.write().unwrap_or_else(PoisonError::into_inner) = clients;
}

fn api() -> Arc<dyn Api> {
	Arc::clone(&clients().app)
}

/// While the server renders: in process.
#[cfg(all(
	feature = "server",
	any(feature = "postgres", feature = "sqlite"),
	not(target_arch = "wasm32")
))]
fn backend(
	_config: ClientConfig,
	_protocol: NonZeroU32,
	_active_origin: Option<Arc<RwLock<Option<String>>>>,
) -> Arc<dyn Api> {
	Arc::new(server::InProcess)
}

/// In a native app: the HTTP plugin.
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
fn backend(
	config: ClientConfig,
	protocol: NonZeroU32,
	active_origin: Option<Arc<RwLock<Option<String>>>>,
) -> Arc<dyn Api> {
	Arc::new(protocol::Remote::with_active_origin(
		config,
		protocol,
		native::Plugin,
		active_origin,
	))
}

/// In the browser: `fetch`.
#[cfg(all(feature = "web", not(feature = "guest"), target_arch = "wasm32"))]
fn backend(
	config: ClientConfig,
	protocol: NonZeroU32,
	active_origin: Option<Arc<RwLock<Option<String>>>>,
) -> Arc<dyn Api> {
	Arc::new(protocol::Remote::with_active_origin(
		config,
		protocol,
		browser::Fetch,
		active_origin,
	))
}

/// Anywhere else there's no way to reach the server, and each call says so.
#[cfg(not(any(
	all(
		feature = "server",
		any(feature = "postgres", feature = "sqlite"),
		not(target_arch = "wasm32")
	),
	all(any(feature = "guest", feature = "web"), target_arch = "wasm32"),
)))]
fn backend(
	config: ClientConfig,
	protocol: NonZeroU32,
	active_origin: Option<Arc<RwLock<Option<String>>>>,
) -> Arc<dyn Api> {
	match active_origin {
		Some(active_origin) => Arc::new(protocol::Remote::with_active_origin(
			config,
			protocol,
			protocol::Unreachable,
			Some(active_origin),
		)),
		None => Arc::new(protocol::Remote::new(
			config,
			protocol,
			protocol::Unreachable,
		)),
	}
}

/// The client for an operation of `service`, or of the app for `None`.
///
/// A service's operation goes to that service, never in process, even when
/// its body is linked into this build, as in a workspace-wide build: the
/// app's server doesn't serve it. The one exception is the service's own
/// process, whose installed server serves it, so a call it makes to one of
/// its own operations runs in process like the app's do in the app.
fn api_for(service: Option<&'static str>) -> Arc<dyn Api> {
	match service {
		None => api(),

		Some(service) if serves_in_process(service) => api(),
		Some(service) => services::api(service),
	}
}

/// Whether this process's installed server serves `service`'s operations.
#[cfg(all(
	feature = "server",
	any(feature = "postgres", feature = "sqlite"),
	not(target_arch = "wasm32")
))]
fn serves_in_process(service: &str) -> bool {
	crate::server::installed().is_some_and(|server| server.service_name() == Some(service))
}

#[cfg(not(all(
	feature = "server",
	any(feature = "postgres", feature = "sqlite"),
	not(target_arch = "wasm32")
)))]
fn serves_in_process(_service: &str) -> bool {
	false
}

/// Calls an operation and returns its result.
///
/// A mutation goes with a fresh idempotency key. On HTTP v1 the client may
/// send it again when the network drops its answer, and it still runs once.
///
/// While the server renders, the call runs in process as the request being
/// rendered, which it reads when `call` is called, not when the future is
/// first polled.
///
/// # Errors
///
/// The operation's own failure, classified as [`FnError`]: an
/// `rpc::Error::Invalid` as [`FnError::Invalid`] and the others as
/// [`FnError::Server`]; [`FnError::Network`] when the server couldn't be
/// reached; [`FnError::Decode`] when its answer didn't fit `O::Output`.
#[expect(
	clippy::needless_pass_by_value,
	reason = "a call is written `call(Op { … })`: the arguments are built for it"
)]
pub fn call<O: Operation>(
	op: O,
) -> impl Future<Output = Result<O::Output, FnError>> + Send + 'static {
	let key = if O::KIND == crate::Kind::Mutation {
		Key::Fresh
	} else {
		Key::None
	};

	send(&op, key)
}

/// Calls an operation with explicit options, such as an idempotency key the
/// app keeps itself, for example across restarts.
///
/// # Errors
///
/// As [`call`].
#[expect(
	clippy::needless_pass_by_value,
	reason = "a call is written `call(Op { … })`: the arguments are built for it"
)]
pub fn call_with<O: Operation>(
	op: O,
	options: CallOptions,
) -> impl Future<Output = Result<O::Output, FnError>> + Send + 'static {
	send(&op, options.idempotency_key.map_or(Key::None, Key::Given))
}

/// Calls an operation another service runs, as the app: signed with the
/// service's token (`$LEPTOSKIT_SERVICE_<NAME>_TOKEN`), so the service
/// identifies the call with the caller `"app"`.
///
/// This is how the app's server reaches what only the app may: a
/// service's admin queries, say. Nothing else calls as the app. [`call`],
/// [`query_scope`], [`use_rpc_query`] and the live hooks call a service as
/// whoever the browser would: the signed-in person, when the app forwards
/// identity to the service, and otherwise an anonymous caller, also while
/// the server renders. So a page never renders, or embeds in its HTML,
/// anything the person's browser couldn't fetch itself. Keep what this
/// returns on the server.
///
/// Only a server has a service's token, so this exists only outside
/// Wasm, with the `services` feature. A service calling one of its own
/// operations runs it in process, as [`call`] does.
///
/// # Errors
///
/// As [`call`]; [`FnError::Other`] when `O` isn't a service's operation, or
/// the service's URL or token isn't set.
#[cfg(all(feature = "services", not(target_arch = "wasm32")))]
#[expect(
	clippy::needless_pass_by_value,
	reason = "a call is written `call_as_app(Op { … })`: the arguments are built for it"
)]
pub fn call_as_app<O: Operation>(
	op: O,
) -> impl Future<Output = Result<O::Output, FnError>> + Send + 'static {
	let key = if O::KIND == crate::Kind::Mutation {
		Key::Fresh
	} else {
		Key::None
	};

	let api = match O::SERVICE {
		None => Err(FnError::Other(format!(
			"`{}` is one of the app's own operations: `call_as_app` calls another service's; \
				 use `call`",
			O::NAME
		))),

		Some(service) if serves_in_process(service) => Ok(api()),
		Some(service) => Ok(services::as_app(service)),
	};

	let pending = api.and_then(|api| start_call(api.as_ref(), &op, key));
	finish_call::<O>(pending)
}

/// Calls one service's operations as the app, from a process that was told
/// where the service is and its token rather than reading them from the
/// environment: what [`call_as_app`] does, for a separate program acting
/// for the app, such as its admin.
///
/// ```ignore
/// let analytics = rpc::AppCaller::new("analytics", "http://127.0.0.1:3110", token);
/// let answer = analytics.call(Run { query }).await?;
/// ```
///
/// Keep it on the server, like the token it holds.
#[cfg(all(feature = "services", not(target_arch = "wasm32")))]
#[derive(Clone)]
pub struct AppCaller {
	service: &'static str,
	api: Arc<dyn Api>,
}

#[cfg(all(feature = "services", not(target_arch = "wasm32")))]
impl AppCaller {
	/// Calls `service` at its private `url` (its origin, such as
	/// `http://127.0.0.1:3110`), signed with `token`.
	pub fn new(service: &'static str, url: impl Into<String>, token: impl Into<String>) -> Self {
		Self {
			service,
			api: services::as_app_at(service, url.into(), token.into()),
		}
	}

	/// The service it calls.
	#[must_use]
	pub fn service(&self) -> &'static str {
		self.service
	}

	/// Calls `op`, which must be one of this service's operations.
	///
	/// # Errors
	///
	/// As [`call_as_app`]; [`FnError::Other`] when `op` belongs to another
	/// service or to the app itself.
	#[expect(
		clippy::needless_pass_by_value,
		reason = "a call is written `caller.call(Op { … })`: the arguments are built for it"
	)]
	pub fn call<O: Operation>(
		&self,
		op: O,
	) -> impl Future<Output = Result<O::Output, FnError>> + Send + 'static {
		let key = if O::KIND == crate::Kind::Mutation {
			Key::Fresh
		} else {
			Key::None
		};
		let pending = if O::SERVICE == Some(self.service) {
			start_call(self.api.as_ref(), &op, key)
		} else {
			Err(FnError::Other(format!(
				"`{}` isn't one of the `{}` service's operations",
				O::NAME,
				self.service
			)))
		};

		finish_call::<O>(pending)
	}
}

#[cfg(all(feature = "services", not(target_arch = "wasm32")))]
impl std::fmt::Debug for AppCaller {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("AppCaller")
			.field("service", &self.service)
			.finish_non_exhaustive()
	}
}

enum PendingCall {
	Json(BoxFuture<'static, Result<Value, FnError>>),
	Wire(BoxFuture<'static, Result<bytes::Bytes, FnError>>),
}

fn start_call<O: Operation>(api: &dyn Api, op: &O, key: Key) -> Result<PendingCall, FnError> {
	let is_query = O::KIND == crate::Kind::Query;
	match api.transport() {
		crate::wire::Transport::Json => serde_json::to_value(op)
			.map(|arguments| {
				if is_query {
					PendingCall::Json(api.call_query(O::NAME, arguments))
				} else {
					PendingCall::Json(api.call(O::NAME, arguments, key))
				}
			})
			.map_err(|error| FnError::Invalid(format!("the arguments aren't JSON: {error}"))),
		crate::wire::Transport::Wire(compression) => {
			let opts = leptoskit_wire::Options {
				compression,
				human_readable: true,
				..leptoskit_wire::Options::default()
			};
			leptoskit_wire::to_bytes_with(op, opts)
				.map(|arguments| {
					let bytes = bytes::Bytes::from(arguments);
					if is_query {
						PendingCall::Wire(api.call_wire_query(O::NAME, bytes))
					} else {
						PendingCall::Wire(api.call_wire(O::NAME, bytes, key))
					}
				})
				.map_err(|error| {
					FnError::Invalid(format!("the arguments aren't valid LKW wire: {error}"))
				})
		}
	}
}

async fn finish_call<O: Operation>(
	pending: Result<PendingCall, FnError>,
) -> Result<O::Output, FnError> {
	match pending? {
		PendingCall::Json(fut) => {
			let value = fut.await?;
			serde_json::from_value(value)
				.map_err(|error| FnError::Decode(format!("`{}` answered with {error}", O::NAME)))
		}
		PendingCall::Wire(fut) => {
			let bytes = fut.await?;
			leptoskit_wire::from_bytes_with(&bytes, None, &leptoskit_wire::Limits::rpc(), true)
				.map_err(|error| FnError::Decode(format!("`{}` answered with {error}", O::NAME)))
		}
	}
}

fn send<O: Operation>(
	op: &O,
	key: Key,
) -> impl Future<Output = Result<O::Output, FnError>> + Send + 'static + use<O> {
	let api = api_for(O::SERVICE);
	let pending = start_call(api.as_ref(), op, key);
	finish_call::<O>(pending)
}

/// A query's arguments as a cache key: two keys are equal when their
/// arguments serialize the same, so the argument types needn't implement
/// `Hash` or `Eq`.
pub struct Args<O> {
	op: O,
	json: Arc<str>,
}

impl<O: Operation> Args<O> {
	/// The key for `op`.
	///
	/// # Panics
	///
	/// If `op` doesn't serialize, which the derived `Serialize` of an
	/// argument struct only does for a map with keys that aren't strings.
	pub fn new(op: O) -> Self {
		let json = serde_json::to_string(&op)
			.expect("an operation's arguments serialize, as they must to be sent");
		Self {
			op,
			json: Arc::from(json),
		}
	}

	/// The arguments.
	pub fn get(&self) -> &O {
		&self.op
	}

	/// The arguments, by value.
	pub fn into_inner(self) -> O {
		self.op
	}

	/// The canonical JSON encoding computed when the key was created.
	pub(crate) fn as_json(&self) -> &str {
		&self.json
	}
}

impl<O: Operation> From<O> for Args<O> {
	fn from(op: O) -> Self {
		Self::new(op)
	}
}

impl<O: Clone> Clone for Args<O> {
	fn clone(&self) -> Self {
		Self {
			op: self.op.clone(),
			json: Arc::clone(&self.json),
		}
	}
}

impl<O> PartialEq for Args<O> {
	fn eq(&self, other: &Self) -> bool {
		self.json == other.json
	}
}

impl<O> Eq for Args<O> {}

impl<O> std::hash::Hash for Args<O> {
	fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
		self.json.hash(state);
	}
}

impl<O> std::fmt::Debug for Args<O> {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(&self.json)
	}
}

/// The cache's name for an operation's queries and mutations: `rpc:<name>`,
/// or `rpc:<service>/<name>` for one a service owns, so an app operation and
/// a service operation with the same name never share cached results.
pub(crate) fn scope_name(service: Option<&str>, name: &str) -> String {
	match service {
		Some(service) => format!("rpc:{service}/{name}"),
		None => format!("rpc:{name}"),
	}
}

/// The `leptoskit_query` scope of a query, named `rpc:<name>`: its results
/// are cached by arguments and shared by every screen that reads them, and
/// travel from the server's render to the browser, errors included.
///
/// ```ignore
/// client.invalidate_scope(&query_scope::<Messages>()).await;
/// client.set_query_data(&query_scope::<Messages>(), Args::new(Messages { channel, limit: 50 }), rows);
/// ```
pub fn query_scope<Q>() -> QueryScope<Args<Q>, Q::Output, FnError>
where
	Q: Operation,
	Q::Output: Clone,
{
	QueryScope::new(|args: Args<Q>| call(args.into_inner()))
		.with_name(&scope_name(Q::SERVICE, Q::NAME))
		.with_final_errors(turned_down)
		.with_ssr()
		.with_ssr_errors()
}

/// Whether the server itself answered with the error, as it would again: a
/// query says so at once instead of asking three more times. Asking again
/// may help with a lost connection, or a gateway answering for a server that
/// is being replaced ([`FnError::Other`]).
fn turned_down(error: &FnError) -> bool {
	matches!(
		error,
		FnError::Refused { .. } | FnError::Invalid(_) | FnError::Server(_)
	)
}

/// A background job's state: live over the app's socket when it has one,
/// so each step and progress update arrives as it's written, and otherwise
/// polled every second while the component is mounted.
///
/// ```ignore
/// let invite = use_job(move || invite_id.get().to_string());
/// invite.data().map(|job| job.state);
/// ```
#[cfg(any(not(feature = "server"), feature = "postgres", feature = "sqlite"))]
#[track_caller]
pub fn use_job(
	id: impl Fn() -> String + Send + Sync + 'static,
) -> QueryHandle<crate::jobs::JobStatus, FnError> {
	if live::available() {
		return use_live(move || crate::jobs::JobStatusArgs { id: id() });
	}

	let scope = QueryScope::new(|args: Args<crate::jobs::JobStatusArgs>| call(args.into_inner()))
		.with_name("rpc:job_status")
		.with_final_errors(turned_down)
		.with_refetch_interval(std::time::Duration::from_secs(1));
	use_query(scope, move || {
		Args::new(crate::jobs::JobStatusArgs { id: id() })
	})
}

/// The signed-in person's inbox, newest first, live on every device they
/// have open, with the actions that clear it.
///
/// ```ignore
/// let inbox = use_inbox();
/// let unread = move || inbox.notices.data().map_or(0, |inbox| inbox.unread);
/// inbox.mark_read(notice.id.clone());
/// inbox.mark_all_read();
/// ```
#[cfg(any(not(feature = "server"), feature = "postgres", feature = "sqlite"))]
#[track_caller]
pub fn use_inbox() -> InboxHandle {
	InboxHandle {
		notices: use_live(|| crate::inbox::InboxArgs { limit: 50 }),
		read: use_mutation(mutation_scope::<crate::inbox::MarkRead>()),
		all_read: use_mutation(mutation_scope::<crate::inbox::MarkAllRead>()),
	}
}

/// What [`use_inbox`] returns.
#[cfg(any(not(feature = "server"), feature = "postgres", feature = "sqlite"))]
pub struct InboxHandle {
	/// The newest fifty notices and the unread count, as one query, so the
	/// badge never disagrees with the list.
	pub notices: QueryHandle<crate::inbox::Inbox, FnError>,
	read: MutationHandle<crate::inbox::MarkRead, (), FnError>,
	all_read: MutationHandle<crate::inbox::MarkAllRead, u64, FnError>,
}

#[cfg(any(not(feature = "server"), feature = "postgres", feature = "sqlite"))]
impl InboxHandle {
	/// How many notices are unread, once the inbox has loaded.
	pub fn unread(&self) -> u64 {
		self.notices.data().map_or(0, |inbox| inbox.unread)
	}

	/// Marks notice `id` read.
	pub fn mark_read(&self, id: impl Into<String>) {
		self.read.mutate(crate::inbox::MarkRead { id: id.into() });
	}

	/// Marks every notice read.
	pub fn mark_all_read(&self) {
		self.all_read.mutate(crate::inbox::MarkAllRead {});
	}
}

/// A query's result, as a query handle that refetches when the arguments
/// `args` reads change.
///
/// ```ignore
/// let messages = use_rpc_query(move || Messages { channel: channel.get(), limit: 50 });
/// ```
#[track_caller]
pub fn use_rpc_query<Q>(
	args: impl Fn() -> Q + Send + Sync + 'static,
) -> QueryHandle<Q::Output, FnError>
where
	Q: Operation,
	Q::Output: Clone,
{
	use_query(query_scope::<Q>(), move || Args::new(args()))
}

/// The `leptoskit_query` scope of a mutation, named `rpc:<name>`. Add an
/// optimistic update with `with_on_mutate`, and refresh the queries it
/// changes in `with_on_success`:
///
/// ```ignore
/// let send = use_mutation(
/// 	mutation_scope::<SendMessage>().with_on_success_async(|args| async move {
/// 		args.client.invalidate_scope(&query_scope::<Messages>()).await;
/// 	}),
/// );
/// ```
///
/// Each run sends a fresh idempotency key, and the client resends it with
/// the same key when the network drops the answer, so the mutation runs
/// once.
///
/// While the app holds an open live connection (or keeps an offline queue),
/// the mutation goes over it, as [`use_live_mutation`] sends it: it resolves
/// once the connection has applied the transition that includes its
/// writes, so `on_success` sees them in every live query on screen.
/// Otherwise, as while the server renders, it goes over HTTP.
pub fn mutation_scope<M>() -> MutationScope<M, M::Output, FnError>
where
	M: Operation,
	M::Output: Clone,
{
	MutationScope::new(|op: M| live::send_or_call(op)).with_name(&scope_name(M::SERVICE, M::NAME))
}

/// The `leptoskit_query` scope of an action, named `rpc:<name>`: run it with
/// `mutate`, and read whether it's pending and what it returned. An action
/// is never sent twice, since it isn't safe to repeat.
pub fn action_scope<A>() -> MutationScope<A, A::Output, FnError>
where
	A: Operation,
	A::Output: Clone,
{
	MutationScope::new(|op: A| call(op)).with_name(&scope_name(A::SERVICE, A::NAME))
}

/// An action, ready to run from a screen: `.mutate(args)` runs it once, and
/// `.is_pending()` and `.data()` follow it.
///
/// ```ignore
/// let summarize = use_action::<SummarizeChannel>();
/// summarize.mutate(SummarizeChannel { channel });
/// let summary = move || summarize.data();
/// ```
#[track_caller]
pub fn use_action<A>() -> MutationHandle<A, A::Output, FnError>
where
	A: Operation,
	A::Output: Clone,
{
	use_mutation(action_scope::<A>())
}
