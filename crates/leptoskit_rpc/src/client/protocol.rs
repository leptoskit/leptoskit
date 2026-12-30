//! The client every remote platform shares: `POST /rpc/<name>` over
//! whatever sends HTTP there, signed by whatever keeps this device's
//! credentials.

#![allow(
	dead_code,
	reason = "each platform's build uses its own part of this, and the tests all of it"
)]

use std::collections::HashMap;
use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::RwLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use base64::Engine as _;
use leptoskit_query::BoxFuture;
use percent_encoding::AsciiSet;
use percent_encoding::NON_ALPHANUMERIC;
use serde_json::Value;

use super::Api;
use super::ClientConfig;
use super::Key;
use crate::FnError;

/// Maximum `GET` URL length before transparently falling back to `POST`
/// (stays comfortably under proxy limits and `leptoskit_plugin_http::protocol::MAX_URL`).
const MAX_GET_URL_BYTES: usize = 2048;

/// Maximum entries retained in a client's in-memory `ETag` response cache.
const MAX_ETAG_ENTRIES: usize = 256;

/// Maximum aggregate body bytes retained in a client's in-memory `ETag` cache (4 MiB).
const MAX_ETAG_CACHE_BYTES: usize = 4 * 1024 * 1024;

/// Characters escaped when encoding JSON arguments into `?input=...`.
const QUERY_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
	.remove(b'-')
	.remove(b'_')
	.remove(b'.')
	.remove(b'~');

/// Process-wide generation bumped on `reauthenticate()` so cookie-authenticated
/// `ETag` entries are never reused across sign-in or sign-out transitions.
static AUTH_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Invalidates cached conditional-`GET` responses across all clients after an
/// authentication state change.
pub(crate) fn invalidate_http_cache() {
	AUTH_GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// HTTP verb for an RPC call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HttpMethod {
	Get,
	Post,
}

impl HttpMethod {
	pub(crate) const fn as_str(self) -> &'static str {
		match self {
			Self::Get => "GET",
			Self::Post => "POST",
		}
	}
}

/// A request to an operation's route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HttpRequest {
	/// `GET` for cacheable queries, `POST` for mutations, actions, and oversized queries.
	pub method: HttpMethod,
	/// The origin and path (plus query string on `GET`), or path alone for same-origin.
	pub url: String,
	/// `Bearer …`, for a native app.
	pub authorization: Option<String>,
	/// A mutation's idempotency key.
	pub idempotency_key: Option<String>,
	/// `If-None-Match` validator for conditional `GET` queries.
	pub if_none_match: Option<String>,
	/// Only later generations need an explicit request header.
	protocol: Option<Arc<str>>,
	/// `Accept` header value.
	pub accept: &'static str,
	/// `Content-Type` header value (sent on `POST` only).
	pub content_type: &'static str,
	/// The encoded arguments (UTF-8 JSON or LKW v1 binary frame; empty on `GET`).
	pub body: bytes::Bytes,
}

impl HttpRequest {
	/// The headers every sender puts on the request.
	pub(crate) fn headers(&self) -> Vec<(&'static str, &str)> {
		let mut headers = vec![("accept", self.accept)];

		if self.method == HttpMethod::Post {
			headers.push(("content-type", self.content_type));
		}

		if let Some(protocol) = &self.protocol {
			headers.push((crate::protocol::REQUEST, protocol));
		}

		if let Some(authorization) = &self.authorization {
			headers.push(("authorization", authorization));
		}

		if let Some(key) = &self.idempotency_key {
			headers.push(("idempotency-key", key));
		}

		if let Some(etag) = &self.if_none_match {
			headers.push(("if-none-match", etag));
		}

		headers
	}
}

/// What came back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HttpResponse {
	pub status: u16,
	pub body: bytes::Bytes,
	pub etag: Option<String>,
}

/// Sends requests: `fetch` in the browser, the HTTP plugin in a native app.
pub(crate) trait Http: Send + Sync + 'static {
	/// Sends `request` using `request.method`.
	fn send(&self, request: HttpRequest) -> BoxFuture<'static, Result<HttpResponse, FnError>>;
}

/// Signs requests with this device's credentials, such as a native app's
/// bearer token. `leptoskit_auth` implements it for its client.
pub trait Credentials: Send + Sync + 'static {
	/// The `Authorization` header for the next request, if any. Renew first
	/// when what it holds is about to run out.
	///
	/// # Errors
	///
	/// When the credentials can't be read, such as a secure store that
	/// refuses.
	fn authorization(&self) -> BoxFuture<'_, Result<Option<String>, FnError>>;

	/// After the server answered `401` to a request signed with `sent`:
	/// renew, and say whether the request is worth sending again.
	///
	/// # Errors
	///
	/// As [`authorization`](Self::authorization).
	fn refused(&self, sent: Option<String>) -> BoxFuture<'_, Result<bool, FnError>> {
		let _ = sent;
		Box::pin(std::future::ready(Ok(false)))
	}
}

/// How many times a mutation with an idempotency key is sent when the
/// network drops it, in all.
const KEYED_ATTEMPTS: u32 = 3;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
	url: String,
	accept: &'static str,
	auth_gen: u64,
	auth_hash: u64,
}

#[derive(Clone)]
struct CachedEntry {
	etag: String,
	body: bytes::Bytes,
}

#[derive(Default)]
struct EtagCache {
	entries: HashMap<CacheKey, CachedEntry>,
	order: VecDeque<CacheKey>,
	total_bytes: usize,
}

impl EtagCache {
	fn get(&mut self, key: &CacheKey) -> Option<CachedEntry> {
		let entry = self.entries.get(key)?.clone();
		if let Some(pos) = self.order.iter().position(|existing| existing == key) {
			self.order.remove(pos);
			self.order.push_back(key.clone());
		}
		Some(entry)
	}

	fn insert(&mut self, key: CacheKey, etag: String, body: bytes::Bytes) {
		let size = body.len();
		if size > MAX_ETAG_CACHE_BYTES / 4 {
			return;
		}

		if let Some(previous) = self.entries.remove(&key) {
			self.total_bytes = self.total_bytes.saturating_sub(previous.body.len());
			if let Some(pos) = self.order.iter().position(|existing| existing == &key) {
				self.order.remove(pos);
			}
		}

		while self.entries.len() >= MAX_ETAG_ENTRIES
			|| self.total_bytes.saturating_add(size) > MAX_ETAG_CACHE_BYTES
		{
			let Some(oldest) = self.order.pop_front() else {
				break;
			};
			if let Some(removed) = self.entries.remove(&oldest) {
				self.total_bytes = self.total_bytes.saturating_sub(removed.body.len());
			}
		}

		self.total_bytes = self.total_bytes.saturating_add(size);
		self.order.push_back(key.clone());
		self.entries.insert(key, CachedEntry { etag, body });
	}
}

/// Deterministic 64-bit FNV-1a hash of an optional `Authorization` header so
/// cached responses are isolated per bearer token without storing raw tokens.
fn auth_hash(header: Option<&str>) -> u64 {
	let Some(header) = header else {
		return 0;
	};
	let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
	for byte in header.as_bytes() {
		hash ^= u64::from(*byte);
		hash = hash.wrapping_mul(0x0100_0000_01b3);
	}
	hash
}

/// Shared future for single-flight deduplication of concurrent identical `GET`
/// requests on both native and `wasm32`.
type InFlightFuture = futures::future::Shared<BoxFuture<'static, Result<HttpResponse, FnError>>>;

struct InFlightEntry {
	id: u64,
	future: InFlightFuture,
}

/// Ensures an entry is removed from [`Inner::in_flight`] both on normal
/// completion and when every waiter cancels before the request settles.
struct InFlightGuard<H> {
	inner: Arc<Inner<H>>,
	key: CacheKey,
	id: u64,
}

impl<H> Drop for InFlightGuard<H> {
	fn drop(&mut self) {
		let mut in_flight = self
			.inner
			.in_flight
			.lock()
			.unwrap_or_else(PoisonError::into_inner);
		if in_flight
			.get(&self.key)
			.is_some_and(|entry| entry.id == self.id)
		{
			in_flight.remove(&self.key);
		}
	}
}

/// The client over the routes, for one platform's HTTP.
pub(crate) struct Remote<H> {
	inner: Arc<Inner<H>>,
}

struct Inner<H> {
	origin: String,
	/// Optional dynamic origin updated by `MultiRouteTransport` on failover and
	/// make-before-break upgrades so HTTP calls stay on the active route.
	active_origin: Option<Arc<RwLock<Option<String>>>>,
	/// Where the operations mount, such as `/rpc`: the configuration's
	/// `[rpc].path`.
	path: String,
	http: H,
	credentials: Option<Arc<dyn Credentials>>,
	transport: crate::wire::Transport,
	protocol: Option<Arc<str>>,
	etag_cache: Mutex<EtagCache>,
	/// Set once this remote observes HTTP `405` on a `GET` query so subsequent
	/// queries skip the extra round-trip against legacy POST-only origins.
	post_only: AtomicBool,
	/// Active in-flight `GET` requests keyed by `(url, accept, auth_gen, auth_hash)`.
	in_flight: Mutex<HashMap<CacheKey, InFlightEntry>>,
	next_in_flight_id: AtomicU64,
}

impl<H: Http> Remote<H> {
	pub(crate) fn new(config: ClientConfig, protocol: NonZeroU32, http: H) -> Self {
		Self::with_active_origin(config, protocol, http, None)
	}

	pub(crate) fn with_active_origin(
		config: ClientConfig,
		protocol: NonZeroU32,
		http: H,
		active_origin: Option<Arc<RwLock<Option<String>>>>,
	) -> Self {
		Self {
			inner: Arc::new(Inner {
				origin: config
					.origin
					.unwrap_or_default()
					.trim_end_matches('/')
					.to_owned(),
				active_origin,
				path: config.rpc_path,
				http,
				credentials: config.credentials,
				transport: config.transport,
				protocol: (protocol.get() > 1).then(|| Arc::from(protocol.to_string())),
				etag_cache: Mutex::new(EtagCache::default()),
				post_only: AtomicBool::new(false),
				in_flight: Mutex::new(HashMap::new()),
				next_in_flight_id: AtomicU64::new(1),
			}),
		}
	}
}

impl<H: Http> Inner<H> {
	fn current_origin(&self) -> String {
		if let Some(slot) = &self.active_origin
			&& let Some(origin) = slot
				.read()
				.unwrap_or_else(PoisonError::into_inner)
				.as_deref()
		{
			return origin.trim_end_matches('/').to_owned();
		}
		self.origin.clone()
	}

	fn endpoint_url(&self, name: &'static str) -> String {
		format!("{}{}/{}", self.current_origin(), self.path, name)
	}

	async fn authorization(&self) -> Result<Option<String>, FnError> {
		match &self.credentials {
			Some(credentials) => credentials.authorization().await,
			None => Ok(None),
		}
	}

	/// Sends one signed `POST` request. Only headerless v1 renews refused
	/// credentials and sends the call again.
	async fn send(
		&self,
		url: &str,
		accept: &'static str,
		content_type: &'static str,
		body: &bytes::Bytes,
		idempotency_key: Option<&String>,
	) -> Result<HttpResponse, FnError> {
		let request = |authorization| HttpRequest {
			method: HttpMethod::Post,
			url: url.to_owned(),
			authorization,
			idempotency_key: idempotency_key.cloned(),
			if_none_match: None,
			protocol: self.protocol.clone(),
			accept,
			content_type,
			body: body.clone(),
		};
		let authorization = self.authorization().await?;
		let response = self.http.send(request(authorization.clone())).await?;

		if response.status != 401 || self.protocol.is_some() {
			return Ok(response);
		}

		let renewed = match &self.credentials {
			Some(credentials) => credentials.refused(authorization).await?,
			None => false,
		};

		if !renewed {
			return Ok(response);
		}

		let authorization = self.authorization().await?;
		self.http.send(request(authorization)).await
	}

	/// Sends one conditional `GET` request backed by the client's bounded
	/// `ETag` cache, deduplicating concurrent identical in-flight `GET`s so
	/// callers share a single network round-trip.
	async fn send_get_cached(
		self: &Arc<Self>,
		url: &str,
		accept: &'static str,
	) -> Result<HttpResponse, FnError> {
		let authorization = self.authorization().await?;
		let auth_gen = AUTH_GENERATION.load(Ordering::SeqCst);
		let cache_key = CacheKey {
			url: url.to_owned(),
			accept,
			auth_gen,
			auth_hash: auth_hash(authorization.as_deref()),
		};

		let shared = {
			let mut in_flight = self
				.in_flight
				.lock()
				.unwrap_or_else(PoisonError::into_inner);
			if let Some(existing) = in_flight.get(&cache_key) {
				existing.future.clone()
			} else {
				let id = self.next_in_flight_id.fetch_add(1, Ordering::Relaxed);
				let inner = Arc::clone(self);
				let key_for_guard = cache_key.clone();
				let key_for_exec = cache_key.clone();
				let url = url.to_owned();
				let work: BoxFuture<'static, Result<HttpResponse, FnError>> =
					Box::pin(async move {
						let guard = InFlightGuard {
							inner: Arc::clone(&inner),
							key: key_for_guard,
							id,
						};
						let result = inner
							.execute_get_cached(url, accept, authorization, key_for_exec)
							.await;
						drop(guard);
						result
					});
				let future = futures::FutureExt::shared(work);
				in_flight.insert(
					cache_key,
					InFlightEntry {
						id,
						future: future.clone(),
					},
				);
				future
			}
		};

		shared.await
	}

	/// Executes the underlying conditional `GET` request, handling `401`
	/// credential refresh, `304 Not Modified` cache hits, and `ETag` updates.
	async fn execute_get_cached(
		&self,
		url: String,
		accept: &'static str,
		mut authorization: Option<String>,
		mut cache_key: CacheKey,
	) -> Result<HttpResponse, FnError> {
		let mut cached = self
			.etag_cache
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.get(&cache_key);

		let make_request = |auth: Option<String>, if_none_match: Option<String>| HttpRequest {
			method: HttpMethod::Get,
			url: url.clone(),
			authorization: auth,
			idempotency_key: None,
			if_none_match,
			protocol: self.protocol.clone(),
			accept,
			content_type: "",
			body: bytes::Bytes::new(),
		};

		let mut response = self
			.http
			.send(make_request(
				authorization.clone(),
				cached.as_ref().map(|entry| entry.etag.clone()),
			))
			.await?;

		if response.status == 401 && self.protocol.is_none() {
			let renewed = match &self.credentials {
				Some(credentials) => credentials.refused(authorization.clone()).await?,
				None => false,
			};
			if renewed {
				authorization = self.authorization().await?;
				let auth_gen = AUTH_GENERATION.load(Ordering::SeqCst);
				cache_key = CacheKey {
					url: url.clone(),
					accept,
					auth_gen,
					auth_hash: auth_hash(authorization.as_deref()),
				};
				cached = self
					.etag_cache
					.lock()
					.unwrap_or_else(PoisonError::into_inner)
					.get(&cache_key);
				response = self
					.http
					.send(make_request(
						authorization.clone(),
						cached.as_ref().map(|entry| entry.etag.clone()),
					))
					.await?;
			}
		}

		if response.status == 304 {
			if let Some(entry) = cached {
				let etag = response.etag.unwrap_or(entry.etag);
				self.etag_cache
					.lock()
					.unwrap_or_else(PoisonError::into_inner)
					.insert(cache_key, etag.clone(), entry.body.clone());
				return Ok(HttpResponse {
					status: 200,
					body: entry.body,
					etag: Some(etag),
				});
			}

			// Server answered 304 without a local body; refetch unconditionally once.
			response = self.http.send(make_request(authorization, None)).await?;
		}

		if (200..300).contains(&response.status)
			&& let Some(etag) = response.etag.clone()
		{
			self.etag_cache
				.lock()
				.unwrap_or_else(PoisonError::into_inner)
				.insert(cache_key, etag, response.body.clone());
		}

		Ok(response)
	}

	async fn send_with_retries(
		&self,
		name: &'static str,
		accept: &'static str,
		content_type: &'static str,
		body: bytes::Bytes,
		idempotency_key: Option<String>,
	) -> Result<HttpResponse, FnError> {
		let url = self.endpoint_url(name);
		// Keep v1's receipt-backed retries. Explicit generations are sent once,
		// even if the server drops the answer after committing a write.
		let attempts = if idempotency_key.is_some() && self.protocol.is_none() {
			KEYED_ATTEMPTS
		} else {
			1
		};

		let mut attempt = 0;

		loop {
			attempt += 1;

			match self
				.send(&url, accept, content_type, &body, idempotency_key.as_ref())
				.await
			{
				Err(error @ FnError::Network(_)) if attempt < attempts => {
					// A host with no usable timer cannot pace a retry. Report
					// the network failure instead of waiting forever: the
					// server may have run the mutation, but the app must be
					// able to show what happened and let the person try again.
					if leptoskit_query::try_sleep(Duration::from_millis(250 * u64::from(attempt)))
						.await
						.is_err()
					{
						break Err(error);
					}
				}

				outcome => break outcome,
			}
		}
	}

	async fn call_json_bytes(
		&self,
		name: &'static str,
		body: bytes::Bytes,
		idempotency_key: Option<String>,
	) -> Result<Value, FnError> {
		let response = self
			.send_with_retries(
				name,
				crate::JSON_CONTENT_TYPE,
				crate::JSON_CONTENT_TYPE,
				body,
				idempotency_key,
			)
			.await?;
		decode(&response)
	}

	async fn call(
		&self,
		name: &'static str,
		arguments: Value,
		idempotency_key: Option<String>,
	) -> Result<Value, FnError> {
		let body = bytes::Bytes::from(arguments.to_string().into_bytes());
		self.call_json_bytes(name, body, idempotency_key).await
	}

	async fn call_query(
		self: &Arc<Self>,
		name: &'static str,
		arguments: Value,
	) -> Result<Value, FnError> {
		if self.post_only.load(Ordering::Relaxed) {
			return self.call(name, arguments, None).await;
		}

		let base = self.endpoint_url(name);
		let (url, serialized) = if arguments.as_object().is_some_and(serde_json::Map::is_empty) {
			(base, None)
		} else {
			let json = arguments.to_string();
			let encoded = percent_encoding::utf8_percent_encode(&json, QUERY_ENCODE_SET);
			(format!("{base}?input={encoded}"), Some(json))
		};

		if url.len() > MAX_GET_URL_BYTES {
			let body = match serialized {
				Some(json) => bytes::Bytes::from(json.into_bytes()),
				None => bytes::Bytes::from_static(b"{}"),
			};
			return self.call_json_bytes(name, body, None).await;
		}

		let response = self.send_get_cached(&url, crate::JSON_CONTENT_TYPE).await?;
		if response.status == 405 {
			// Older POST-only server: remember and fall back transparently without failing.
			self.post_only.store(true, Ordering::Relaxed);
			let body = match serialized {
				Some(json) => bytes::Bytes::from(json.into_bytes()),
				None => bytes::Bytes::from_static(b"{}"),
			};
			return self.call_json_bytes(name, body, None).await;
		}

		decode(&response)
	}

	async fn call_wire(
		&self,
		name: &'static str,
		arguments: bytes::Bytes,
		idempotency_key: Option<String>,
	) -> Result<bytes::Bytes, FnError> {
		let response = self
			.send_with_retries(
				name,
				self.transport.accept_header(),
				self.transport.content_type(),
				arguments,
				idempotency_key,
			)
			.await?;
		check_status(&response)?;
		Ok(response.body)
	}

	async fn call_wire_query(
		self: &Arc<Self>,
		name: &'static str,
		arguments: bytes::Bytes,
	) -> Result<bytes::Bytes, FnError> {
		if self.post_only.load(Ordering::Relaxed) {
			return self.call_wire(name, arguments, None).await;
		}

		let base = self.endpoint_url(name);
		let url = if arguments.is_empty() {
			base
		} else {
			let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&arguments);
			format!("{base}?w={encoded}")
		};

		if url.len() > MAX_GET_URL_BYTES {
			return self.call_wire(name, arguments, None).await;
		}

		let response = self
			.send_get_cached(&url, self.transport.accept_header())
			.await?;
		if response.status == 405 {
			self.post_only.store(true, Ordering::Relaxed);
			return self.call_wire(name, arguments, None).await;
		}

		check_status(&response)?;
		Ok(response.body)
	}
}

impl<H: Http> Api for Remote<H> {
	fn call(
		&self,
		name: &'static str,
		arguments: Value,
		key: Key,
	) -> BoxFuture<'static, Result<Value, FnError>> {
		let inner = Arc::clone(&self.inner);
		Box::pin(async move { inner.call(name, arguments, key.resolve().await).await })
	}

	fn call_query(
		&self,
		name: &'static str,
		arguments: Value,
	) -> BoxFuture<'static, Result<Value, FnError>> {
		let inner = Arc::clone(&self.inner);
		Box::pin(async move { inner.call_query(name, arguments).await })
	}

	fn transport(&self) -> crate::wire::Transport {
		self.inner.transport
	}

	fn call_wire(
		&self,
		name: &'static str,
		arguments: bytes::Bytes,
		key: Key,
	) -> BoxFuture<'static, Result<bytes::Bytes, FnError>> {
		let inner = Arc::clone(&self.inner);
		Box::pin(async move { inner.call_wire(name, arguments, key.resolve().await).await })
	}

	fn call_wire_query(
		&self,
		name: &'static str,
		arguments: bytes::Bytes,
	) -> BoxFuture<'static, Result<bytes::Bytes, FnError>> {
		let inner = Arc::clone(&self.inner);
		Box::pin(async move { inner.call_wire_query(name, arguments).await })
	}
}

fn check_status(response: &HttpResponse) -> Result<(), FnError> {
	if (200..300).contains(&response.status) {
		return Ok(());
	}

	let text = String::from_utf8_lossy(&response.body);

	if text.trim().is_empty() {
		return Err(FnError::Other(format!(
			"the server answered HTTP {}",
			response.status
		)));
	}

	Err(FnError::from_wire(&text))
}

/// A successful answer's value, or the error the server sent instead, as
/// [`FnError::from_wire`] classifies it.
pub(crate) fn decode(response: &HttpResponse) -> Result<Value, FnError> {
	check_status(response)?;
	let text = String::from_utf8_lossy(&response.body);

	if text.trim().is_empty() {
		return Ok(Value::Null);
	}

	serde_json::from_str(&text)
		.map_err(|error| FnError::Decode(format!("the answer wasn't JSON: {error}")))
}

/// Where there's no way to reach the server.
pub(crate) struct Unreachable;

impl Http for Unreachable {
	fn send(&self, _request: HttpRequest) -> BoxFuture<'static, Result<HttpResponse, FnError>> {
		Box::pin(std::future::ready(Err(FnError::Other(
			"this build can't reach the server: turn on leptoskit_rpc's `web` feature for the \
			 browser, `guest` for a native app, or `server` with a database for server rendering"
				.to_owned(),
		))))
	}
}

#[cfg(test)]
mod tests {
	use std::collections::VecDeque;
	use std::sync::atomic::AtomicUsize;

	use serde_json::json;

	use super::*;

	type DelayedAnswer = (Duration, Result<HttpResponse, FnError>);

	#[derive(Clone, Default)]
	struct DelayedScript {
		answers: Arc<Mutex<VecDeque<DelayedAnswer>>>,
		sent: Arc<Mutex<Vec<HttpRequest>>>,
		calls: Arc<AtomicUsize>,
	}

	impl DelayedScript {
		fn push(self, delay: Duration, status: u16, body: &str, etag: Option<&str>) -> Self {
			self.answers.lock().unwrap().push_back((
				delay,
				Ok(HttpResponse {
					status,
					body: bytes::Bytes::copy_from_slice(body.as_bytes()),
					etag: etag.map(str::to_owned),
				}),
			));
			self
		}

		fn sent(&self) -> Vec<HttpRequest> {
			self.sent.lock().unwrap().clone()
		}
	}

	impl Http for DelayedScript {
		fn send(&self, request: HttpRequest) -> BoxFuture<'static, Result<HttpResponse, FnError>> {
			self.calls.fetch_add(1, Ordering::SeqCst);
			self.sent.lock().unwrap().push(request);
			let (delay, answer) = self
				.answers
				.lock()
				.unwrap()
				.pop_front()
				.expect("a scripted HTTP answer");
			Box::pin(async move {
				if !delay.is_zero() {
					tokio::time::sleep(delay).await;
				}
				answer
			})
		}
	}

	#[tokio::test]
	async fn post_only_origin_is_remembered_after_405_for_json_and_wire_queries() {
		let script = DelayedScript::default()
			.push(Duration::ZERO, 405, "", None)
			.push(Duration::ZERO, 200, "\"first\"", None)
			.push(Duration::ZERO, 200, "\"second\"", None)
			.push(Duration::ZERO, 200, "wire-ok", None);
		let client = Remote::new(
			ClientConfig::new().origin("https://legacy.example"),
			NonZeroU32::MIN,
			script.clone(),
		);

		assert_eq!(
			client.call_query("notes", json!({ "n": 1 })).await.unwrap(),
			json!("first")
		);
		assert_eq!(
			client.call_query("notes", json!({ "n": 2 })).await.unwrap(),
			json!("second")
		);
		assert_eq!(
			client
				.call_wire_query("notes", bytes::Bytes::from_static(b"abc"))
				.await
				.unwrap(),
			bytes::Bytes::from_static(b"wire-ok")
		);

		let sent = script.sent();
		assert_eq!(sent.len(), 4, "subsequent queries must skip GET after 405");
		assert_eq!(sent[0].method, HttpMethod::Get);
		assert_eq!(sent[1].method, HttpMethod::Post);
		assert_eq!(sent[1].body.as_ref(), br#"{"n":1}"#);
		assert_eq!(sent[2].method, HttpMethod::Post);
		assert_eq!(sent[2].body.as_ref(), br#"{"n":2}"#);
		assert_eq!(sent[3].method, HttpMethod::Post);

		// Wire 405 also marks the remote POST-only.
		let wire_script = DelayedScript::default()
			.push(Duration::ZERO, 405, "", None)
			.push(Duration::ZERO, 200, "w1", None)
			.push(Duration::ZERO, 200, "w2", None);
		let wire_client = Remote::new(
			ClientConfig::new()
				.origin("https://legacy-wire.example")
				.wire(),
			NonZeroU32::MIN,
			wire_script.clone(),
		);
		assert_eq!(
			wire_client
				.call_wire_query("items", bytes::Bytes::new())
				.await
				.unwrap(),
			bytes::Bytes::from_static(b"w1")
		);
		assert_eq!(
			wire_client
				.call_wire_query("items", bytes::Bytes::new())
				.await
				.unwrap(),
			bytes::Bytes::from_static(b"w2")
		);
		let sent = wire_script.sent();
		assert_eq!(sent.len(), 3);
		assert_eq!(sent[0].method, HttpMethod::Get);
		assert_eq!(sent[0].url, "https://legacy-wire.example/rpc/items");
		assert_eq!(sent[1].method, HttpMethod::Post);
		assert_eq!(sent[2].method, HttpMethod::Post);
	}

	#[tokio::test(start_paused = true)]
	async fn concurrent_identical_get_queries_share_one_in_flight_request() {
		let script = DelayedScript::default()
			.push(
				Duration::from_millis(50),
				200,
				r#"["alpha","beta"]"#,
				Some("W/\"v1\""),
			)
			.push(Duration::ZERO, 304, "", Some("W/\"v1\""));
		let client = Remote::new(
			ClientConfig::new().origin("https://api.example"),
			NonZeroU32::MIN,
			script.clone(),
		);

		let (r1, r2, r3, r4, r5) = tokio::join!(
			client.call_query("feed", json!({ "limit": 20 })),
			client.call_query("feed", json!({ "limit": 20 })),
			client.call_query("feed", json!({ "limit": 20 })),
			client.call_query("feed", json!({ "limit": 20 })),
			client.call_query("feed", json!({ "limit": 20 })),
		);
		let expected = json!(["alpha", "beta"]);
		for result in [r1, r2, r3, r4, r5] {
			assert_eq!(result.unwrap(), expected);
		}
		assert_eq!(
			script.calls.load(Ordering::SeqCst),
			1,
			"five concurrent identical GET queries must fire one HTTP request"
		);

		// Once settled, the next sequential call revalidates with If-None-Match.
		let next = client
			.call_query("feed", json!({ "limit": 20 }))
			.await
			.unwrap();
		assert_eq!(next, expected);
		let sent = script.sent();
		assert_eq!(sent.len(), 2);
		assert_eq!(sent[1].if_none_match.as_deref(), Some("W/\"v1\""));
	}

	#[tokio::test]
	async fn wire_query_omits_query_param_when_arguments_empty() {
		let script = DelayedScript::default()
			.push(Duration::ZERO, 200, "empty", None)
			.push(Duration::ZERO, 200, "nonempty", None);
		let client = Remote::new(
			ClientConfig::new().origin("https://wire.example").wire(),
			NonZeroU32::MIN,
			script.clone(),
		);

		client
			.call_wire_query("ping", bytes::Bytes::new())
			.await
			.unwrap();
		client
			.call_wire_query("ping", bytes::Bytes::from_static(b"\x01\x02"))
			.await
			.unwrap();

		let sent = script.sent();
		assert_eq!(sent[0].url, "https://wire.example/rpc/ping");
		assert_eq!(sent[1].url, "https://wire.example/rpc/ping?w=AQI");
	}

	#[tokio::test]
	async fn dynamic_active_origin_updates_http_requests_across_failover() {
		let script = DelayedScript::default()
			.push(Duration::ZERO, 200, "1", None)
			.push(Duration::ZERO, 200, "2", None);
		let active_origin = Arc::new(RwLock::new(Some("https://lan.local:4242/".to_owned())));
		let client = Remote::with_active_origin(
			ClientConfig::new().origin("https://fallback.example"),
			NonZeroU32::MIN,
			script.clone(),
			Some(Arc::clone(&active_origin)),
		);

		assert_eq!(
			client.call_query("count", json!({})).await.unwrap(),
			json!(1)
		);
		*active_origin.write().unwrap() = Some("https://public.example".to_owned());
		assert_eq!(
			client.call("bump", json!({}), Key::None).await.unwrap(),
			json!(2)
		);

		let sent = script.sent();
		assert_eq!(sent[0].url, "https://lan.local:4242/rpc/count");
		assert_eq!(sent[1].url, "https://public.example/rpc/bump");
	}
}
