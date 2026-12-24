//! The client every remote platform shares: `POST /rpc/<name>` over
//! whatever sends HTTP there, signed by whatever keeps this device's
//! credentials.

#![allow(
	dead_code,
	reason = "each platform's build uses its own part of this, and the tests all of it"
)]

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use leptoskit_query::BoxFuture;
use serde_json::Value;

use super::Api;
use super::ClientConfig;
use super::Key;
use crate::FnError;

/// A request to an operation's route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HttpRequest {
	/// The origin and path, or the path alone for the page's own origin.
	pub url: String,
	/// `Bearer …`, for a native app.
	pub authorization: Option<String>,
	/// A mutation's idempotency key.
	pub idempotency_key: Option<String>,
	/// Only later generations need an explicit request header.
	protocol: Option<Arc<str>>,
	/// `Accept` header value.
	pub accept: &'static str,
	/// `Content-Type` header value.
	pub content_type: &'static str,
	/// The encoded arguments (UTF-8 JSON or LKW v1 binary frame).
	pub body: bytes::Bytes,
}

impl HttpRequest {
	/// The headers every sender puts on the request.
	pub(crate) fn headers(&self) -> Vec<(&'static str, &str)> {
		let mut headers = vec![("accept", self.accept), ("content-type", self.content_type)];

		if let Some(protocol) = &self.protocol {
			headers.push((crate::protocol::REQUEST, protocol));
		}

		if let Some(authorization) = &self.authorization {
			headers.push(("authorization", authorization));
		}

		if let Some(key) = &self.idempotency_key {
			headers.push(("idempotency-key", key));
		}

		headers
	}
}

/// What came back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HttpResponse {
	pub status: u16,
	pub body: bytes::Bytes,
}

/// Sends requests: `fetch` in the browser, the HTTP plugin in a native app.
pub(crate) trait Http: Send + Sync + 'static {
	/// Sends `request` as a `POST`.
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

	/// Sends one signed request. Only headerless v1 renews refused credentials
	/// and sends the call again.
	async fn send(
		&self,
		url: &str,
		accept: &'static str,
		content_type: &'static str,
		body: &bytes::Bytes,
		idempotency_key: Option<&String>,
	) -> Result<HttpResponse, FnError> {
		let request = |authorization| HttpRequest {
			url: url.to_owned(),
			authorization,
			idempotency_key: idempotency_key.cloned(),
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
