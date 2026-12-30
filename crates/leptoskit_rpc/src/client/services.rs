//! The clients for operations another service runs, one per service.
//!
//! An operation declared with `#[rpc::query(service = "analytics")]` is
//! sent to the `analytics` service rather than the app's own server:
//!
//! - in the browser and in a native app, to
//!   `{origin}/_leptoskit/services/analytics/rpc/<name>`, on the app's origin,
//!   which the edge (or `leptoskit dev`) forwards to the service. The app's own
//!   credentials don't go along: only those
//!   [`ClientConfig::service_credentials`] names for the service do. In the
//!   browser the page's cookies still go with every same-origin request; the
//!   edge strips them for services the app doesn't trust.
//! - from a Rust server, such as the app's while it renders, to
//!   `$LEPTOSKIT_SERVICE_ANALYTICS_URL/_leptoskit/services/analytics/rpc/
//!   <name>`, as an anonymous caller: what the server renders is what the
//!   browser would fetch. [`call_as_app`](super::call_as_app) is the one way to
//!   call as the app, signed with `$LEPTOSKIT_SERVICE_ANALYTICS_TOKEN`; no
//!   query or live hook ever does, and the token never reaches the browser.
//!
//! When the app forwards identity to the service (`forward_identity` in its
//! `[services.<name>]` table), the browser and a native app sign the
//! service's calls and its live connection with a token the app's server
//! mints for the signed-in person and that service alone ([`IdentityToken`]),
//! and the server signs the calls it makes while rendering a page with one
//! for the person it renders for. Either way the service sees the same person,
//! so a rendered page still holds only what that person's browser could fetch.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::RwLock;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use leptoskit_query::BoxFuture;
use serde_json::Value;

use super::Api;
use super::ClientConfig;
use super::Key;
use crate::FnError;

/// The configuration [`configure`](super::configure) was last given, or
/// the default: the page's own origin.
pub(crate) fn config() -> ClientConfig {
	super::clients().config.clone()
}

/// The client for the service `service`.
pub(crate) fn api(service: &'static str) -> Arc<dyn Api> {
	if let Some(api) = super::clients().services.get(service) {
		return Arc::clone(api);
	}

	let clients = &mut *super::CLIENTS
		.write()
		.unwrap_or_else(PoisonError::into_inner);
	let api = clients
		.services
		.entry(service)
		.or_insert_with(|| backend(service, &clients.config, clients.protocol));
	Arc::clone(api)
}

/// The origin a service's routes live under, for a client whose origin is
/// `origin`: `{origin}/_leptoskit/services/<service>`. Compiled where
/// something reaches a service: the browser and a native app through
/// `at_service`, and a server through `FromEnvironment`.
#[cfg(any(
	test,
	all(any(feature = "guest", feature = "web"), target_arch = "wasm32"),
	all(feature = "services", not(target_arch = "wasm32")),
))]
pub(crate) fn service_origin(origin: Option<&str>, service: &str) -> String {
	format!(
		"{}{}",
		origin.unwrap_or_default().trim_end_matches('/'),
		crate::service_prefix(service)
	)
}

/// The app's configuration as a service's client sees it: the same
/// origin, the credentials [`ClientConfig::service_credentials`] names for
/// `service` and no others, and no offline queue. The queue, its storage
/// and its status belong to the app's own connection: a service's
/// mutations go over HTTP whenever its socket is down.
///
/// A service the app names no credentials for gets, in the browser and in
/// a native app, an [`IdentityToken`] for it: the signed-in person's token
/// for that service, when the app forwards identity to it, and nothing
/// otherwise.
pub(crate) fn for_service(config: &ClientConfig, service: &str) -> ClientConfig {
	ClientConfig {
		origin: config.origin.clone(),
		credentials: config
			.service_credentials
			.get(service)
			.cloned()
			.or_else(|| identity_credentials(service)),
		offline_queue: false,
		offline_store: None,
		service_credentials: std::collections::BTreeMap::new(),
		// A service's routes keep the toolkit's default mounts under its
		// prefix: the app's `[rpc].path` moves its own operations, and
		// generated clients a service exported point at its own.
		rpc_path: crate::RPC_ROUTE_PREFIX.to_owned(),
		live_path: crate::live::LIVE_PATH.to_owned(),
		transport: config.transport,
	}
}

/// In the browser and a native app: the [`IdentityToken`] for `service`,
/// one per service, which its HTTP calls and its live connection share.
#[cfg(target_arch = "wasm32")]
#[expect(
	clippy::unnecessary_wraps,
	reason = "a server's version has nothing to give"
)]
fn identity_credentials(service: &str) -> Option<Arc<dyn super::Credentials>> {
	static TOKENS: Mutex<Option<HashMap<String, Arc<IdentityToken>>>> = Mutex::new(None);
	let mut tokens = TOKENS.lock().unwrap_or_else(PoisonError::into_inner);
	let token = tokens
		.get_or_insert_with(HashMap::new)
		.entry(service.to_owned())
		.or_insert_with(|| Arc::new(IdentityToken::new(service, super::api)));
	Some(Arc::clone(token) as Arc<dyn super::Credentials>)
}

/// A server signs its calls to a service itself: see [`FromEnvironment`].
#[cfg(not(target_arch = "wasm32"))]
fn identity_credentials(_service: &str) -> Option<Arc<dyn super::Credentials>> {
	None
}

/// Bumped whenever the app's sign-in may have changed
/// ([`reauthenticate`](super::reauthenticate)), so a token fetched for
/// whoever was signed in before is never sent after.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Forgets every service's token: the person they named may have signed
/// out, or someone else signed in.
pub(crate) fn forget_identities() {
	GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// How long before a token runs out the client asks for a new one.
const RENEW_BEFORE_MS: u64 = 60_000;

/// How long the client goes without asking again after the app answered
/// that it has no token to give: nobody is signed in, or the app doesn't
/// forward identity to the service. A sign-in asks again at once.
const UNSIGNED_FOR_MS: u64 = 300_000;

/// How long the client waits before asking again after asking failed,
/// such as a dropped connection or a server error: doubling with each
/// failure in a row, up to [`UNSIGNED_FOR_MS`].
const FAILED_FOR_MS: u64 = 2_000;

/// What signs a service's calls in the browser and in a native app: the
/// signed-in person's token for that service, which the app's server mints
/// (`rpc.service_token`, over the app's own client and credentials) and
/// which no other service accepts.
///
/// It keeps the token until a minute before it runs out, asks again when
/// the service refuses it, and forgets it on
/// [`reauthenticate`](super::reauthenticate), which `leptoskit_auth`'s client
/// calls on every sign-in and sign-out. Calls made while it asks wait for
/// the same answer. When the app gives no token, calls go without one:
/// they're anonymous, never more than that.
#[cfg_attr(
	not(target_arch = "wasm32"),
	allow(dead_code, reason = "a server signs its calls to a service itself")
)]
pub(crate) struct IdentityToken {
	inner: Arc<Inner>,
}

struct Inner {
	service: String,
	/// The app's own client, which asks for the token.
	app: Arc<dyn Fn() -> Arc<dyn Api> + Send + Sync>,
	state: Mutex<State>,
}

/// An answer the app is still giving, which every call that needs it waits
/// for.
type Pending = futures::future::Shared<BoxFuture<'static, Option<String>>>;

#[derive(Default)]
struct State {
	held: Option<Held>,
	/// The question in flight, and the sign-in generation it was asked in.
	pending: Option<(u64, Pending)>,
	/// How many times in a row asking failed.
	failures: u32,
}

/// What a service's client holds for it now.
enum Kept {
	/// `Bearer <token>`.
	Token(String),
	/// The app gave no token, or couldn't be asked: call anonymously.
	Unsigned,
	/// Nothing current: ask the app.
	Nothing,
}

/// A token, or the lack of one, and how long to keep it.
struct Held {
	generation: u64,
	/// `Bearer <token>`, or `None` to call anonymously.
	authorization: Option<String>,
	/// When to ask again, in [`leptoskit_query::now_ms`] milliseconds.
	until_ms: u64,
}

/// What the app answered.
enum Answer {
	Token(crate::ServiceToken),
	/// It has no token to give.
	None,
	/// It couldn't be asked, or answered with an error.
	Failed,
}

#[cfg_attr(
	not(target_arch = "wasm32"),
	allow(dead_code, reason = "a server signs its calls to a service itself")
)]
impl IdentityToken {
	pub(crate) fn new(
		service: &str,
		app: impl Fn() -> Arc<dyn Api> + Send + Sync + 'static,
	) -> Self {
		Self {
			inner: Arc::new(Inner {
				service: service.to_owned(),
				app: Arc::new(app),
				state: Mutex::new(State::default()),
			}),
		}
	}
}

impl Inner {
	fn state(&self) -> std::sync::MutexGuard<'_, State> {
		self.state.lock().unwrap_or_else(PoisonError::into_inner)
	}

	/// What's held, if it's still current.
	fn current(&self) -> Kept {
		let state = self.state();
		let current = state.held.as_ref().filter(|held| {
			held.generation == GENERATION.load(Ordering::SeqCst)
				&& leptoskit_query::now_ms() < held.until_ms
		});

		match current {
			Some(Held {
				authorization: Some(authorization),
				..
			}) => Kept::Token(authorization.clone()),
			Some(_) => Kept::Unsigned,
			None => Kept::Nothing,
		}
	}

	/// The app's answer: the one already being asked for in this sign-in,
	/// or a new question.
	async fn fetch(self: &Arc<Self>) -> Option<String> {
		let generation = GENERATION.load(Ordering::SeqCst);
		let pending = {
			let mut state = self.state();

			match &state.pending {
				Some((asked_in, pending)) if *asked_in == generation => pending.clone(),
				_ => {
					let inner = Arc::clone(self);
					let ask: BoxFuture<'static, Option<String>> =
						Box::pin(async move { inner.ask(generation).await });
					let pending = futures::FutureExt::shared(ask);
					state.pending = Some((generation, pending.clone()));
					pending
				}
			}
		};

		pending.await
	}

	/// Asks the app for a token, and keeps the answer. A sign-in or
	/// sign-out while it was asked makes the answer someone else's, so the
	/// call then goes without one.
	async fn ask(&self, generation: u64) -> Option<String> {
		let asked = leptoskit_query::now_ms();

		let answer = match (self.app)()
			.call(
				crate::service::SERVICE_TOKEN_OPERATION,
				serde_json::json!({ "service": self.service }),
				Key::None,
			)
			.await
		{
			Ok(value) => match serde_json::from_value::<Option<crate::ServiceToken>>(value) {
				Ok(Some(minted)) => Answer::Token(minted),
				Ok(None) => Answer::None,
				Err(_) => Answer::Failed,
			},

			Err(_) => Answer::Failed,
		};

		let mut state = self.state();

		if state
			.pending
			.as_ref()
			.is_some_and(|(asked_in, _)| *asked_in == generation)
		{
			state.pending = None;
		}

		if GENERATION.load(Ordering::SeqCst) != generation {
			return None;
		}

		let (authorization, lasts) = match answer {
			Answer::Token(minted) => {
				state.failures = 0;
				let lasts = minted
					.expires_in
					.saturating_mul(1000)
					.saturating_sub(RENEW_BEFORE_MS);
				(Some(format!("Bearer {}", minted.token)), lasts)
			}
			Answer::None => {
				state.failures = 0;
				(None, UNSIGNED_FOR_MS)
			}
			Answer::Failed => {
				let wait = FAILED_FOR_MS
					.saturating_mul(1 << state.failures.min(16))
					.min(UNSIGNED_FOR_MS);
				state.failures = state.failures.saturating_add(1);
				(None, wait)
			}
		};

		state.held = Some(Held {
			generation,
			authorization: authorization.clone(),
			until_ms: asked.saturating_add(lasts),
		});
		authorization
	}
}

impl super::Credentials for IdentityToken {
	fn authorization(&self) -> BoxFuture<'_, Result<Option<String>, FnError>> {
		Box::pin(async move {
			match self.inner.current() {
				Kept::Token(authorization) => Ok(Some(authorization)),
				Kept::Unsigned => Ok(None),
				Kept::Nothing => Ok(self.inner.fetch().await),
			}
		})
	}

	/// The service refused `sent`, or its live connection asked for a new
	/// one: asks the app again, unless another call already has, or the
	/// call went anonymously and the client is still waiting to ask.
	fn refused(&self, sent: Option<String>) -> BoxFuture<'_, Result<bool, FnError>> {
		Box::pin(async move {
			match self.inner.current() {
				Kept::Token(current) if Some(&current) != sent.as_ref() => return Ok(true),
				Kept::Unsigned if sent.is_none() => return Ok(false),
				_ => {}
			}

			let renewed = self.inner.fetch().await;
			Ok(renewed.is_some() && renewed != sent)
		})
	}
}

/// The app's configuration, pointed at `service`'s routes: see
/// [`for_service`]. Only the browser and a native app use it; a server
/// reaches services by their environment.
#[cfg(any(
	test,
	all(any(feature = "guest", feature = "web"), target_arch = "wasm32")
))]
pub(crate) fn at_service(config: &ClientConfig, service: &str) -> ClientConfig {
	let config = for_service(config, service);
	ClientConfig {
		origin: Some(service_origin(config.origin.as_deref(), service)),
		..config
	}
}

/// In a native app: the HTTP plugin, to the app's origin.
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
fn backend(service: &'static str, config: &ClientConfig, protocol: NonZeroU32) -> Arc<dyn Api> {
	Arc::new(super::protocol::Remote::new(
		at_service(config, service),
		protocol,
		super::native::Plugin,
	))
}

/// In the browser: `fetch`, to the page's origin.
#[cfg(all(feature = "web", not(feature = "guest"), target_arch = "wasm32"))]
fn backend(service: &'static str, config: &ClientConfig, protocol: NonZeroU32) -> Arc<dyn Api> {
	Arc::new(super::protocol::Remote::new(
		at_service(config, service),
		protocol,
		super::browser::Fetch,
	))
}

/// From a server: HTTP to the service's private URL.
#[cfg(all(feature = "services", not(target_arch = "wasm32")))]
fn backend(service: &'static str, config: &ClientConfig, protocol: NonZeroU32) -> Arc<dyn Api> {
	Arc::new(
		FromEnvironment::new(
			service,
			protocol,
			super::reqwest::Reqwest::shared(),
			|name| std::env::var(name).ok(),
		)
		.with_transport(config.transport),
	)
}

/// From a server, as the app: HTTP to the service's private URL, signed
/// with the service's token. What [`call_as_app`](super::call_as_app)
/// sends with, cached per service so `ETag` caches and single-flight
/// deduplication persist across calls.
#[cfg(all(feature = "services", not(target_arch = "wasm32")))]
pub(crate) fn as_app(service: &'static str) -> Arc<dyn Api> {
	if let Some(api) = super::clients().app_services.get(service) {
		return Arc::clone(api);
	}

	let clients = &mut *super::CLIENTS
		.write()
		.unwrap_or_else(PoisonError::into_inner);
	let api = clients.app_services.entry(service).or_insert_with(|| {
		Arc::new(
			FromEnvironment::new(
				service,
				clients.protocol,
				super::reqwest::Reqwest::shared(),
				|name| std::env::var(name).ok(),
			)
			.with_transport(clients.config.transport)
			.signed_as_app(),
		)
	});
	Arc::clone(api)
}

/// As [`as_app`], at `url` with `token` instead of the environment's: what
/// [`AppCaller`](super::AppCaller) sends with.
#[cfg(all(feature = "services", not(target_arch = "wasm32")))]
pub(crate) fn as_app_at(service: &'static str, url: String, token: String) -> Arc<dyn Api> {
	let (protocol, transport) = {
		let clients = super::clients();
		(clients.protocol, clients.config.transport)
	};
	let url_name = crate::service_env_name(service, "URL");
	let token_name = crate::service_env_name(service, "TOKEN");
	Arc::new(
		FromEnvironment::new(
			service,
			protocol,
			super::reqwest::Reqwest::shared(),
			move |name| {
				if name == url_name {
					Some(url.clone())
				} else if name == token_name {
					Some(token.clone())
				} else {
					None
				}
			},
		)
		.with_transport(transport)
		.signed_as_app(),
	)
}

/// Anywhere else there's no way to reach a service, and each call says so.
#[cfg(not(any(
	all(any(feature = "guest", feature = "web"), target_arch = "wasm32"),
	all(feature = "services", not(target_arch = "wasm32")),
)))]
fn backend(service: &'static str, _config: &ClientConfig, _protocol: NonZeroU32) -> Arc<dyn Api> {
	Arc::new(Refuse(format!(
		"this build can't reach the `{service}` service: turn on leptoskit_rpc's `web` feature \
		 for the browser, `guest` for a native app, or `services` for a server"
	)))
}

/// Answers every call with the same error.
#[cfg_attr(
	any(
		all(any(feature = "guest", feature = "web"), target_arch = "wasm32"),
		all(feature = "services", not(target_arch = "wasm32")),
	),
	allow(
		dead_code,
		reason = "only a build with no way to reach a service uses it"
	)
)]
struct Refuse(String);

impl Api for Refuse {
	fn call(
		&self,
		_name: &'static str,
		_arguments: Value,
		_key: Key,
	) -> BoxFuture<'static, Result<Value, FnError>> {
		Box::pin(std::future::ready(Err(FnError::Other(self.0.clone()))))
	}
}

/// Reads an environment variable by name.
type Lookup = dyn Fn(&str) -> Option<String> + Send + Sync;

/// Cache key for persistent service [`Remote`](super::protocol::Remote) clients:
/// `(service_origin, optional_bearer_token)`.
type RemoteCacheKey = (String, Option<String>);

/// Maximum distinct `(origin, token)` pairs cached in one [`FromEnvironment`]
/// instance if environment variables rotate at runtime.
#[cfg(any(test, all(feature = "services", not(target_arch = "wasm32"))))]
const MAX_CACHED_REMOTES: usize = 16;

/// A server's client for one service: reads where the service is, and its
/// token, from the environment on each call, so a service started after the
/// app is still found. It calls as an anonymous caller unless made with
/// [`signed_as_app`](Self::signed_as_app).
#[cfg_attr(
	not(all(feature = "services", not(target_arch = "wasm32"))),
	allow(
		dead_code,
		reason = "only a server reaches services by their environment"
	)
)]
pub(crate) struct FromEnvironment<H> {
	service: &'static str,
	protocol: NonZeroU32,
	transport: crate::wire::Transport,
	http: H,
	/// Whether calls carry the service's token, so the service identifies
	/// them as the app.
	as_app: bool,
	/// Reads an environment variable: the process's own, or a test's.
	lookup: Arc<Lookup>,
	/// Persistent [`Remote`](super::protocol::Remote) clients for anonymous and
	/// `as_app` calls so conditional-`GET` `ETag` caches, `405` POST-only memory,
	/// and single-flight deduplication survive across calls.
	remotes: RwLock<HashMap<RemoteCacheKey, Arc<super::protocol::Remote<H>>>>,
}

#[cfg_attr(
	not(all(feature = "services", not(target_arch = "wasm32"))),
	allow(
		dead_code,
		reason = "only a server reaches services by their environment"
	)
)]
impl<H: super::protocol::Http + Clone> FromEnvironment<H> {
	pub(crate) fn new(
		service: &'static str,
		protocol: NonZeroU32,
		http: H,
		lookup: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
	) -> Self {
		Self {
			service,
			protocol,
			transport: ClientConfig::default().transport,
			http,
			as_app: false,
			lookup: Arc::new(lookup),
			remotes: RwLock::new(HashMap::new()),
		}
	}

	/// Selects the wire transport for service calls.
	#[must_use]
	pub(crate) fn with_transport(mut self, transport: crate::wire::Transport) -> Self {
		self.transport = transport;
		self
	}

	/// Calls as the app: with `$LEPTOSKIT_SERVICE_<NAME>_TOKEN`.
	#[must_use]
	pub(crate) fn signed_as_app(mut self) -> Self {
		self.as_app = true;
		self
	}

	fn read(&self, suffix: &str) -> Option<String> {
		(self.lookup)(&crate::service_env_name(self.service, suffix))
			.filter(|value| !value.trim().is_empty())
	}
}

#[cfg(any(test, all(feature = "services", not(target_arch = "wasm32"))))]
impl<H: super::protocol::Http + Clone> FromEnvironment<H> {
	fn resolve_target(&self, name: &'static str) -> Result<(String, Option<String>), FnError> {
		let Some(url) = self.read("URL") else {
			let variable = crate::service_env_name(self.service, "URL");
			return Err(FnError::Other(format!(
				"`{name}` runs in the `{}` service, and {variable} isn't set: run the app with \
				 `leptoskit dev` or `leptoskit serve`, or set it to the service's private URL",
				self.service
			)));
		};
		let token = if self.as_app {
			let Some(token) = self.read("TOKEN") else {
				let variable = crate::service_env_name(self.service, "TOKEN");
				return Err(FnError::Other(format!(
					"`{name}` is called as the app, and {variable} isn't set: run the app with \
					 `leptoskit dev` or `leptoskit serve`, or set it to the `{}` service's token",
					self.service
				)));
			};
			Some(token)
		} else {
			None
		};
		Ok((service_origin(Some(&url), self.service), token))
	}

	fn service_config(
		&self,
		origin: String,
		credentials: Option<Arc<dyn super::Credentials>>,
	) -> ClientConfig {
		// A service keeps the toolkit's default mounts under its prefix:
		// this build's `[rpc].path` moves the app's own operations.
		ClientConfig {
			origin: Some(origin),
			credentials,
			rpc_path: crate::RPC_ROUTE_PREFIX.to_owned(),
			live_path: crate::live::LIVE_PATH.to_owned(),
			transport: self.transport,
			..ClientConfig::default()
		}
	}

	fn cached_remote(
		&self,
		origin: String,
		token: Option<String>,
	) -> Arc<super::protocol::Remote<H>> {
		let key = (origin.clone(), token.clone());
		if let Some(remote) = self
			.remotes
			.read()
			.unwrap_or_else(PoisonError::into_inner)
			.get(&key)
		{
			return Arc::clone(remote);
		}

		let mut remotes = self.remotes.write().unwrap_or_else(PoisonError::into_inner);
		if remotes.len() >= MAX_CACHED_REMOTES && !remotes.contains_key(&key) {
			remotes.clear();
		}
		Arc::clone(remotes.entry(key).or_insert_with(|| {
			let credentials = token.map(|tok| {
				Arc::new(Bearer(format!("Bearer {tok}"))) as Arc<dyn super::Credentials>
			});
			Arc::new(super::protocol::Remote::new(
				self.service_config(origin, credentials),
				self.protocol,
				self.http.clone(),
			))
		}))
	}

	fn dispatch<T, F>(&self, name: &'static str, send: F) -> BoxFuture<'static, Result<T, FnError>>
	where
		T: Send + 'static,
		F: FnOnce(&super::protocol::Remote<H>) -> BoxFuture<'static, Result<T, FnError>>
			+ Send
			+ 'static,
	{
		let (origin, token) = match self.resolve_target(name) {
			Ok(target) => target,
			Err(error) => return Box::pin(std::future::ready(Err(error))),
		};

		#[cfg(any(feature = "postgres", feature = "sqlite"))]
		if !self.as_app && crate::service::forwards_identity(self.service, &*self.lookup) {
			// The request being rendered, read before the first await, while
			// its context is current. Forwarded per-user calls use an isolated
			// `Remote` so one user's `ETag` cache can never leak to another.
			let parts = leptoskit_reactive::use_context::<http::request::Parts>();
			let (service, lookup, http, protocol, transport) = (
				self.service,
				Arc::clone(&self.lookup),
				self.http.clone(),
				self.protocol,
				self.transport,
			);
			return Box::pin(async move {
				let credentials = match parts {
					Some(parts) => forwarded(service, &parts, &*lookup).await,
					None => None,
				};

				let config = ClientConfig {
					origin: Some(origin),
					credentials,
					rpc_path: crate::RPC_ROUTE_PREFIX.to_owned(),
					live_path: crate::live::LIVE_PATH.to_owned(),
					transport,
					..ClientConfig::default()
				};
				let remote = super::protocol::Remote::new(config, protocol, http);
				send(&remote).await
			});
		}

		let remote = self.cached_remote(origin, token);
		send(remote.as_ref())
	}
}

#[cfg(any(test, all(feature = "services", not(target_arch = "wasm32"))))]
impl<H: super::protocol::Http + Clone> Api for FromEnvironment<H> {
	/// Anonymous, signed as the app, or, while the server renders a page for
	/// someone and the app forwards identity to the service, signed with
	/// that person's token for it.
	fn call(
		&self,
		name: &'static str,
		arguments: Value,
		key: Key,
	) -> BoxFuture<'static, Result<Value, FnError>> {
		self.dispatch(name, move |remote| remote.call(name, arguments, key))
	}

	fn call_query(
		&self,
		name: &'static str,
		arguments: Value,
	) -> BoxFuture<'static, Result<Value, FnError>> {
		self.dispatch(name, move |remote| remote.call_query(name, arguments))
	}

	fn transport(&self) -> crate::wire::Transport {
		self.transport
	}

	fn call_wire(
		&self,
		name: &'static str,
		arguments: bytes::Bytes,
		key: Key,
	) -> BoxFuture<'static, Result<bytes::Bytes, FnError>> {
		self.dispatch(name, move |remote| remote.call_wire(name, arguments, key))
	}

	fn call_wire_query(
		&self,
		name: &'static str,
		arguments: bytes::Bytes,
	) -> BoxFuture<'static, Result<bytes::Bytes, FnError>> {
		self.dispatch(name, move |remote| remote.call_wire_query(name, arguments))
	}
}

/// While the server renders a page: the token for `service` that names the
/// person `parts` is from, as the installed server identifies them, or
/// `None` to call anonymously, as that person's browser would when nobody is
/// signed in.
#[cfg(any(feature = "postgres", feature = "sqlite"))]
async fn forwarded(
	service: &str,
	parts: &http::request::Parts,
	lookup: &Lookup,
) -> Option<Arc<dyn super::Credentials>> {
	let server = crate::server::installed()?;
	let identity = server.identify_request(parts).await.ok()?;
	let minted = crate::server::service_identity_token_with(
		service,
		&identity,
		std::time::SystemTime::now(),
		lookup,
	)
	.ok()??;
	Some(Arc::new(Bearer(format!("Bearer {}", minted.token))))
}

/// A fixed `Authorization` header: a service's token.
#[cfg_attr(
	not(all(feature = "services", not(target_arch = "wasm32"))),
	allow(
		dead_code,
		reason = "only a server reaches services by their environment"
	)
)]
struct Bearer(String);

impl super::Credentials for Bearer {
	fn authorization(&self) -> BoxFuture<'_, Result<Option<String>, FnError>> {
		Box::pin(std::future::ready(Ok(Some(self.0.clone()))))
	}
}

#[cfg(test)]
mod tests {
	use std::collections::VecDeque;

	use serde_json::json;

	use super::super::protocol::Http;
	use super::super::protocol::HttpMethod;
	use super::super::protocol::HttpRequest;
	use super::super::protocol::HttpResponse;
	use super::*;

	#[derive(Clone, Default)]
	struct ServiceScript {
		answers: Arc<Mutex<VecDeque<HttpResponse>>>,
		sent: Arc<Mutex<Vec<HttpRequest>>>,
	}

	impl ServiceScript {
		fn answer(self, status: u16, body: &str, etag: Option<&str>) -> Self {
			self.answers.lock().unwrap().push_back(HttpResponse {
				status,
				body: bytes::Bytes::copy_from_slice(body.as_bytes()),
				etag: etag.map(str::to_owned),
			});
			self
		}

		fn sent(&self) -> Vec<HttpRequest> {
			self.sent.lock().unwrap().clone()
		}
	}

	impl Http for ServiceScript {
		fn send(&self, request: HttpRequest) -> BoxFuture<'static, Result<HttpResponse, FnError>> {
			self.sent.lock().unwrap().push(request);
			let response = self
				.answers
				.lock()
				.unwrap()
				.pop_front()
				.expect("a scripted service response");
			Box::pin(std::future::ready(Ok(response)))
		}
	}

	#[tokio::test]
	async fn from_environment_call_query_reuses_etag_304_and_supports_wire() {
		let lookup = |name: &str| match name {
			"LEPTOSKIT_SERVICE_CATALOG_URL" => Some("http://127.0.0.1:4100/".to_owned()),
			"LEPTOSKIT_SERVICE_CATALOG_TOKEN" => Some("app-secret".to_owned()),
			_ => None,
		};

		// Anonymous service queries persist their ETag cache across calls.
		let script = ServiceScript::default()
			.answer(200, r#"["book"]"#, Some("W/\"cat-1\""))
			.answer(304, "", Some("W/\"cat-1\""));
		let client = FromEnvironment::new("catalog", NonZeroU32::MIN, script.clone(), lookup);
		assert_eq!(client.transport(), crate::wire::Transport::Json);

		assert_eq!(
			client
				.call_query("items", json!({ "limit": 5 }))
				.await
				.unwrap(),
			json!(["book"])
		);
		assert_eq!(
			client
				.call_query("items", json!({ "limit": 5 }))
				.await
				.unwrap(),
			json!(["book"])
		);
		let sent = script.sent();
		assert_eq!(sent.len(), 2);
		assert_eq!(sent[0].method, HttpMethod::Get);
		assert!(
			sent[0]
				.url
				.starts_with("http://127.0.0.1:4100/_leptoskit/services/catalog/rpc/items?input=")
		);
		assert_eq!(sent[0].if_none_match, None);
		assert_eq!(sent[1].method, HttpMethod::Get);
		assert_eq!(sent[1].if_none_match.as_deref(), Some("W/\"cat-1\""));
		assert_eq!(sent[1].authorization, None);

		// App-signed service queries also reuse their Remote cache and support LKW wire.
		let wire_script = ServiceScript::default()
			.answer(200, "wire-body", Some("W/\"w-1\""))
			.answer(304, "", Some("W/\"w-1\""))
			.answer(200, "wire-post", None);
		let as_app_wire =
			FromEnvironment::new("catalog", NonZeroU32::MIN, wire_script.clone(), lookup)
				.with_transport(crate::wire::Transport::WIRE)
				.signed_as_app();
		assert_eq!(as_app_wire.transport(), crate::wire::Transport::WIRE);

		assert_eq!(
			as_app_wire
				.call_wire_query("items", bytes::Bytes::new())
				.await
				.unwrap(),
			bytes::Bytes::from_static(b"wire-body")
		);
		assert_eq!(
			as_app_wire
				.call_wire_query("items", bytes::Bytes::new())
				.await
				.unwrap(),
			bytes::Bytes::from_static(b"wire-body")
		);
		assert_eq!(
			as_app_wire
				.call_wire("write", bytes::Bytes::from_static(b"raw"), Key::None)
				.await
				.unwrap(),
			bytes::Bytes::from_static(b"wire-post")
		);

		let sent = wire_script.sent();
		assert_eq!(sent.len(), 3);
		assert_eq!(sent[0].method, HttpMethod::Get);
		assert_eq!(
			sent[0].url,
			"http://127.0.0.1:4100/_leptoskit/services/catalog/rpc/items"
		);
		assert_eq!(sent[0].authorization.as_deref(), Some("Bearer app-secret"));
		assert_eq!(sent[1].if_none_match.as_deref(), Some("W/\"w-1\""));
		assert_eq!(sent[2].method, HttpMethod::Post);
		assert_eq!(sent[2].content_type, crate::WIRE_CONTENT_TYPE);
	}
}
