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

/// The client over the routes, for one platform's HTTP.
pub(crate) struct Remote<H> {
	inner: Arc<Inner<H>>,
}

struct Inner<H> {
	origin: String,
	/// Where the operations mount, such as `/rpc`: the configuration's
	/// `[rpc].path`.
	path: String,
	http: H,
	credentials: Option<Arc<dyn Credentials>>,
	transport: crate::wire::Transport,
	protocol: Option<Arc<str>>,
	etag_cache: Mutex<EtagCache>,
}

impl<H: Http> Remote<H> {
	pub(crate) fn new(config: ClientConfig, protocol: NonZeroU32, http: H) -> Self {
		Self {
			inner: Arc::new(Inner {
				origin: config
					.origin
					.unwrap_or_default()
					.trim_end_matches('/')
					.to_owned(),
				path: config.rpc_path,
				http,
				credentials: config.credentials,
				transport: config.transport,
				protocol: (protocol.get() > 1).then(|| Arc::from(protocol.to_string())),
				etag_cache: Mutex::new(EtagCache::default()),
			}),
		}
	}
}

impl<H: Http> Inner<H> {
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
	/// `ETag` cache, handling `304 Not Modified` and credential refresh.
	async fn send_get_cached(
		&self,
		url: &str,
		accept: &'static str,
	) -> Result<HttpResponse, FnError> {
		let mut authorization = self.authorization().await?;
		let mut auth_gen = AUTH_GENERATION.load(Ordering::SeqCst);
		let mut cache_key = CacheKey {
			url: url.to_owned(),
			accept,
			auth_gen,
			auth_hash: auth_hash(authorization.as_deref()),
		};
		let mut cached = self
			.etag_cache
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.get(&cache_key);

		let make_request = |auth: Option<String>, if_none_match: Option<String>| HttpRequest {
			method: HttpMethod::Get,
			url: url.to_owned(),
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
				auth_gen = AUTH_GENERATION.load(Ordering::SeqCst);
				cache_key = CacheKey {
					url: url.to_owned(),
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
		let url = format!("{}{}/{}", self.origin, self.path, name);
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

	async fn call(
		&self,
		name: &'static str,
		arguments: Value,
		idempotency_key: Option<String>,
	) -> Result<Value, FnError> {
		let body = bytes::Bytes::from(arguments.to_string().into_bytes());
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

	async fn call_query(&self, name: &'static str, arguments: Value) -> Result<Value, FnError> {
		let base = format!("{}{}/{}", self.origin, self.path, name);
		let url = if arguments.as_object().is_some_and(serde_json::Map::is_empty) {
			base
		} else {
			let json = arguments.to_string();
			let encoded = percent_encoding::utf8_percent_encode(&json, QUERY_ENCODE_SET);
			format!("{base}?input={encoded}")
		};

		if url.len() > MAX_GET_URL_BYTES {
			return self.call(name, arguments, None).await;
		}

		let response = self.send_get_cached(&url, crate::JSON_CONTENT_TYPE).await?;
		if response.status == 405 {
			// Older POST-only server: fall back transparently without failing.
			return self.call(name, arguments, None).await;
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
		&self,
		name: &'static str,
		arguments: bytes::Bytes,
	) -> Result<bytes::Bytes, FnError> {
		let base = format!("{}{}/{}", self.origin, self.path, name);
		let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&arguments);
		let url = format!("{base}?w={encoded}");

		if url.len() > MAX_GET_URL_BYTES {
			return self.call_wire(name, arguments, None).await;
		}

		let response = self
			.send_get_cached(&url, self.transport.accept_header())
			.await?;
		if response.status == 405 {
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
