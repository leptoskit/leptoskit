//! Dynamic HTTP response compression middleware for Axum routers.
//!
//! Compresses dynamic responses with Brotli (`br`) and Gzip (`gzip`) according
//! to `Accept-Encoding`, automatically attaches `Vary: accept-encoding`, and
//! skips responses that are already encoded, small, streaming, or carry
//! incompressible media formats.

use axum::body::HttpBody;
use axum::http::HeaderName;
use axum::http::Response;
use axum::http::header;
use leptoskit_codepush::verify::receipts::HEADER_CONTENT_DIGEST;
use tower_http::compression::CompressionLayer;
use tower_http::compression::CompressionLevel;
use tower_http::compression::Predicate;

/// Default minimum known response body size (in bytes) eligible for dynamic
/// compression.
///
/// Payloads strictly smaller than this threshold are sent uncompressed because
/// framing overhead outweighs any wire savings on tiny responses.
pub const DEFAULT_MIN_COMPRESSION_BYTES: u16 = 256;

/// Default dynamic compression effort.
///
/// Never uses [`CompressionLevel::Default`], which maps to Brotli quality 11
/// (intended for offline static precompression rather than live requests).
const DEFAULT_COMPRESSION_LEVEL: CompressionLevel = CompressionLevel::Precise(4);

const INCOMPRESSIBLE_MEDIA_TYPES: &[&str] = &[
	"text/event-stream",
	"application/grpc",
	"application/vnd.leptoskit.wire.v1",
	"font/woff",
	"font/woff2",
	"application/zip",
	"application/gzip",
	"application/x-gzip",
	"application/zstd",
	"application/pdf",
];

/// Configuration for [`compression_layer_with`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompressionOptions {
	/// Responses whose known body size is strictly below this threshold are
	/// sent uncompressed.
	pub min_bytes: u16,
	/// Compression effort passed to [`CompressionLayer`].
	///
	/// Defaults to [`CompressionLevel::Precise`]`(4)` rather than
	/// [`CompressionLevel::Default`], which uses Brotli quality 11.
	pub level: CompressionLevel,
}

impl CompressionOptions {
	/// Creates options with [`DEFAULT_MIN_COMPRESSION_BYTES`] (`256`) and
	/// [`CompressionLevel::Precise`]`(4)`.
	#[must_use]
	pub const fn new() -> Self {
		Self {
			min_bytes: DEFAULT_MIN_COMPRESSION_BYTES,
			level: DEFAULT_COMPRESSION_LEVEL,
		}
	}

	/// Overrides the minimum known response body size in bytes.
	#[must_use]
	pub const fn with_min_bytes(mut self, min_bytes: u16) -> Self {
		self.min_bytes = min_bytes;
		self
	}

	/// Overrides the compression effort level.
	#[must_use]
	pub const fn with_level(mut self, level: CompressionLevel) -> Self {
		self.level = level;
		self
	}
}

impl Default for CompressionOptions {
	fn default() -> Self {
		Self::new()
	}
}

/// [`Predicate`] governing which responses [`compression_layer`] compresses.
///
/// Compression is skipped when any of the following hold:
///
/// - the response already carries a `Content-Encoding` header (preserving
///   precompressed `.br` and `.gz` static assets);
/// - the response carries a `Content-Range` header (partial responses);
/// - the response already carries a `Content-Digest` header (preserving
///   RFC 9530 signed receipts when [`serve_listener_with`](crate::serve_listener_with)
///   wraps a router with compression);
/// - the known body size (from [`HttpBody::size_hint`] or `Content-Length`) is
///   strictly below `min_bytes`;
/// - the `Content-Type` media type (case-insensitive, before any `;`
///   parameters) is streaming, carries its own compression, or is an already
///   compressed format: `text/event-stream`, `application/grpc`,
///   `application/grpc+*`, `application/vnd.leptoskit.wire.v1`, `image/*`
///   except `image/svg+xml`, `audio/*`, `video/*`, `font/woff`, `font/woff2`,
///   `application/zip`, `application/gzip`, `application/x-gzip`,
///   `application/zstd`, or `application/pdf`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DynamicCompressionPredicate {
	min_bytes: u16,
}

impl DynamicCompressionPredicate {
	/// Creates a predicate that skips responses with a known body size
	/// strictly below `min_bytes`.
	#[must_use]
	pub const fn new(min_bytes: u16) -> Self {
		Self { min_bytes }
	}

	/// Returns the configured minimum known response body size in bytes.
	#[must_use]
	pub const fn min_bytes(self) -> u16 {
		self.min_bytes
	}
}

impl Default for DynamicCompressionPredicate {
	fn default() -> Self {
		Self::new(DEFAULT_MIN_COMPRESSION_BYTES)
	}
}

impl Predicate for DynamicCompressionPredicate {
	fn should_compress<B>(&self, response: &Response<B>) -> bool
	where
		B: HttpBody,
	{
		let status = response.status();
		if status.is_informational()
			|| status == axum::http::StatusCode::NO_CONTENT
			|| status == axum::http::StatusCode::NOT_MODIFIED
		{
			return false;
		}

		let headers = response.headers();
		if headers.contains_key(header::CONTENT_ENCODING)
			|| headers.contains_key(header::CONTENT_RANGE)
			|| headers.contains_key(HeaderName::from_static(HEADER_CONTENT_DIGEST))
		{
			return false;
		}

		if known_body_size(response).is_some_and(|size| size < u64::from(self.min_bytes)) {
			return false;
		}

		!headers
			.get(header::CONTENT_TYPE)
			.and_then(|value| value.to_str().ok())
			.is_some_and(|value| is_incompressible_media_type(extract_media_type(value)))
	}
}

/// Dynamic Brotli (`br`) and Gzip (`gzip`) response compression middleware
/// using [`CompressionOptions::default`].
///
/// Compresses eligible dynamic responses according to `Accept-Encoding` at
/// [`CompressionLevel::Precise`]`(4)` and adds `Vary: accept-encoding`
/// automatically. Precompressed static files, tiny payloads, SSE streams,
/// `gRPC`, LKW v1 binary wire responses, and already-compressed media are
/// passed through unchanged by [`DynamicCompressionPredicate`].
///
/// ```
/// use leptoskit_axum::axum::Router;
/// use leptoskit_axum::axum::routing::get;
/// use leptoskit_axum::compression_layer;
///
/// let app: Router = Router::new()
/// 	.route("/api/data", get(|| async { "payload" }))
/// 	.layer(compression_layer());
/// ```
///
/// # Interaction with [`signed_receipts_middleware`](crate::signed_receipts_middleware)
///
/// In Axum, later `.layer(...)` calls wrap earlier ones: a layer applied
/// earlier sits closer to handlers and processes responses first.
///
/// - Apply `.layer(compression_layer())` **before** (inside)
///   [`signed_receipts_middleware`](crate::signed_receipts_middleware) when
///   receipts should sign the compressed wire bytes (matching RFC 9530
///   `Content-Digest` semantics over the transmitted representation). Each
///   response is compressed once and hashed once without post-signature body
///   mutation:
///
/// ```no_run
/// use leptoskit_axum::ReceiptSigner;
/// use leptoskit_axum::axum::Router;
/// use leptoskit_axum::axum::middleware;
/// use leptoskit_axum::axum::routing::get;
/// use leptoskit_axum::compression_layer;
/// use leptoskit_axum::signed_receipts_middleware;
///
/// fn router(signer: ReceiptSigner) -> Router {
/// 	Router::new()
/// 		.route("/api/data", get(|| async { "payload" }))
/// 		.layer(compression_layer())
/// 		.layer(middleware::from_fn_with_state(
/// 			signer,
/// 			signed_receipts_middleware,
/// 		))
/// }
/// # let _ = router;
/// ```
///
/// - Avoid placing `compression_layer()` **outside**
///   `signed_receipts_middleware` when wire verifiers check `Content-Digest`:
///   compressing after signing changes the wire bytes without updating the
///   digest. If clients verify receipts after transparent HTTP decompression
///   (such as browser `fetch()`), keep receipt-signed routes uncompressed
///   rather than double-hashing.
#[must_use]
pub fn compression_layer() -> CompressionLayer<DynamicCompressionPredicate> {
	compression_layer_with(CompressionOptions::default())
}

/// Dynamic Brotli (`br`) and Gzip (`gzip`) response compression middleware
/// configured with custom [`CompressionOptions`].
///
/// See [`compression_layer`] for defaults, skipped media types, and ordering
/// with [`signed_receipts_middleware`](crate::signed_receipts_middleware).
#[must_use]
pub fn compression_layer_with(
	options: CompressionOptions,
) -> CompressionLayer<DynamicCompressionPredicate> {
	CompressionLayer::new()
		.br(true)
		.gzip(true)
		.no_deflate()
		.no_zstd()
		.quality(options.level)
		.compress_when(DynamicCompressionPredicate::new(options.min_bytes))
}

fn known_body_size<B: HttpBody>(response: &Response<B>) -> Option<u64> {
	response.body().size_hint().exact().or_else(|| {
		response
			.headers()
			.get(header::CONTENT_LENGTH)
			.and_then(|value| value.to_str().ok())
			.and_then(|value| value.trim().parse::<u64>().ok())
	})
}

fn extract_media_type(content_type: &str) -> &str {
	content_type.split(';').next().map_or("", str::trim)
}

fn is_incompressible_media_type(media_type: &str) -> bool {
	if media_type.eq_ignore_ascii_case("image/svg+xml") {
		return false;
	}

	if starts_with_ignore_ascii_case(media_type, "image/")
		|| starts_with_ignore_ascii_case(media_type, "audio/")
		|| starts_with_ignore_ascii_case(media_type, "video/")
		|| starts_with_ignore_ascii_case(media_type, "application/grpc+")
	{
		return true;
	}

	INCOMPRESSIBLE_MEDIA_TYPES
		.iter()
		.any(|skip| media_type.eq_ignore_ascii_case(skip))
}

fn starts_with_ignore_ascii_case(value: &str, prefix: &str) -> bool {
	value
		.as_bytes()
		.get(..prefix.len())
		.is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

#[cfg(test)]
mod tests {
	use axum::body::Body;
	use axum::http::HeaderValue;

	use super::*;

	fn response_with(content_type: Option<&str>, body_len: usize) -> Response<Body> {
		let mut response = Response::new(Body::from(vec![b'a'; body_len]));
		if let Some(value) = content_type {
			response.headers_mut().insert(
				header::CONTENT_TYPE,
				HeaderValue::from_str(value).expect("valid content-type"),
			);
		}
		response
	}

	#[test]
	fn default_options_use_fast_dynamic_level() {
		let options = CompressionOptions::default();
		assert_eq!(options.min_bytes, DEFAULT_MIN_COMPRESSION_BYTES);
		assert_eq!(options.min_bytes, 256);
		assert_eq!(options.level, CompressionLevel::Precise(4));

		let custom = options
			.with_min_bytes(512)
			.with_level(CompressionLevel::Fastest);
		assert_eq!(custom.min_bytes, 512);
		assert_eq!(custom.level, CompressionLevel::Fastest);
	}

	#[test]
	fn predicate_skips_incompressible_and_protocol_media_types() {
		let predicate = DynamicCompressionPredicate::default();

		for skipped in [
			"text/event-stream",
			"text/event-stream; charset=utf-8",
			"TEXT/EVENT-STREAM",
			"application/grpc",
			"application/grpc+proto",
			"APPLICATION/GRPC+JSON; charset=utf-8",
			"application/vnd.leptoskit.wire.v1",
			"application/vnd.leptoskit.wire.v1; compress=lz4",
			"APPLICATION/VND.LEPTOSKIT.WIRE.V1; compress=none",
			"image/png",
			"image/jpeg",
			"IMAGE/WEBP",
			"audio/mpeg",
			"audio/ogg",
			"video/mp4",
			"VIDEO/WEBM",
			"font/woff",
			"font/woff2",
			"application/zip",
			"application/gzip",
			"application/x-gzip",
			"application/zstd",
			"application/pdf",
		] {
			let response = response_with(Some(skipped), 1024);
			assert!(
				!predicate.should_compress(&response),
				"expected {skipped} to skip compression"
			);
		}

		for allowed in [
			Some("application/json"),
			Some("application/json; charset=utf-8"),
			Some("text/html; charset=utf-8"),
			Some("text/plain"),
			Some("image/svg+xml"),
			Some("image/svg+xml; charset=utf-8"),
			Some("IMAGE/SVG+XML"),
			Some("application/grpc-web+proto"),
			Some("application/wasm"),
			None,
		] {
			let response = response_with(allowed, 1024);
			assert!(
				predicate.should_compress(&response),
				"expected {allowed:?} to allow compression"
			);
		}
	}

	fn streaming_response(body: &'static str) -> Response<Body> {
		let response = Response::new(Body::from_stream(Body::from(body).into_data_stream()));
		assert!(response.body().size_hint().exact().is_none());
		response
	}

	#[test]
	fn predicate_respects_size_threshold_headers_and_streaming_bodies() {
		let predicate = DynamicCompressionPredicate::default();
		assert_eq!(predicate.min_bytes(), DEFAULT_MIN_COMPRESSION_BYTES);

		assert!(!predicate.should_compress(&response_with(Some("application/json"), 255)));
		assert!(predicate.should_compress(&response_with(Some("application/json"), 256)));

		let mut preencoded = response_with(Some("application/json"), 1024);
		preencoded
			.headers_mut()
			.insert(header::CONTENT_ENCODING, HeaderValue::from_static("br"));
		assert!(!predicate.should_compress(&preencoded));

		let mut partial = response_with(Some("text/plain"), 1024);
		partial.headers_mut().insert(
			header::CONTENT_RANGE,
			HeaderValue::from_static("bytes 0-1023/2048"),
		);
		assert!(!predicate.should_compress(&partial));

		let mut digested = response_with(Some("application/json"), 1024);
		digested.headers_mut().insert(
			HeaderName::from_static(HEADER_CONTENT_DIGEST),
			HeaderValue::from_static("sha-256=:AAAA:"),
		);
		assert!(!predicate.should_compress(&digested));

		// Streaming body with unknown exact size falls back to Content-Length.
		let mut streaming_small = streaming_response("x");
		streaming_small
			.headers_mut()
			.insert(header::CONTENT_LENGTH, HeaderValue::from_static("100"));
		assert!(!predicate.should_compress(&streaming_small));

		let mut streaming_large = streaming_response("x");
		streaming_large
			.headers_mut()
			.insert(header::CONTENT_LENGTH, HeaderValue::from_static("512"));
		assert!(predicate.should_compress(&streaming_large));

		// Streaming body with unknown length is compressed unless its type opts out.
		let mut streaming_sse = streaming_response("data: hi\n\n");
		streaming_sse.headers_mut().insert(
			header::CONTENT_TYPE,
			HeaderValue::from_static("text/event-stream"),
		);
		assert!(!predicate.should_compress(&streaming_sse));

		let streaming_html = streaming_response("<p>hi</p>");
		assert!(predicate.should_compress(&streaming_html));
	}
}
