//! The broker serves the public site, real documentation, console and API.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use axum::Router;
use axum::extract::Request;
use axum::http::HeaderValue;
use axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN;
use axum::http::header::CONTENT_SECURITY_POLICY;
use axum::middleware::Next;
use axum::response::Html;
use axum::response::Redirect;
use axum::response::Response;
use axum::routing::get;
use leptoskit::reactive::Owner;
use leptoskit::web::HtmlElement;
use leptoskit::web::RawHtml;
use leptoskit::web::html;
use tower_http::services::ServeDir;
use tower_http::services::ServeFile;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::landing::Mode;

/// Assemble one same-origin site. Missing docs fail before accepting traffic.
pub fn router(api: Router, assets: &Path, docs: &Path, origin: &str) -> Result<Router> {
	for file in [
		"index.html",
		"console/index.html",
		"bootstrap.js",
		"pkg/leptoskit_app.js",
		"pkg/leptoskit_app_bg.wasm",
		SPLIT_LOADER,
		SPLIT_MANIFEST,
		"landing.css",
		"landing.mjs",
		"play/index.html",
		"play/playground.mjs",
		"play/frame.html",
		"play/frame.mjs",
		"playground.css",
		"console.css",
		"rive/rive.js",
		"rive/rive.wasm",
		"rive/brand.riv",
	] {
		ensure!(
			assets.join(file).is_file(),
			"missing website asset {file}; build the complete site first"
		);
	}

	for file in split_chunks(assets)? {
		ensure!(
			assets.join(&file).is_file(),
			"missing website asset {file}; build the complete site first"
		);
	}
	for file in [
		"index.html",
		"guide/01-installation.html",
		"guide/41-leptoskit-cloud.html",
		"schema.json",
		"llms.txt",
		"llms-full.txt",
		"_leptoskit/theme.js",
		"_leptoskit/site.js",
		"_leptoskit/site.css",
		"_leptoskit/search.json",
		"theme/skribble.css",
		"assets/fonts/skribble/SkribbleNotoSketch-Regular.woff2",
		"assets/fonts/skribble/SkribbleMonoPlayful-Regular.woff2",
		"assets/fonts/skribble/SkribbleMonoPlayful-Bold.woff2",
		"_leptoskit/generated/card-1.svg",
		"_leptoskit/generated/brand-mint.svg",
	] {
		ensure!(
			docs.join(file).is_file(),
			"missing documentation {file}; package the docs before serving"
		);
	}
	let landing: Arc<str> = landing_html(origin, Mode::Hosted).into();
	let console = ServeFile::new(assets.join("console/index.html"))
		.precompressed_br()
		.precompressed_gzip();
	Ok(api
		.route("/play", get(|| async { Redirect::permanent("/play/") }))
		.route_service(
			"/play/",
			ServeFile::new(assets.join("play/index.html"))
				.precompressed_br()
				.precompressed_gzip(),
		)
		.route(
			"/play/frame.html",
			get(|| async {
				(
					[(
						CONTENT_SECURITY_POLICY,
						"default-src 'none'; script-src 'self' blob: 'wasm-unsafe-eval'; \
							 style-src 'unsafe-inline'; connect-src 'none'; img-src data: blob:; \
							 base-uri 'none'; form-action 'none'; frame-ancestors 'self'",
					)],
					Html(include_str!("../web/play-frame.html")),
				)
			}),
		)
		.route(
			"/play/frame.mjs",
			get(|| async {
				(
					[
						("content-type", "text/javascript"),
						("access-control-allow-origin", "*"),
					],
					include_str!("../web/play-frame.mjs"),
				)
			}),
		)
		.route(
			"/",
			get(move || {
				let html = Arc::clone(&landing);
				async move { Html(html.to_string()) }
			}),
		)
		.route(
			"/console",
			get(|| async { Redirect::permanent("/console/") }),
		)
		.route_service("/console/", console)
		.route_service(
			"/llms.txt",
			ServeFile::new(docs.join("llms.txt"))
				.precompressed_br()
				.precompressed_gzip(),
		)
		.route_service(
			"/llms-full.txt",
			ServeFile::new(docs.join("llms-full.txt"))
				.precompressed_br()
				.precompressed_gzip(),
		)
		.route("/docs", get(|| async { Redirect::permanent("/docs/") }))
		.nest_service(
			"/docs/",
			ServeDir::new(docs)
				.precompressed_br()
				.precompressed_gzip()
				.not_found_service(not_found_handler(docs)),
		)
		.fallback_service(
			ServeDir::new(assets)
				.precompressed_br()
				.precompressed_gzip()
				.not_found_service(not_found_handler(docs)),
		)
		.layer(SetResponseHeaderLayer::if_not_present(
			axum::http::header::VARY,
			HeaderValue::from_static("accept-encoding"),
		))
		.layer(axum::middleware::from_fn_with_state(
			Arc::<str>::from(origin.trim_end_matches('/')),
			played_example_headers,
		))
		.layer(SetResponseHeaderLayer::if_not_present(
			CONTENT_SECURITY_POLICY,
			HeaderValue::from_str(&format!(
				"default-src 'self'; connect-src 'self' {}; script-src 'self' 'wasm-unsafe-eval'; \
				 style-src 'self' 'unsafe-inline'; img-src 'self' {}; frame-ancestors 'none'; \
				 base-uri 'none'; object-src 'none'",
				crate::playground::SERVICE,
				HOSTED_IMAGES,
			))?,
		)))
}

fn not_found_handler(docs: &Path) -> axum::routing::MethodRouter {
	let body: Arc<str> = std::fs::read_to_string(docs.join("404.html"))
		.unwrap_or_else(|_| "Not found".to_owned())
		.into();
	get(move || {
		let html = Arc::clone(&body);
		async move { (axum::http::StatusCode::NOT_FOUND, Html(html.to_string())) }
	})
}

/// Where the docs' images are hosted, outside the repository: the book's
/// screenshots and the AppKit renders its players switch to.
const HOSTED_IMAGES: &str = "https://f002.backblazeb2.com";

/// Where the book's players load the examples' web builds from.
const PLAYED_EXAMPLES: &str = "/docs/play/";

/// Builds the CSP for a played example running in a sandboxed frame.
/// WebKit evaluates `'self'` against the frame's opaque (`null`) origin when
/// `allow-same-origin` is absent, so the serving origin is also named
/// explicitly for same-origin fetches (such as the `.wasm` module).
fn played_example_policy(origin: &str) -> String {
	format!(
		"default-src 'self' {origin}; connect-src 'self' {origin}; \
		 script-src 'self' {origin} 'wasm-unsafe-eval'; style-src 'self' {origin} 'unsafe-inline'; \
		 img-src 'self' data: blob: {origin}; frame-ancestors 'self'; base-uri 'self'; \
		 object-src 'none'"
	)
}

/// Gives played examples their own policy. A frame without
/// `allow-same-origin` has an opaque origin, so its scripts and module load
/// from this one as cross-origin requests, which need CORS; the files are the
/// public build, so any origin may read them.
async fn played_example_headers(
	axum::extract::State(origin): axum::extract::State<Arc<str>>,
	request: Request,
	next: Next,
) -> Response {
	let played = request.uri().path().starts_with(PLAYED_EXAMPLES);
	let host_origin = played
		.then(|| {
			request
				.headers()
				.get(axum::http::header::HOST)
				.and_then(|value| value.to_str().ok())
				.map(|host| {
					let scheme = if origin.starts_with("http://") {
						"http"
					} else {
						"https"
					};
					format!("{scheme}://{host}")
				})
		})
		.flatten();
	let mut response = next.run(request).await;

	if played {
		let allowed = match host_origin {
			Some(host) if host != origin.as_ref() => format!("{origin} {host}"),
			_ => origin.to_string(),
		};
		let headers = response.headers_mut();
		if let Ok(policy) = HeaderValue::from_str(&played_example_policy(&allowed)) {
			headers.insert(CONTENT_SECURITY_POLICY, policy);
		}
		headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
	}

	response
}

/// The chunk loader `leptoskit build` writes beside a split client. The
/// console loads as a chunk of its own, so it cannot start without it.
const SPLIT_LOADER: &str = "pkg/__wasm_split.______________________.js";

/// The split client's manifest: each lazy entry point and the chunk files,
/// by stem, that it loads.
const SPLIT_MANIFEST: &str = "pkg/__wasm_split_manifest.json";

/// Every chunk file the split manifest in `assets` names, relative to
/// `assets`.
fn split_chunks(assets: &Path) -> Result<Vec<String>> {
	let manifest = std::fs::read(assets.join(SPLIT_MANIFEST))
		.with_context(|| format!("could not read {SPLIT_MANIFEST}"))?;
	let manifest: BTreeMap<String, Vec<String>> =
		serde_json::from_slice(&manifest).with_context(|| format!("invalid {SPLIT_MANIFEST}"))?;
	Ok(manifest
		.into_values()
		.flatten()
		.map(|stem| format!("pkg/{stem}.wasm"))
		.collect())
}

/// The ASCII subsets of the book's fonts that the landing page draws with;
/// `landing.css` names the same files in its `@font-face` rules.
pub const LANDING_FONTS: [&str; 2] = [
	"/docs/assets/fonts/skribble/SkribbleNotoSketch-Latin.woff2",
	"/docs/assets/fonts/skribble/SkribbleMonoPlayful-Latin.woff2",
];

/// Server-rendered builder components remain readable without JavaScript.
/// The hosted broker renders the pilot page; the public-only packager renders
/// [`Mode::Public`] so the static artifact offers no console or account
/// action its absent backend could not honor.
/// The preview image a shared link to the landing page shows, the docs'
/// own (`docs/site/src/lib.rs` sets it there).
pub(crate) const SOCIAL_IMAGE: &str = "https://f002.backblazeb2.com/file/leptoskit/docs/social.png";

fn open_graph(property: &'static str, content: impl Into<String>) -> HtmlElement {
	html::meta()
		.attr("property", property)
		.attr("content", content)
}

pub fn landing_html(origin: &str, mode: Mode) -> String {
	let owner = Owner::new();
	let html = owner.with(|| {
		// A tab or a search result says what it is before the slogan does.
		let title = "leptoskit: one Rust codebase for web, mobile and desktop apps";
		let description = "Build interfaces, typed backends, databases and deployments in one \
		                   Rust codebase. Real native widgets. Your choice of cloud.";
		let body = leptoskit::web::render_element_to_string(crate::landing::screen(mode));
		let page = html::html()
			.attr("lang", "en")
			.child(
				html::head()
					.child(html::meta().attr("charset", "utf-8"))
					.child(
						html::meta()
							.attr("name", "viewport")
							.attr("content", "width=device-width, initial-scale=1"),
					)
					.child(
						html::meta()
							.attr("name", "description")
							.attr("content", description),
					)
					.child(
						html::meta()
							.attr("name", "color-scheme")
							.attr("content", "light dark"),
					)
					.child(html::script().attr("src", "/docs/_leptoskit/theme.js"))
					// The theme button needs the page's script; without it the
					// page follows the system's setting and offers no button.
					.child(html::noscript().raw_html(RawHtml::trusted(
						"<style>#nav-theme,#nav-lettering,#hero-install-copy,#demo-increment{display:none!important}#site #preview-nojs{display:block!important}#preview-try{display:none!important}</style>",
					)))
					.child(html::title().text(title))
					.child(
						html::link()
							.attr("rel", "canonical")
							.attr("href", format!("{}/", origin.trim_end_matches('/'))),
					)
					// The most shared address gets the same preview card as
					// every docs page.
					.child(open_graph("og:type", "website"))
					.child(open_graph("og:site_name", "leptoskit"))
					.child(open_graph("og:title", title))
					.child(open_graph("og:description", description))
					.child(open_graph(
						"og:url",
						format!("{}/", origin.trim_end_matches('/')),
					))
					.child(open_graph("og:image", SOCIAL_IMAGE))
					.child(
						html::meta()
							.attr("name", "twitter:card")
							.attr("content", "summary_large_image"),
					)
					.child(
						html::link()
							.attr("rel", "icon")
							.attr("href", "/docs/assets/mark.svg"),
					)
					// The page's lettering is small subsets of the book's fonts,
					// fetched beside the stylesheets so text draws in its own
					// hand on the first paint.
					.children(LANDING_FONTS.map(|font| {
						html::link()
							.attr("rel", "preload")
							.attr("href", font)
							.attr("as", "font")
							.attr("type", "font/woff2")
							.attr("crossorigin", "")
					}))
					.child(
						html::link()
							.attr("rel", "stylesheet")
							.attr("href", "/docs/theme/skribble.css"),
					)
					.child(
						html::link()
							.attr("rel", "stylesheet")
							.attr("href", "/landing.css"),
					)
					.child(
						html::script()
							.attr("type", "module")
							.attr("src", "/landing.mjs"),
					),
			)
			.child(
				html::body().raw_html(RawHtml::trusted(body)),
			);
		format!("<!doctype html>{}", page.to_html_string())
	});
	owner.dispose();
	html
}
