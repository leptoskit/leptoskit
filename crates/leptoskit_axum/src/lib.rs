//! <!-- {=axumSummary|trim|linePrefix:"//! ":true} -->
//!
//! Axum middleware, asset serving, compression, and HTTP helpers for leptoskit servers.
//! Mounts cleanly beside `leptoskit_web` SSR and `leptoskit_rpc` routes while staying
//! independent of the UI runtime.
//!
//! <!-- {/axumSummary} -->
//!
//! Axum is the one supported server. This crate assembles the pieces every
//! leptoskit deployment needs around it:
//!
//! - static asset serving for wasm builds, with pre-compressed brotli and gzip,
//!   through [`dev_router`];
//! - dynamic Brotli and Gzip response compression with [`compression_layer`];
//! - the code push release registry, mounted from
//!   [`leptoskit_codepush::codepush_router`];
//! - a ready-to-run [`serve`] for `leptoskit dev` and production static
//!   hosting, and [`serve_router`] for an app's own router;
//! - the native apps' association files, [`app_associations`], which let the
//!   iOS, macOS, and Android apps use the site's passkeys and sign-in return
//!   address;
//! - [`service`]: the runtime of a service, a separate process the app runs
//!   beside its server, and the app's way to find one;
//! - `/healthz` and `/readyz` probes from a [`Readiness`], and a
//!   [`GracefulShutdown`] that fails readiness before it stops, through
//!   [`serve_listener_with`];
//! - the crates the server is built from, re-exported as [`axum`], [`tokio`],
//!   [`tower`], and [`tower_http`], so a deployment depends on this crate alone
//!   and never has to keep their versions in step by hand.
//!
//! Server-side rendering and typed RPC routes mount through `leptoskit_web`
//! and `leptoskit_rpc` in the app itself; this crate stays UI-free so the
//! server binary stays small and composes cleanly with any Axum router.
//!
//! The re-exported [`tokio`] carries the `macros` and `rt-multi-thread`
//! features, so a server binary needs only to bring it into scope for
//! `#[tokio::main]` to work:
//!
//! ```no_run
//! use leptoskit_axum::tokio;
//!
//! #[tokio::main]
//! async fn main() {
//! 	// ...
//! }
//! ```
#![doc(
	html_logo_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/icon.svg"
)]
#![doc(
	html_favicon_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/mark.svg"
)]

use std::future::Future;
use std::net::AddrParseError;
use std::net::IpAddr;
use std::net::SocketAddr;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub use axum;
use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::HeaderValue;
use axum::http::Method;
use axum::http::StatusCode;
use axum::http::Uri;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
pub use tokio;
pub use tower;
use tower::Layer;
pub use tower_http;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeader;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::content_tag::ContentTags;

pub mod compression;
mod content_tag;
mod health;
pub mod receipts;
pub mod service;
pub mod verification;

pub use compression::CompressionOptions;
pub use compression::DEFAULT_MIN_COMPRESSION_BYTES;
pub use compression::DynamicCompressionPredicate;
pub use compression::compression_layer;
pub use compression::compression_layer_with;
pub use health::Check;
pub use health::GracefulShutdown;
pub use health::Readiness;
pub use health::SHUTDOWN_CHECK;
pub use receipts::ReceiptSigner;
pub use receipts::signed_receipts_middleware;
pub use verification::VerificationAssets;
pub use verification::VerificationRouterError;
pub use verification::capability_manifest_from_config;
pub use verification::strict_csp_from_capabilities;
pub use verification::strict_csp_layer;
pub use verification::verification_router;

/// Configuration for [`serve`] and [`dev_router`].
#[derive(Debug, Clone)]
pub struct ServeOptions {
	/// The directory of static assets to serve.
	pub dist_dir: PathBuf,
	/// The bind address: an IPv4 or IPv6 literal such as `127.0.0.1` or `::1`.
	pub address: String,
	/// The bind port.
	pub port: u16,
	/// An optional code push release store to serve updates from.
	pub release_store: Option<leptoskit_codepush::ReleaseStore>,
}

impl ServeOptions {
	/// Options serving `dist_dir` on the given address and port.
	pub fn new(dist_dir: impl Into<PathBuf>, address: impl Into<String>, port: u16) -> Self {
		Self {
			dist_dir: dist_dir.into(),
			address: address.into(),
			port,
			release_store: None,
		}
	}

	/// Serves code push updates from a release store.
	#[must_use]
	pub fn with_release_store(mut self, store: leptoskit_codepush::ReleaseStore) -> Self {
		self.release_store = Some(store);
		self
	}

	fn socket_address(&self) -> Result<SocketAddr, ServeError> {
		let ip = self
			.address
			.parse::<IpAddr>()
			.map_err(|source| ServeError::InvalidAddress {
				address: self.address.clone(),
				source,
			})?;
		Ok(SocketAddr::new(ip, self.port))
	}
}

/// The router every leptoskit server shares.
///
/// Serves static assets with pre-compressed brotli and gzip, compresses
/// eligible dynamic responses on the fly through [`compression_layer`],
/// answers health checks at `/_leptoskit/health`, and mounts the code push
/// registry under `/api/codepush` when a store is configured. Unknown paths
/// under `/api/codepush` are `404 Not Found`.
///
/// Requests no static file matches fall back to `index.html` (when one
/// exists) only if they look like client-side routes: the method is `GET` or
/// `HEAD` and the last path segment has no file extension. So
/// `/settings/profile` renders the app, while a missing `/pkg/app_bg.wasm`
/// is a `404` instead of an HTML page the browser tries to compile.
pub fn dev_router(options: &ServeOptions) -> Router {
	let mut router = Router::new().route("/_leptoskit/health", get(health));

	if let Some(store) = &options.release_store {
		router = router.nest(
			"/api/codepush",
			leptoskit_codepush::codepush_router(store.clone()).fallback(not_found),
		);
	}

	router
		.fallback_service(static_service(&options.dist_dir))
		.layer(compression_layer())
}

/// The built site's static files, for a server-rendered app's own router.
///
/// Mount it as the fallback behind your leptos routes, so pages render on
/// the server and everything else (`pkg/`, `public/` assets) comes from the
/// built site with the same precompressed serving, `Vary`, and
/// `Cache-Control` headers as [`dev_router`]:
///
/// - content-hashed assets (see [`is_content_hashed_asset`]) receive
///   `Cache-Control: public, max-age=31536000, immutable`;
/// - unhashed static files receive
///   `Cache-Control: public, max-age=0, must-revalidate`;
/// - SPA fallback responses carry `Cache-Control: no-cache`.
///
/// Every file and page has an `ETag` made from its contents, so a browser that
/// has it already is told so with a `304`. Dates never decide that, and no
/// `Last-Modified` is sent: after a rollback the files are older, and a browser
/// would keep the newer ones.
///
/// ```no_run
/// # let site_root = std::path::Path::new("dist");
/// let app: axum::Router = axum::Router::new()
/// 	// .leptos_routes(&leptos_options, routes, shell)
/// 	.fallback_service(leptoskit_axum::static_files(site_root));
/// ```
///
/// A path no file matches is a `404`, except that a client route (see
/// [`dev_router`]) gets `index.html` when the site has one. So is
/// `function-names`, which a release build leaves there for the app's server
/// alone when `bundle.function_names` is on.
pub fn static_files(dist_dir: &Path) -> Router {
	Router::new().fallback_service(static_service(dist_dir))
}

const IMMUTABLE_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";
const REVALIDATE_CACHE_CONTROL: &str = "public, max-age=0, must-revalidate";

/// Reports whether a static asset request path carries a content hash, making
/// it safe to cache with `Cache-Control: public, max-age=31536000, immutable`.
///
/// Recognises:
/// - content-addressed asset directories containing `/assets/<16+ hex chars>/…`
///   (the layout used by LeptosKit Cloud asset manifests);
/// - filenames whose stem ends with `.<8+ hex chars>` or `-<8+ hex chars>`
///   (including source maps and minified bundles such as `app.deadbeef.js.map`
///   or `app-deadbeef.min.js`).
#[must_use]
pub fn is_content_hashed_asset(path: &str) -> bool {
	let path = path.split(['?', '#']).next().unwrap_or(path);
	if path.is_empty() || path.ends_with('/') {
		return false;
	}

	if has_hashed_assets_dir(path) {
		return true;
	}

	let file_name = path.rsplit('/').next().unwrap_or_default();
	let Some((stem, extension)) = file_name.rsplit_once('.') else {
		return false;
	};
	if stem.is_empty() || extension.is_empty() {
		return false;
	}

	has_hashed_stem(stem)
		|| stem
			.rsplit_once('.')
			.is_some_and(|(inner_stem, inner_ext)| {
				matches!(inner_ext, "js" | "css" | "mjs" | "cjs" | "wasm" | "min")
					&& has_hashed_stem(inner_stem)
			})
}

fn has_hashed_assets_dir(path: &str) -> bool {
	let mut saw_assets = false;
	let mut saw_hash_dir = false;

	for segment in path.split('/').filter(|segment| !segment.is_empty()) {
		if saw_hash_dir {
			return true;
		}
		if saw_assets {
			if segment.len() >= 16 && is_hex(segment) {
				saw_hash_dir = true;
				continue;
			}
			saw_assets = false;
		}
		if segment == "assets" {
			saw_assets = true;
		}
	}

	false
}

fn has_hashed_stem(stem: &str) -> bool {
	let Some((prefix, hash)) = stem.rsplit_once(['.', '-']) else {
		return false;
	};
	!prefix.is_empty() && hash.len() >= 8 && is_hex(hash)
}

fn is_hex(value: &str) -> bool {
	!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

mod associations;
pub use associations::app_associations;
pub use associations::apple_app_site_association;
pub use associations::asset_links;

async fn health() -> &'static str {
	"ok"
}

async fn not_found(uri: Uri) -> Response {
	(StatusCode::NOT_FOUND, format!("no route for {uri}")).into_response()
}

/// Serves files with an `ETag` of their contents, and smart `Cache-Control`
/// headers where a successful response does not already set one.
#[derive(Clone)]
struct StaticFiles {
	tags: ContentTags,
	inner: FileServer,
}

type FileServer = SetResponseHeader<ServeDir<spa_fallback::SpaFallback>, HeaderValue>;

/// Takes out the conditions `ServeDir` would judge by a file's date.
///
/// Resuming a download takes a strong validator, which a weak tag and a date
/// are not, so with `If-Range` it starts again.
fn drop_date_conditions(headers: &mut axum::http::HeaderMap) {
	headers.remove(header::IF_MODIFIED_SINCE);
	headers.remove(header::IF_UNMODIFIED_SINCE);

	if headers.remove(header::IF_RANGE).is_some() {
		headers.remove(header::RANGE);
	}
}

/// Answers `304` to a browser that has the contents `tag` stands for, and
/// sends the file to any other.
async fn send_unless_known(
	mut files: FileServer,
	request: Request,
	tag: Option<&HeaderValue>,
) -> Result<Response, std::convert::Infallible> {
	let known = spa_fallback::collect_header_values(request.headers(), &header::IF_NONE_MATCH);

	if tag.is_some_and(|tag| spa_fallback::if_none_match_matches(&known, tag)) {
		let vary = [(header::VARY, "accept-encoding")];
		return Ok((StatusCode::NOT_MODIFIED, vary).into_response());
	}

	Ok(tower::Service::call(&mut files, request)
		.await?
		.map(Body::new))
}

impl tower::Service<Request> for StaticFiles {
	type Error = std::convert::Infallible;
	type Future =
		std::pin::Pin<Box<dyn Future<Output = Result<Response, std::convert::Infallible>> + Send>>;
	type Response = Response;

	fn poll_ready(
		&mut self,
		context: &mut std::task::Context<'_>,
	) -> std::task::Poll<Result<(), Self::Error>> {
		tower::Service::<Request>::poll_ready(&mut self.inner, context)
	}

	fn call(&mut self, mut request: Request) -> Self::Future {
		if self.tags.is_private(request.uri().path()) {
			let missing = StatusCode::NOT_FOUND.into_response();
			return Box::pin(std::future::ready(Ok(missing)));
		}

		let cache_control = {
			let path = request
				.extensions()
				.get::<axum::extract::OriginalUri>()
				.map_or_else(|| request.uri().path(), |original| original.0.path());
			if is_content_hashed_asset(path) {
				IMMUTABLE_CACHE_CONTROL
			} else {
				REVALIDATE_CACHE_CONTROL
			}
		};
		drop_date_conditions(request.headers_mut());

		let tags = self.tags.clone();
		// The service that was polled ready is the one to call.
		let next = self.inner.clone();
		let files = std::mem::replace(&mut self.inner, next);

		Box::pin(async move {
			let tag = if matches!(*request.method(), Method::GET | Method::HEAD) {
				tags.of(request.uri().path()).await
			} else {
				None
			};
			let mut response = send_unless_known(files, request, tag.as_ref()).await?;
			response.headers_mut().remove(header::LAST_MODIFIED);
			let cacheable = matches!(
				response.status(),
				StatusCode::OK | StatusCode::PARTIAL_CONTENT | StatusCode::NOT_MODIFIED
			);
			if cacheable && !response.headers().contains_key(header::CACHE_CONTROL) {
				response.headers_mut().insert(
					header::CACHE_CONTROL,
					HeaderValue::from_static(cache_control),
				);
			}

			if cacheable && let Some(tag) = tag {
				response.headers_mut().entry(header::ETAG).or_insert(tag);
			}
			Ok(response)
		})
	}
}

/// Static files with brotli and gzip negotiation, an `ETag` of their contents,
/// and smart `Cache-Control`.
///
/// `ServeDir` picks `foo.br` or `foo.gz` over `foo` from `Accept-Encoding`
/// (release builds write both) but does not say so, so every response
/// carries `Vary: accept-encoding` to stop shared caches from serving
/// compressed bytes to clients that never asked for them. Successful
/// responses without a `Cache-Control` header get long-lived immutable
/// caching for content-hashed paths and revalidation for unhashed files.
fn static_service(dist_dir: &Path) -> StaticFiles {
	let index_dir = dist_dir.to_path_buf();
	let files = ServeDir::new(dist_dir)
		.precompressed_br()
		.precompressed_gzip()
		.fallback(spa_fallback::service(index_dir));
	let with_vary = SetResponseHeaderLayer::if_not_present(
		header::VARY,
		HeaderValue::from_static("accept-encoding"),
	)
	.layer(files);
	StaticFiles {
		tags: ContentTags::new(dist_dir),
		inner: with_vary,
	}
}

/// The single-page-application fallback: `index.html` for client routes.
mod spa_fallback {
	use std::sync::Arc;

	use axum::body::Bytes;
	use tokio::sync::RwLock;

	use super::*;
	use crate::content_tag::FileStamp;

	const SPA_CACHE_CONTROL: &str = "no-cache";

	struct CachedIndex {
		index_stamp: FileStamp,
		br_stamp: Option<FileStamp>,
		gz_stamp: Option<FileStamp>,
		identity: Bytes,
		br: Option<Bytes>,
		gzip: Option<Bytes>,
		etag: HeaderValue,
	}

	struct ReadIndexError;

	struct SpaRequest {
		client_route: bool,
		is_head: bool,
		uri: Uri,
		accept_encoding: Option<String>,
		if_none_match: Vec<String>,
	}

	#[derive(Clone)]
	pub(crate) struct SpaFallback {
		dir: PathBuf,
		cache: Arc<RwLock<Option<Arc<CachedIndex>>>>,
	}

	pub(crate) fn service(dir: PathBuf) -> SpaFallback {
		SpaFallback {
			dir,
			cache: Arc::new(RwLock::new(None)),
		}
	}

	impl tower::Service<Request> for SpaFallback {
		type Error = std::convert::Infallible;
		type Future = std::pin::Pin<
			Box<dyn Future<Output = Result<Response, std::convert::Infallible>> + Send>,
		>;
		type Response = Response;

		fn poll_ready(
			&mut self,
			_context: &mut std::task::Context<'_>,
		) -> std::task::Poll<Result<(), std::convert::Infallible>> {
			std::task::Poll::Ready(Ok(()))
		}

		fn call(&mut self, request: Request) -> Self::Future {
			let fallback = self.clone();
			let spa_request = SpaRequest {
				client_route: is_client_route(&request),
				is_head: *request.method() == Method::HEAD,
				uri: request.uri().clone(),
				accept_encoding: combine_header_values(request.headers(), &header::ACCEPT_ENCODING),
				if_none_match: collect_header_values(request.headers(), &header::IF_NONE_MATCH),
			};
			Box::pin(async move { Ok(fallback.respond(spa_request).await) })
		}
	}

	impl SpaFallback {
		async fn load_cached_index(&self) -> Result<Option<Arc<CachedIndex>>, ReadIndexError> {
			let index_path = self.dir.join("index.html");
			let Some(index_stamp) = file_stamp(&index_path).await else {
				let has_cached = self.cache.read().await.is_some();
				if has_cached {
					*self.cache.write().await = None;
				}
				return Ok(None);
			};

			let br_path = self.dir.join("index.html.br");
			let gz_path = self.dir.join("index.html.gz");
			let (br_stamp, gz_stamp) = tokio::join!(file_stamp(&br_path), file_stamp(&gz_path));

			{
				let guard = self.cache.read().await;
				if let Some(cached) = guard.as_ref()
					&& cached.index_stamp == index_stamp
					&& cached.br_stamp == br_stamp
					&& cached.gz_stamp == gz_stamp
				{
					return Ok(Some(Arc::clone(cached)));
				}
			}

			let identity = tokio::fs::read(&index_path)
				.await
				.map(Bytes::from)
				.map_err(|_| ReadIndexError)?;
			let ((br_stamp, br), (gz_stamp, gzip)) = tokio::join!(
				read_optional_variant(&br_path, br_stamp),
				read_optional_variant(&gz_path, gz_stamp),
			);
			let etag = weak_etag(&identity);
			let entry = Arc::new(CachedIndex {
				index_stamp,
				br_stamp,
				gz_stamp,
				identity,
				br,
				gzip,
				etag,
			});
			*self.cache.write().await = Some(Arc::clone(&entry));
			Ok(Some(entry))
		}

		async fn respond(&self, request: SpaRequest) -> Response {
			if !request.client_route {
				return not_found(request.uri).await;
			}

			let cached = match self.load_cached_index().await {
				Ok(Some(cached)) => cached,
				Ok(None) => return not_found(request.uri).await,
				Err(ReadIndexError) => {
					return (
						StatusCode::INTERNAL_SERVER_ERROR,
						"could not read index.html",
					)
						.into_response();
				}
			};

			if if_none_match_matches(&request.if_none_match, &cached.etag) {
				let mut response = Response::new(Body::empty());
				*response.status_mut() = StatusCode::NOT_MODIFIED;
				let headers = response.headers_mut();
				headers.insert(header::ETAG, cached.etag.clone());
				headers.insert(
					header::CACHE_CONTROL,
					HeaderValue::from_static(SPA_CACHE_CONTROL),
				);
				headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
				return response;
			}

			// Prefer precompressed brotli, then gzip, matching ServeDir's
			// negotiation so SPA client routes pay the same small payload cost as
			// direct hits on `/`.
			let accept_encoding = request.accept_encoding.as_deref();
			let (bytes, encoding) = if let (Some(accept), Some(br)) = (accept_encoding, &cached.br)
				&& accepts_encoding(accept, "br")
			{
				(br.clone(), Some(HeaderValue::from_static("br")))
			} else if let (Some(accept), Some(gzip)) = (accept_encoding, &cached.gzip)
				&& accepts_encoding(accept, "gzip")
			{
				(gzip.clone(), Some(HeaderValue::from_static("gzip")))
			} else {
				(cached.identity.clone(), None)
			};

			let content_length = bytes.len();
			let body = if request.is_head {
				Body::empty()
			} else {
				Body::from(bytes)
			};
			let mut response = Response::new(body);
			let headers = response.headers_mut();
			headers.insert(
				header::CONTENT_TYPE,
				HeaderValue::from_static("text/html; charset=utf-8"),
			);
			headers.insert(header::CONTENT_LENGTH, HeaderValue::from(content_length));
			headers.insert(
				header::CACHE_CONTROL,
				HeaderValue::from_static(SPA_CACHE_CONTROL),
			);
			headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
			headers.insert(header::ETAG, cached.etag.clone());

			if let Some(encoding) = encoding {
				headers.insert(header::CONTENT_ENCODING, encoding);
			}

			response
		}
	}

	async fn file_stamp(path: &Path) -> Option<FileStamp> {
		let metadata = tokio::fs::metadata(path).await.ok()?;
		FileStamp::of(&metadata)
	}

	async fn read_optional_variant(
		path: &Path,
		stamp: Option<FileStamp>,
	) -> (Option<FileStamp>, Option<Bytes>) {
		let Some(stamp) = stamp else {
			return (None, None);
		};
		match tokio::fs::read(path).await {
			Ok(bytes) => (Some(stamp), Some(Bytes::from(bytes))),
			Err(_) => (None, None),
		}
	}

	pub(crate) fn weak_etag(bytes: &[u8]) -> HeaderValue {
		let digest = leptoskit_codepush::hash_bytes(bytes);
		let prefix = digest.get(..32).unwrap_or(&digest);
		let mut tag = String::with_capacity(3 + prefix.len() + 1);
		tag.push_str("W/\"");
		tag.push_str(prefix);
		tag.push('"');
		HeaderValue::from_str(&tag).expect("hex weak etag is valid ASCII")
	}

	fn strip_weak_prefix(tag: &str) -> &str {
		tag.strip_prefix("W/").unwrap_or(tag)
	}

	/// RFC 9110 §13.1.2 weak `If-None-Match` comparison against `etag`.
	pub(crate) fn if_none_match_matches(if_none_match: &[String], etag: &HeaderValue) -> bool {
		let Ok(etag_str) = etag.to_str() else {
			return false;
		};
		let target = strip_weak_prefix(etag_str);

		for value in if_none_match {
			for candidate in value.split(',').map(str::trim) {
				if candidate == "*"
					|| (!candidate.is_empty() && strip_weak_prefix(candidate) == target)
				{
					return true;
				}
			}
		}

		false
	}

	fn combine_header_values(
		headers: &axum::http::HeaderMap,
		name: &header::HeaderName,
	) -> Option<String> {
		let mut values = headers
			.get_all(name)
			.iter()
			.filter_map(|value| value.to_str().ok());
		let first = values.next()?;
		let Some(second) = values.next() else {
			return Some(first.to_owned());
		};
		let mut combined = String::with_capacity(first.len() + 2 + second.len());
		combined.push_str(first);
		combined.push_str(", ");
		combined.push_str(second);
		for rest in values {
			combined.push_str(", ");
			combined.push_str(rest);
		}
		Some(combined)
	}

	pub(crate) fn collect_header_values(
		headers: &axum::http::HeaderMap,
		name: &header::HeaderName,
	) -> Vec<String> {
		headers
			.get_all(name)
			.iter()
			.filter_map(|value| value.to_str().ok().map(str::to_owned))
			.collect()
	}

	/// Whether a request no file matched is a client-side route.
	///
	/// Only `GET` and `HEAD` navigate, and a last path segment with an
	/// extension (`app_bg.wasm`, `logo.svg`) names a file, not a route.
	fn is_client_route(request: &Request) -> bool {
		let navigates = matches!(*request.method(), Method::GET | Method::HEAD);
		let last_segment = request.uri().path().rsplit('/').next().unwrap_or_default();
		navigates && !last_segment.contains('.')
	}

	/// Parses `Accept-Encoding` and reports whether `encoding` is accepted
	/// (i.e. present and not explicitly rejected with `q=0`).
	fn accepts_encoding(header_value: &str, encoding: &str) -> bool {
		for item in header_value.split(',') {
			let mut parts = item.split(';');
			let token = parts.next().unwrap_or_default().trim();

			if !token.eq_ignore_ascii_case(encoding) {
				continue;
			}

			let rejected = parts.any(|param| {
				let Some((key, value)) = param.split_once('=') else {
					return false;
				};
				key.trim().eq_ignore_ascii_case("q")
					&& value.trim().parse::<f32>().is_ok_and(|q| q <= 0.0)
			});

			return !rejected;
		}

		false
	}

	#[cfg(test)]
	mod tests {
		use http_body_util::BodyExt as _;

		use super::*;

		async fn body_bytes(response: Response) -> Vec<u8> {
			response
				.into_body()
				.collect()
				.await
				.expect("collect body")
				.to_bytes()
				.to_vec()
		}

		#[test]
		fn accept_encoding_negotiation_respects_q_zero() {
			assert!(accepts_encoding("gzip, deflate, br", "br"));
			assert!(accepts_encoding("gzip, deflate, br", "gzip"));
			assert!(accepts_encoding("BR;q=0.9, gzip;q=0.5", "br"));
			assert!(!accepts_encoding("br;q=0, gzip", "br"));
			assert!(accepts_encoding("br;q=0, gzip", "gzip"));
			assert!(!accepts_encoding("gzip;q=0.000", "gzip"));
		}

		#[test]
		fn if_none_match_weak_comparison_handles_lists_and_wildcard() {
			let etag = HeaderValue::from_static(r#"W/"0123456789abcdef""#);
			assert!(if_none_match_matches(
				&[r#"W/"0123456789abcdef""#.to_owned()],
				&etag
			));
			assert!(if_none_match_matches(
				&[r#""0123456789abcdef""#.to_owned()],
				&etag
			));
			assert!(if_none_match_matches(
				&[r#"W/"other", W/"0123456789abcdef""#.to_owned()],
				&etag
			));
			assert!(if_none_match_matches(&["*".to_owned()], &etag));
			assert!(!if_none_match_matches(
				&[r#"W/"different""#.to_owned()],
				&etag
			));
			assert!(!if_none_match_matches(&[String::new()], &etag));
			assert!(!if_none_match_matches(&[], &etag));
		}

		#[tokio::test]
		async fn spa_fallback_serves_precompressed_variants_when_present() {
			let dir = std::env::temp_dir().join(format!(
				"leptoskit-axum-spa-precompressed-{}",
				std::process::id()
			));
			let _ = std::fs::remove_dir_all(&dir);
			std::fs::create_dir_all(&dir).unwrap();
			std::fs::write(dir.join("index.html"), b"<html>raw</html>").unwrap();
			std::fs::write(dir.join("index.html.gz"), b"gz-bytes").unwrap();
			std::fs::write(dir.join("index.html.br"), b"br-bytes").unwrap();

			let fallback = service(dir.clone());
			let uri: Uri = "/settings/profile".parse().unwrap();

			let br = fallback
				.respond(SpaRequest {
					client_route: true,
					is_head: false,
					uri: uri.clone(),
					accept_encoding: Some("gzip, br".to_owned()),
					if_none_match: Vec::new(),
				})
				.await;
			assert_eq!(br.status(), StatusCode::OK);
			assert_eq!(br.headers().get(header::CONTENT_ENCODING).unwrap(), "br");
			assert_eq!(br.headers().get(header::CACHE_CONTROL).unwrap(), "no-cache");
			assert_eq!(br.headers().get(header::VARY).unwrap(), "accept-encoding");
			assert_eq!(br.headers().get(header::CONTENT_LENGTH).unwrap(), "8");
			let etag = br.headers().get(header::ETAG).unwrap().clone();
			assert_eq!(body_bytes(br).await, b"br-bytes");

			let gz = fallback
				.respond(SpaRequest {
					client_route: true,
					is_head: false,
					uri: uri.clone(),
					accept_encoding: Some("gzip, br;q=0".to_owned()),
					if_none_match: Vec::new(),
				})
				.await;
			assert_eq!(gz.status(), StatusCode::OK);
			assert_eq!(gz.headers().get(header::CONTENT_ENCODING).unwrap(), "gzip");
			assert_eq!(gz.headers().get(header::ETAG).unwrap(), &etag);
			assert_eq!(body_bytes(gz).await, b"gz-bytes");

			let raw = fallback
				.respond(SpaRequest {
					client_route: true,
					is_head: false,
					uri: uri.clone(),
					accept_encoding: None,
					if_none_match: Vec::new(),
				})
				.await;
			assert_eq!(raw.status(), StatusCode::OK);
			assert!(raw.headers().get(header::CONTENT_ENCODING).is_none());
			assert_eq!(raw.headers().get(header::CONTENT_LENGTH).unwrap(), "16");
			assert_eq!(raw.headers().get(header::ETAG).unwrap(), &etag);
			assert_eq!(body_bytes(raw).await, b"<html>raw</html>");

			let head = fallback
				.respond(SpaRequest {
					client_route: true,
					is_head: true,
					uri: uri.clone(),
					accept_encoding: Some("br".to_owned()),
					if_none_match: Vec::new(),
				})
				.await;
			assert_eq!(head.status(), StatusCode::OK);
			assert_eq!(head.headers().get(header::CONTENT_ENCODING).unwrap(), "br");
			assert_eq!(head.headers().get(header::CONTENT_LENGTH).unwrap(), "8");
			assert_eq!(head.headers().get(header::ETAG).unwrap(), &etag);
			assert!(body_bytes(head).await.is_empty());

			let not_modified = fallback
				.respond(SpaRequest {
					client_route: true,
					is_head: false,
					uri,
					accept_encoding: Some("br".to_owned()),
					if_none_match: vec![etag.to_str().unwrap().to_owned()],
				})
				.await;
			assert_eq!(not_modified.status(), StatusCode::NOT_MODIFIED);
			assert_eq!(not_modified.headers().get(header::ETAG).unwrap(), &etag);
			assert_eq!(
				not_modified.headers().get(header::CACHE_CONTROL).unwrap(),
				"no-cache"
			);
			assert!(body_bytes(not_modified).await.is_empty());

			let _ = std::fs::remove_dir_all(&dir);
		}

		#[tokio::test]
		async fn spa_fallback_revalidates_cache_when_index_changes_or_disappears() {
			let dir = std::env::temp_dir().join(format!(
				"leptoskit-axum-spa-revalidate-{}",
				std::process::id()
			));
			let _ = std::fs::remove_dir_all(&dir);
			std::fs::create_dir_all(&dir).unwrap();
			std::fs::write(dir.join("index.html"), b"<html>v1</html>").unwrap();

			let fallback = service(dir.clone());
			let uri: Uri = "/dashboard".parse().unwrap();

			let first = fallback
				.respond(SpaRequest {
					client_route: true,
					is_head: false,
					uri: uri.clone(),
					accept_encoding: None,
					if_none_match: Vec::new(),
				})
				.await;
			let first_etag = first.headers().get(header::ETAG).unwrap().clone();
			assert_eq!(body_bytes(first).await, b"<html>v1</html>");

			std::fs::write(dir.join("index.html"), b"<html>version-two</html>").unwrap();
			let second = fallback
				.respond(SpaRequest {
					client_route: true,
					is_head: false,
					uri: uri.clone(),
					accept_encoding: None,
					if_none_match: vec![first_etag.to_str().unwrap().to_owned()],
				})
				.await;
			assert_eq!(second.status(), StatusCode::OK);
			assert_ne!(second.headers().get(header::ETAG).unwrap(), &first_etag);
			assert_eq!(body_bytes(second).await, b"<html>version-two</html>");

			std::fs::remove_file(dir.join("index.html")).unwrap();
			let missing = fallback
				.respond(SpaRequest {
					client_route: true,
					is_head: false,
					uri,
					accept_encoding: None,
					if_none_match: Vec::new(),
				})
				.await;
			assert_eq!(missing.status(), StatusCode::NOT_FOUND);

			let _ = std::fs::remove_dir_all(&dir);
		}
	}
}

/// Runs the server until shutdown.
///
/// # Errors
///
/// Returns an error when the address is not an IP literal, or the server
/// fails to bind or serve.
pub async fn serve(options: ServeOptions) -> Result<(), ServeError> {
	let address = options.socket_address()?;
	serve_router(address, dev_router(&options)).await
}

/// Serves an app's own router on `address` until `SIGINT` or `SIGTERM`,
/// finishing the requests in flight first.
///
/// This is what [`serve`] does for the toolkit's router, for a server that
/// composes its own: leptos routes, server functions, and
/// [`static_files`] behind them. Containers stop a process with `SIGTERM`,
/// so a server that only waited for Ctrl-C would cut off whatever was in
/// flight on every deploy.
///
/// ```no_run
/// use leptoskit_axum::axum::Router;
/// use leptoskit_axum::axum::routing::get;
/// use leptoskit_axum::tokio;
///
/// #[tokio::main]
/// async fn main() -> Result<(), leptoskit_axum::ServeError> {
/// 	let app = Router::new().route("/", get(|| async { "hello" }));
/// 	leptoskit_axum::serve_router("127.0.0.1:3000".parse().expect("address"), app).await
/// }
/// ```
///
/// # Errors
///
/// Returns an error when the address cannot be bound or serving fails.
pub async fn serve_router(address: SocketAddr, router: Router) -> Result<(), ServeError> {
	serve_router_with(address, router, GracefulShutdown::immediate()).await
}

/// [`serve_router`] that stops the way `shutdown` says: see
/// [`serve_listener_with`].
///
/// # Errors
///
/// Returns an error when the address cannot be bound, serving fails, or the
/// grace period runs out.
pub async fn serve_router_with(
	address: SocketAddr,
	router: Router,
	shutdown: GracefulShutdown,
) -> Result<(), ServeError> {
	let listener = tokio::net::TcpListener::bind(address)
		.await
		.map_err(|source| ServeError::Bind { address, source })?;
	serve_listener_with(listener, router, shutdown).await
}

/// [`serve_router`] for a listener the caller has already bound: to report
/// the address before serving, to learn the port the OS picked for `:0`, or
/// to take a socket handed over by the service manager.
///
/// # Errors
///
/// Returns an error when serving fails.
pub async fn serve_listener(
	listener: tokio::net::TcpListener,
	router: Router,
) -> Result<(), ServeError> {
	serve_listener_with(listener, router, GracefulShutdown::immediate()).await
}

/// [`serve_listener`] that stops the way `shutdown` says, for a server
/// behind a load balancer.
///
/// Serving makes tokio the global [`any_spawner::Executor`], unless the app
/// chose another one first, so server rendering can spawn: leptos resources,
/// `leptoskit::query` caches, and live subscriptions all start tasks there.
///
/// Eligible dynamic responses are compressed on the fly through
/// [`compression_layer`]; responses that already carry `Content-Encoding`,
/// `Content-Range`, or `Content-Digest`, payloads smaller than
/// [`DEFAULT_MIN_COMPRESSION_BYTES`], and streaming or pre-compressed media
/// types pass through unchanged.
///
/// A handler that panics before it answers gets a `500` that says nothing
/// about the panic, and the connection stays open for the next request. One
/// that panics while its body streams has already sent its status, so the
/// response ends early instead.
///
/// When the signal arrives, the server:
///
/// 1. fails `shutdown`'s [`Readiness`], so `/readyz` answers `503`;
/// 2. keeps serving for the drain delay, while the load balancer notices;
/// 3. stops accepting connections, and finishes the requests in flight;
/// 4. after the grace period, returns an error without waiting for the rest,
///    which end with the process when `main` returns it.
///
/// ```no_run
/// use std::time::Duration;
///
/// use leptoskit_axum::GracefulShutdown;
/// use leptoskit_axum::Readiness;
/// use leptoskit_axum::axum::Router;
/// use leptoskit_axum::tokio;
///
/// #[tokio::main]
/// async fn main() -> Result<(), leptoskit_axum::ServeError> {
/// 	let readiness = Readiness::new();
/// 	let migrations = readiness.check("migrations");
/// 	let app = Router::new().merge(readiness.routes());
/// 	let listener = tokio::net::TcpListener::bind("0.0.0.0:3000")
/// 		.await
/// 		.expect("bind");
/// 	// ...run the migrations, then:
/// 	migrations.pass();
/// 	let shutdown = GracefulShutdown::new()
/// 		.readiness(&readiness)
/// 		.drain_delay(Duration::from_secs(5))
/// 		.grace_period(Duration::from_secs(20));
/// 	leptoskit_axum::serve_listener_with(listener, app, shutdown).await
/// }
/// ```
///
/// # Errors
///
/// Returns an error when serving fails, or
/// [`ServeError::GracePeriodElapsed`] when requests were still in flight
/// at the end of the grace period.
pub async fn serve_listener_with(
	listener: tokio::net::TcpListener,
	router: Router,
	shutdown: GracefulShutdown,
) -> Result<(), ServeError> {
	leptoskit_reactive::Executor::init_tokio();

	// Inside the performance monitor, so it counts the panic as an error.
	let router = router.layer(CatchPanicLayer::custom(panicked));

	#[cfg(feature = "apm")]
	let router = match leptoskit_apm::server::from_env()
		.map_err(|error| ServeError::Serve(error.to_string()))?
	{
		Some(config) => {
			leptoskit_apm::server::mount(router, config)
				.map_err(|error| ServeError::Serve(error.to_string()))?
				.0
		}
		None => router,
	};
	let router = router.layer(compression_layer());
	let GracefulShutdown {
		readiness,
		drain_delay,
		grace_period,
		signal,
	} = shutdown;
	let (closing, closed) = tokio::sync::oneshot::channel::<()>();
	let stop = async move {
		signal.await;

		if let Some(readiness) = &readiness {
			readiness.shut_down();
		}

		tokio::time::sleep(drain_delay).await;
		let _ = closing.send(());
	};
	let server = serve_connections(listener, router, stop);
	// The grace period starts when the listener closes. The sender only
	// drops unsent when the server has already finished, which wins the
	// race below anyway.
	let deadline = async move {
		match (closed.await, grace_period) {
			(Ok(()), Some(grace_period)) => tokio::time::sleep(grace_period).await,
			_ => std::future::pending().await,
		}
	};
	tokio::select! {
		() = server => Ok(()),
		() = deadline => {
			Err(ServeError::GracePeriodElapsed {
				grace_period: grace_period.unwrap_or_default(),
			})
		}
	}
}

/// The answer to a request whose handler panicked. What it panicked with can
/// quote the request, so it stays in the server's log.
fn panicked(_: Box<dyn std::any::Any + Send>) -> Response {
	(StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

/// How long a client has to send a request's headers.
///
/// For the first request the time starts when the server accepts the
/// connection. A connection that sends nothing, or never finishes that
/// request's headers, is closed when the time is up, so a handful of clients
/// can't hold every socket and file descriptor the server has without asking
/// for anything.
///
/// For the next request on an HTTP/1 connection the time starts again after
/// each answer. An HTTP/2 connection has no limit after its first request.
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// Initial HTTP/2 per-stream flow-control window (2 MiB).
const HTTP2_INITIAL_STREAM_WINDOW_SIZE: u32 = 2 * 1024 * 1024;
/// Initial HTTP/2 connection-level flow-control window (4 MiB).
const HTTP2_INITIAL_CONNECTION_WINDOW_SIZE: u32 = 4 * 1024 * 1024;
/// Maximum HTTP/2 frame payload size advertised to peers (64 KiB).
const HTTP2_MAX_FRAME_SIZE: u32 = 64 * 1024;

/// Accepts and serves connections until `stop` resolves, then stops
/// accepting and waits for the connections in flight to finish.
///
/// This is `axum::serve` with a timer: hyper only enforces
/// [`HEADER_READ_TIMEOUT`] with one, and `axum::serve` sets none. hyper's
/// limit starts once a connection turns out to speak HTTP/1, and HTTP/2 has
/// none, so the first request has a deadline here.
async fn serve_connections(
	listener: tokio::net::TcpListener,
	router: Router,
	stop: impl Future<Output = ()>,
) {
	use hyper::body::Incoming;
	use hyper_util::rt::TokioExecutor;
	use hyper_util::rt::TokioIo;
	use hyper_util::rt::TokioTimer;
	use hyper_util::server::conn::auto::Builder;
	use hyper_util::server::graceful::GracefulShutdown as Connections;
	use tower::ServiceExt as _;

	let mut builder = Builder::new(TokioExecutor::new());
	builder
		.http1()
		.timer(TokioTimer::new())
		.header_read_timeout(HEADER_READ_TIMEOUT);
	// The CONNECT protocol carries WebSockets over HTTP/2. Explicit 2 MiB
	// stream / 4 MiB connection windows and 64 KiB frames avoid RFC 9113's
	// small defaults on high-BDP links (`adaptive_window(true)` in hyper
	// resets both initial windows back to 65,535 bytes, so we keep explicit
	// windows instead of chaining it).
	builder
		.http2()
		.timer(TokioTimer::new())
		.initial_stream_window_size(Some(HTTP2_INITIAL_STREAM_WINDOW_SIZE))
		.initial_connection_window_size(Some(HTTP2_INITIAL_CONNECTION_WINDOW_SIZE))
		.max_frame_size(Some(HTTP2_MAX_FRAME_SIZE))
		.enable_connect_protocol();
	let connections = Connections::new();
	let mut stop = std::pin::pin!(stop);

	loop {
		let (stream, peer) = tokio::select! {
			accepted = listener.accept() => {
				match accepted {
					Ok(accepted) => accepted,
					Err(error) => {
						// A peer that gave up before the accept is not the
						// listener's fault; anything else (out of file
						// descriptors) is retried after a pause.
						if !matches!(
							error.kind(),
							std::io::ErrorKind::ConnectionRefused
								| std::io::ErrorKind::ConnectionAborted
								| std::io::ErrorKind::ConnectionReset
						) {
							tokio::time::sleep(Duration::from_secs(1)).await;
						}

						continue;
					}
				}
			}
			() = &mut stop => break,
		};
		let _ = stream.set_nodelay(true);
		let router = router.clone();
		let asked = Arc::new(AtomicBool::new(false));
		// hyper calls this as soon as it has read a request's headers. A tower
		// service would only run with the answer, which is a task of its own
		// on HTTP/2, so the deadline below could miss a request.
		let service = hyper::service::service_fn({
			let asked = Arc::clone(&asked);
			move |mut request: Request<Incoming>| {
				asked.store(true, Ordering::Relaxed);
				// `ConnectInfo` is attached so handlers can see the peer
				// address: the auth layer's per-IP rate limits read it, and
				// they silently do nothing when it is absent.
				request
					.extensions_mut()
					.insert(axum::extract::ConnectInfo(peer));
				router.clone().oneshot(request.map(Body::new))
			}
		});
		let connection = builder
			.serve_connection_with_upgrades(TokioIo::new(stream), service)
			.into_owned();
		let connection = connections.watch(connection);
		tokio::spawn(async move {
			let mut connection = std::pin::pin!(connection);
			let ended = tokio::time::timeout(HEADER_READ_TIMEOUT, &mut connection).await;

			// Returning without a request drops the connection, which closes it.
			if ended.is_err() && asked.load(Ordering::Relaxed) {
				let _ = connection.await;
			}
		});
	}

	drop(listener);
	connections.shutdown().await;
}

/// Errors from the server.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
	/// The configured bind address is not an IP address.
	#[error("invalid bind address `{address}`: expected an IP address such as 127.0.0.1")]
	InvalidAddress {
		/// The address as configured.
		address: String,
		/// The parse failure.
		source: AddrParseError,
	},
	/// The address could not be bound.
	#[error("could not bind {address}")]
	Bind {
		/// The address that failed.
		address: SocketAddr,
		/// The underlying IO error.
		source: std::io::Error,
	},
	/// Serving failed.
	#[error("serve failed: {0}")]
	Serve(String),
	/// Requests were still in flight when the grace period ran out, so the
	/// server stopped waiting for them.
	#[error(
		"stopped with requests still in flight: the {}s grace period ran out",
		grace_period.as_secs_f32()
	)]
	GracePeriodElapsed {
		/// The grace period that ran out.
		grace_period: Duration,
	},
}

/// Resolves on Ctrl-C or, on Unix, `SIGTERM`: the signals [`serve_listener`]
/// and [`GracefulShutdown::new`] stop on. Code that runs its own loop beside a
/// server can await it to stop the same way.
///
/// # Panics
///
/// Panics when the `SIGTERM` handler cannot be installed.
pub async fn shutdown_signal() {
	let ctrl_c = async {
		let _ = tokio::signal::ctrl_c().await;
	};
	#[cfg(unix)]
	let terminate = async {
		let _ = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
			.expect("install SIGTERM handler")
			.recv()
			.await;
	};
	#[cfg(not(unix))]
	let terminate = std::future::pending::<()>();
	tokio::select! {
		() = ctrl_c => {},
		() = terminate => {},
	}
}

#[cfg(test)]
mod tests {
	use super::is_content_hashed_asset;

	#[test]
	fn is_content_hashed_asset_classifies_hashed_and_unhashed_paths() {
		for hashed in [
			"/pkg/app.a1b2c3d4.wasm",
			"/pkg/app-0123456789abcdef.js",
			"/pkg/app.DEADBEEF.css",
			"/pkg/app.a1b2c3d4.js.map",
			"/pkg/app-deadbeef.min.js",
			"/assets/0123456789abcdef/pkg/app.js",
			"/site/assets/0123456789abcdef0123456789abcdef/style.css",
			"/assets/assets/0123456789abcdef/app.wasm",
			"/pkg/app.a1b2c3d4.wasm?v=1",
		] {
			assert!(
				is_content_hashed_asset(hashed),
				"expected {hashed} to be classified as content-hashed"
			);
		}

		for unhashed in [
			"",
			"/",
			"/index.html",
			"/pkg/app.js",
			"/pkg/app_bg.wasm",
			"/pkg/app.min.js",
			"/pkg/app-1234567.js",
			"/pkg/app-nothexzz.js",
			"/pkg/.a1b2c3d4.js",
			"/pkg/a1b2c3d4.js",
			"/pkg/app.a1b2c3d4.",
			"/assets/0123456789abcde/app.js",
			"/assets/0123456789abcdef/",
			"/assets/0123456789abcdef",
			"/settings/profile",
		] {
			assert!(
				!is_content_hashed_asset(unhashed),
				"expected {unhashed} to be classified as unhashed"
			);
		}
	}
}
