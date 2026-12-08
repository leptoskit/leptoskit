//! The console's routes: every page rendered on the server, the client's
//! Wasm and its loader, and the two faces the design uses.
//!
//! The pages sit beside the control plane's routes and are layered the same
//! way (`super::router`), the session layer inside the OAuth provider's, so
//! a page reads the same session an operation would. Rendering reads
//! sign-in and the device flow in process through those layers' request
//! extensions.

use std::path::PathBuf;

use leptoskit::server::LeptoskitRoutes as _;
use leptoskit::server::axum::Router;
use leptoskit::server::axum::body::Body;
use leptoskit::server::axum::http::HeaderValue;
use leptoskit::server::axum::http::Request;
use leptoskit::server::axum::http::header;
use leptoskit::server::axum::response::IntoResponse;
use leptoskit::server::axum::routing::get;
use leptoskit::server::render_app_async_with_parts;
use leptoskit::web::ShellOptions;
use leptoskit::web::SsrOptions;

use crate::app::render_ssr;
use crate::routes;
use crate::style;

/// Where the client's files are served from: under `/_leptoskit/`, which no
/// organisation slug can start with.
pub const PKG_PATH: &str = "_leptoskit/pkg";

/// The client library's name: the stem of `pkg/leptoskit_cloud_app.js`.
pub const OUTPUT_NAME: &str = "leptoskit_cloud_app";

// The faces and the mark are the website's (`docs/src/assets/`), copied
// into the crate so it packages on its own; a test keeps the copies the
// same as the website's.
const MONO: &[u8] = include_bytes!("../../assets/fonts/SkribbleMonoPlayful-Latin.woff2");
const HAND: &[u8] = include_bytes!("../../assets/fonts/SkribbleNotoSketch-Latin.woff2");
/// The full faces, for every character past the Latin cut: names such as
/// "Zoë", the pound and euro signs, minus signs. Fetched only when a page
/// has one (`style::fonts_css`'s `unicode-range`).
const MONO_FULL: &[u8] = include_bytes!("../../assets/fonts/SkribbleMonoPlayful-Regular.woff2");
const HAND_FULL: &[u8] = include_bytes!("../../assets/fonts/SkribbleNotoSketch-Regular.woff2");
/// The brand's own mark.
const FAVICON: &[u8] = include_bytes!("../../assets/favicon.svg");

/// The crate's copies of the website's files, by the website's name.
#[cfg(test)]
const COPIES: [(&str, &[u8]); 5] = [
	("fonts/skribble/SkribbleMonoPlayful-Latin.woff2", MONO),
	("fonts/skribble/SkribbleNotoSketch-Latin.woff2", HAND),
	("fonts/skribble/SkribbleMonoPlayful-Regular.woff2", MONO_FULL),
	("fonts/skribble/SkribbleNotoSketch-Regular.woff2", HAND_FULL),
	("mark.svg", FAVICON),
];

/// The SSR shell options the console renders with.
#[must_use]
pub fn options() -> SsrOptions {
	SsrOptions::new(ShellOptions::new(OUTPUT_NAME).site_pkg_dir(PKG_PATH))
}

/// The console's routes, unlayered: the binary layers them with the rest of
/// its own routes (`super::router`). `site` holds the client build's
/// `pkg/`; without one, pages render but don't hydrate.
pub fn routes(site: Option<PathBuf>) -> Router {
	let options = options();
	// The not-found page's catch-all can't sit beside `/{org}` in axum's
	// route table, so any address no page claims falls back to rendering,
	// and the router answers it with the not-found page and a 404.
	let pages: Vec<String> = routes::axum_route_list()
		.iter()
		.map(|path| axum_path(path))
		.filter(|path| !path.contains("{*"))
		.collect();
	let fallback_options = options.clone();
	let fallback = move |request: Request<Body>| {
		let options = fallback_options.clone();
		async move {
			let (parts, _) = request.into_parts();
			render_app_async_with_parts(options, parts, || {}, render_ssr).await
		}
	};
	let mut router = Router::new()
		.leptoskit_routes(
			options,
			leptoskit_router::ssr::route_listings(pages),
			render_ssr,
		)
		.fallback(fallback)
		.route(style::FAVICON_PATH, get(|| async { favicon() }))
		.route(
			&format!("{}/{}", style::FONT_PATH, style::MONO_FONT),
			get(|| async { font(MONO) }),
		)
		.route(
			&format!("{}/{}", style::FONT_PATH, style::SKETCH_FONT),
			get(|| async { font(HAND) }),
		)
		.route(
			&format!("{}/{}", style::FONT_PATH, style::MONO_FONT_FULL),
			get(|| async { font(MONO_FULL) }),
		)
		.route(
			&format!("{}/{}", style::FONT_PATH, style::SKETCH_FONT_FULL),
			get(|| async { font(HAND_FULL) }),
		);

	if let Some(site) = site {
		router = router.nest_service(
			&format!("/{PKG_PATH}"),
			leptoskit::server::static_files(&site.join("pkg")),
		);
	}

	router.layer(leptoskit::server::axum::middleware::map_response(
		private_pages,
	))
}

/// Marks every rendered page `private, no-store`: a page carries the signed-in
/// person's data (their organisations, and on the billing page its usage and
/// cap) in the query results it streams, so no shared cache may keep it.
/// Fonts and the client build keep their own caching.
///
/// A page also carries what keeps it a page of this console's: no site may
/// frame it, a browser reads it as HTML only, and it tells no other site its
/// address.
async fn private_pages(
	mut response: leptoskit::server::axum::response::Response,
) -> leptoskit::server::axum::response::Response {
	if super::pages::is_html(&response) {
		let headers = response.headers_mut();
		headers.insert(
			header::CACHE_CONTROL,
			HeaderValue::from_static("private, no-store"),
		);
		headers
			.entry(header::REFERRER_POLICY)
			.or_insert(HeaderValue::from_static("no-referrer"));
	}

	super::pages::refuse_framing(response).await
}

/// `path` with each `:name` segment written `{name}`, as axum 0.8 captures
/// them.
fn axum_path(path: &str) -> String {
	path.split('/')
		.map(|segment| {
			segment
				.strip_prefix(':')
				.map_or_else(|| segment.to_owned(), |name| format!("{{{name}}}"))
		})
		.collect::<Vec<_>>()
		.join("/")
}

fn font(bytes: &'static [u8]) -> impl IntoResponse {
	(
		[
			(header::CONTENT_TYPE, HeaderValue::from_static("font/woff2")),
			(
				header::CACHE_CONTROL,
				HeaderValue::from_static("public, max-age=31536000, immutable"),
			),
		],
		bytes,
	)
}

/// The console's mark, linked by [`render_ssr`] and served whether or not a
/// client build is installed.
fn favicon() -> impl IntoResponse {
	(
		[
			(
				header::CONTENT_TYPE,
				HeaderValue::from_static("image/svg+xml"),
			),
			// A day, not the fonts' year: the bytes change with a deploy,
			// while the address stays the same.
			(
				header::CACHE_CONTROL,
				HeaderValue::from_static("public, max-age=86400"),
			),
		],
		FAVICON,
	)
}

#[cfg(test)]
mod tests {
	use super::axum_path;

	#[test]
	fn captures_are_written_for_axum() {
		assert_eq!(axum_path("/:org"), "/{org}");
		assert_eq!(axum_path("/:org/:project/new"), "/{org}/{project}/new");
		assert_eq!(axum_path("/sign-in/email"), "/sign-in/email");
		assert_eq!(axum_path("/{*path}"), "/{*path}");
		assert_eq!(axum_path("/"), "/");
	}

	/// The crate's faces and mark are the website's: a change there is
	/// copied here. Outside the repository (a packaged crate) there's
	/// nothing to compare with.
	#[test]
	fn copies_match_the_website() {
		let docs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/src/assets");
		if !docs.is_dir() {
			return;
		}

		for (name, copy) in super::COPIES {
			let original = std::fs::read(docs.join(name)).expect(name);
			assert!(
				original == copy,
				"crates/leptoskit_cloud_app/assets differs from docs/src/assets/{name}: copy it over"
			);
		}
	}
}
