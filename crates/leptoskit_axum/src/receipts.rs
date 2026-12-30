//! Axum middleware attaching RFC 9530 (`Content-Digest`) and RFC 9421
//! (Ed25519 HTTP Message Signatures) receipts to HTTP responses.
//!
//! Each signed response commits to:
//! - `@status`,
//! - `content-digest` (exact SHA-256 of the response body),
//! - `x-leptoskit-release` (the server's declared release identifier), and
//! - `x-leptoskit-request-digest` (SHA-256 binding the HTTP method, path+query,
//!   request body, and optional client `X-Leptoskit-Nonce`).
//!
//! Fails closed: if either body exceeds the configured limit or signing fails,
//! the middleware returns an explicit `500` error instead of serving an
//! unsigned response.

use std::sync::Arc;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use axum::body::Body;
use axum::body::to_bytes;
use axum::extract::Request;
use axum::extract::State;
use axum::http::HeaderName;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::IntoResponse;
use axum::response::Response;
use leptoskit_codepush::ed25519_dalek::SigningKey;
use leptoskit_codepush::verify::ReceiptRequestContext;
use leptoskit_codepush::verify::ReceiptSignInput;
use leptoskit_codepush::verify::receipts::HEADER_CONTENT_DIGEST;
use leptoskit_codepush::verify::receipts::HEADER_NONCE;
use leptoskit_codepush::verify::receipts::HEADER_RELEASE;
use leptoskit_codepush::verify::receipts::HEADER_REQUEST_DIGEST;
use leptoskit_codepush::verify::receipts::HEADER_SIGNATURE;
use leptoskit_codepush::verify::receipts::HEADER_SIGNATURE_INPUT;
use leptoskit_codepush::verify::sign_http_receipt;

/// Default maximum request/response body buffered for receipt signing (16 MiB).
pub const DEFAULT_MAX_RECEIPT_BODY_BYTES: usize = 16 * 1024 * 1024;
/// Default validity duration for signed receipts (5 minutes).
pub const DEFAULT_RECEIPT_TTL_SECONDS: u64 = 300;

/// Configuration shared with [`signed_receipts_middleware`].
#[derive(Clone)]
pub struct ReceiptSigner {
	signing_key: Arc<SigningKey>,
	key_id: Arc<str>,
	release_id: Arc<str>,
	release_header: Option<HeaderValue>,
	ttl_seconds: u64,
	max_body_bytes: usize,
}

impl std::fmt::Debug for ReceiptSigner {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("ReceiptSigner")
			.field("key_id", &self.key_id)
			.field("release_id", &self.release_id)
			.field("ttl_seconds", &self.ttl_seconds)
			.field("max_body_bytes", &self.max_body_bytes)
			.finish_non_exhaustive()
	}
}

impl ReceiptSigner {
	/// Creates a receipt signer whose `keyid` is the lowercase hex encoding of
	/// the Ed25519 verifying key.
	#[must_use]
	pub fn new(signing_key: SigningKey, release_id: impl Into<String>) -> Self {
		let key_id = hex_encode(signing_key.verifying_key().as_bytes());
		let release_str = release_id.into();
		let release_header = HeaderValue::from_str(&release_str).ok();
		Self {
			signing_key: Arc::new(signing_key),
			key_id: Arc::from(key_id),
			release_id: Arc::from(release_str),
			release_header,
			ttl_seconds: DEFAULT_RECEIPT_TTL_SECONDS,
			max_body_bytes: DEFAULT_MAX_RECEIPT_BODY_BYTES,
		}
	}

	/// Overrides the `keyid` parameter emitted in `Signature-Input`.
	#[must_use]
	pub fn with_key_id(mut self, key_id: impl Into<String>) -> Self {
		self.key_id = Arc::from(key_id.into());
		self
	}

	/// Overrides how long (in seconds) each signed receipt remains valid.
	#[must_use]
	pub const fn with_ttl_seconds(mut self, ttl_seconds: u64) -> Self {
		self.ttl_seconds = ttl_seconds;
		self
	}

	/// Overrides the maximum request/response body size buffered for signing.
	#[must_use]
	pub const fn with_max_body_bytes(mut self, max_body_bytes: usize) -> Self {
		self.max_body_bytes = max_body_bytes;
		self
	}

	/// Returns the `keyid` emitted in `Signature-Input`.
	#[must_use]
	pub fn key_id(&self) -> &str {
		&self.key_id
	}

	/// Returns the release identifier emitted in `X-Leptoskit-Release`.
	#[must_use]
	pub fn release_id(&self) -> &str {
		&self.release_id
	}
}

/// Axum middleware that signs every HTTP response with RFC 9530 `Content-Digest`
/// and RFC 9421 Ed25519 `Signature-Input`/`Signature` headers.
///
/// Attach via `axum::middleware::from_fn_with_state(signer, signed_receipts_middleware)`.
pub async fn signed_receipts_middleware(
	State(signer): State<ReceiptSigner>,
	request: Request,
	next: Next,
) -> Response {
	let (parts, body) = request.into_parts();
	let Ok(request_bytes) = to_bytes(body, signer.max_body_bytes).await else {
		return (
			StatusCode::PAYLOAD_TOO_LARGE,
			"request body exceeds signed receipt limit",
		)
			.into_response();
	};

	// `Method`, `Uri`, and `HeaderValue` are refcounted / inline handles,
	// avoiding per-request heap string allocations across `next.run`.
	let method = parts.method.clone();
	let uri = parts.uri.clone();
	let nonce_header = parts.headers.get(HEADER_NONCE).cloned();

	let rebuilt_request = Request::from_parts(parts, Body::from(request_bytes.clone()));
	let response = next.run(rebuilt_request).await;

	let target = uri
		.path_and_query()
		.map_or("/", axum::http::uri::PathAndQuery::as_str);
	let nonce = nonce_header.as_ref().and_then(|value| value.to_str().ok());

	sign_response(
		&signer,
		method.as_str(),
		target,
		&request_bytes,
		nonce,
		response,
	)
	.await
}

async fn sign_response(
	signer: &ReceiptSigner,
	method: &str,
	target: &str,
	request_bytes: &[u8],
	nonce: Option<&str>,
	response: Response,
) -> Response {
	let (mut resp_parts, resp_body) = response.into_parts();
	let Ok(response_bytes) = to_bytes(resp_body, signer.max_body_bytes).await else {
		return (
			StatusCode::INTERNAL_SERVER_ERROR,
			"response body exceeds signed receipt limit",
		)
			.into_response();
	};

	let now = unix_now();
	let input = ReceiptSignInput {
		key_id: &signer.key_id,
		release_id: &signer.release_id,
		request: ReceiptRequestContext {
			method,
			target,
			body: request_bytes,
			nonce,
		},
		status: resp_parts.status.as_u16(),
		response_body: &response_bytes,
		created: now,
		expires: now.saturating_add(signer.ttl_seconds.max(1)),
	};

	let Ok(receipt) = sign_http_receipt(&signer.signing_key, &input) else {
		return (
			StatusCode::INTERNAL_SERVER_ERROR,
			"failed to sign HTTP receipt",
		)
			.into_response();
	};

	if insert_receipt_headers(
		&mut resp_parts.headers,
		receipt,
		signer.release_header.as_ref(),
	)
	.is_err()
	{
		return (
			StatusCode::INTERNAL_SERVER_ERROR,
			"failed to encode signed receipt headers",
		)
			.into_response();
	}

	Response::from_parts(resp_parts, Body::from(response_bytes))
}

fn insert_receipt_headers(
	headers: &mut axum::http::HeaderMap,
	signed: leptoskit_codepush::verify::SignedReceiptHeaders,
	cached_release: Option<&HeaderValue>,
) -> Result<(), axum::http::header::InvalidHeaderValue> {
	use axum::body::Bytes;

	headers.insert(
		HeaderName::from_static(HEADER_CONTENT_DIGEST),
		HeaderValue::from_maybe_shared(Bytes::from(signed.content_digest))?,
	);

	let release_val = match cached_release {
		Some(value) => value.clone(),
		None => HeaderValue::from_maybe_shared(Bytes::from(signed.release_id))?,
	};

	headers.insert(HeaderName::from_static(HEADER_RELEASE), release_val);
	headers.insert(
		HeaderName::from_static(HEADER_REQUEST_DIGEST),
		HeaderValue::from_maybe_shared(Bytes::from(signed.request_digest))?,
	);
	headers.insert(
		HeaderName::from_static(HEADER_SIGNATURE_INPUT),
		HeaderValue::from_maybe_shared(Bytes::from(signed.signature_input))?,
	);
	headers.insert(
		HeaderName::from_static(HEADER_SIGNATURE),
		HeaderValue::from_maybe_shared(Bytes::from(signed.signature))?,
	);
	Ok(())
}

fn unix_now() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |duration| duration.as_secs())
}

fn hex_encode(bytes: &[u8]) -> String {
	use std::fmt::Write as _;
	let mut out = String::with_capacity(bytes.len() * 2);

	for byte in bytes {
		let _ = write!(out, "{byte:02x}");
	}

	out
}

#[cfg(test)]
mod tests {
	use axum::Router;
	use axum::middleware;
	use axum::routing::post;
	use http_body_util::BodyExt as _;
	use leptoskit_codepush::verify::ReceiptHeaders;
	use leptoskit_codepush::verify::ReceiptMachine;
	use leptoskit_codepush::verify::ReceiptStage;
	use tower::ServiceExt as _;

	use super::*;

	#[tokio::test]
	async fn middleware_signs_response_and_passes_receipt_machine() {
		let signing = SigningKey::from_bytes(&[42u8; 32]);
		let verifying = signing.verifying_key();
		let signer = ReceiptSigner::new(signing, "release-v3-abc");
		let key_id = signer.key_id().to_owned();

		let app = Router::new()
			.route(
				"/api/echo",
				post(|body: String| async move { format!("echo:{body}") }),
			)
			.layer(middleware::from_fn_with_state(
				signer,
				signed_receipts_middleware,
			));

		let req_body = br#"{"ping":true}"#;
		let resp = app
			.oneshot(
				Request::builder()
					.method("POST")
					.uri("/api/echo?v=1")
					.header(HEADER_NONCE, "client-nonce-99")
					.body(Body::from(req_body.as_slice()))
					.unwrap(),
			)
			.await
			.unwrap();

		assert_eq!(resp.status(), StatusCode::OK);
		let status = resp.status().as_u16();
		let headers = resp.headers().clone();
		let body = resp.into_body().collect().await.unwrap().to_bytes();
		assert_eq!(&body[..], br#"echo:{"ping":true}"#);

		let view = ReceiptHeaders {
			status,
			content_digest: headers[HEADER_CONTENT_DIGEST].to_str().unwrap(),
			release_id: headers[HEADER_RELEASE].to_str().unwrap(),
			request_digest: headers[HEADER_REQUEST_DIGEST].to_str().unwrap(),
			signature_input: headers[HEADER_SIGNATURE_INPUT].to_str().unwrap(),
			signature: headers[HEADER_SIGNATURE].to_str().unwrap(),
		};
		let req_ctx = ReceiptRequestContext {
			method: "POST",
			target: "/api/echo?v=1",
			body: req_body,
			nonce: Some("client-nonce-99"),
		};

		let report = ReceiptMachine::verify_all(
			&view,
			&body,
			&req_ctx,
			&[(key_id.clone(), verifying)],
			unix_now(),
		);
		assert!(report.verified, "report: {report:?}");
		assert_eq!(report.stage, ReceiptStage::RequestBound);
		assert_eq!(report.release_id.as_deref(), Some("release-v3-abc"));

		// Replaying against a different nonce fails closed.
		let wrong_nonce = ReceiptRequestContext {
			nonce: Some("wrong-nonce"),
			..req_ctx
		};
		let bad = ReceiptMachine::verify_all(
			&view,
			&body,
			&wrong_nonce,
			&[(key_id, verifying)],
			unix_now(),
		);
		assert!(!bad.verified);
		assert_eq!(bad.stage, ReceiptStage::Failed);
	}
}
