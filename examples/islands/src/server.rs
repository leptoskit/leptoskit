//! The server's routes: every page rendered by leptoskit, the built site
//! behind them, and the limits that keep one bad request from costing more
//! than one request's worth of time and memory.
//!
//! Everything here comes through `leptoskit::server`: `axum`, `tower`,
//! `tower_http`, and `leptoskit_web`'s Axum integration are re-exported there,
//! so the example has no server dependency of its own.

use std::net::SocketAddr;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use leptoskit::server::LeptoskitRoutes;
use leptoskit::server::axum::BoxError;
use leptoskit::server::axum::Router;
use leptoskit::server::axum::error_handling::HandleErrorLayer;
use leptoskit::server::axum::http::StatusCode;
use leptoskit::server::axum::routing::get;
use leptoskit::server::tower::ServiceBuilder;
use leptoskit::server::tower::limit::GlobalConcurrencyLimitLayer;
use leptoskit::server::tower_http::limit::RequestBodyLimitLayer;
use leptoskit::server::tower_http::timeout::TimeoutLayer;
use leptoskit::web::ShellOptions;
use leptoskit::web::SsrOptions;

/// How long a render or server function may take before the client gets a
/// `408` instead of a connection held open.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The largest request body a server function may read. Island props and
/// form posts are small; this is far above any of them.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

/// How many requests may be in flight at once. Past it, the server answers
/// `503` immediately rather than queueing work it cannot finish in time.
pub const MAX_IN_FLIGHT: usize = 512;

/// Server runtime configuration read from the `LEPTOSKIT_*` / `LEPTOS_*`
/// environment variables set by `leptoskit dev` and `leptoskit serve`.
#[derive(Clone, Debug)]
pub struct ServerConfig {
	/// Client bundle loader options (`output_name`, `site_pkg_dir`, `islands`).
	pub shell: ShellOptions,
	/// Directory containing built static files (wasm, js, stylesheets).
	pub site_root: PathBuf,
	/// TCP address the server listens on.
	pub site_addr: SocketAddr,
}

impl ServerConfig {
	/// Reads server configuration from `LEPTOSKIT_*` (falling back to legacy
	/// `LEPTOS_*`) environment variables.
	#[must_use]
	pub fn from_env() -> Self {
		let mut shell = ShellOptions::from_env().islands(true);

		if std::env::var_os("LEPTOSKIT_OUTPUT_NAME").is_none()
			&& std::env::var_os("LEPTOS_OUTPUT_NAME").is_none()
		{
			"islands_example".clone_into(&mut shell.output_name);
		}
		let site_root = std::env::var("LEPTOSKIT_SITE_ROOT")
			.or_else(|_| std::env::var("LEPTOS_SITE_ROOT"))
			.map_or_else(|_| PathBuf::from("target/site"), PathBuf::from);
		let site_addr = std::env::var("LEPTOSKIT_SITE_ADDR")
			.or_else(|_| std::env::var("LEPTOS_SITE_ADDR"))
			.ok()
			.and_then(|addr| addr.parse().ok())
			.unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], 3000)));
		Self {
			shell,
			site_root,
			site_addr,
		}
	}
}

/// Renders the `/` and `/lab` island routes, answers the load balancer at
/// `/_leptoskit/health`, and serves anything else from `site_root`: the wasm,
/// its chunks, and the stylesheet. Every request is [`bounded`].
pub fn router(options: ShellOptions, site_root: &Path) -> Router {
	let ssr = SsrOptions::new(options.islands(true)).timeout(REQUEST_TIMEOUT);
	let app = Router::new()
		.route("/_leptoskit/health", get(|| async { "ok" }))
		.leptoskit_routes(ssr.clone(), ["/"], crate::app::notes_page)
		.leptoskit_routes(ssr, ["/lab"], crate::app::lab_page)
		.fallback_service(leptoskit::server::static_files(site_root));
	bounded(app)
}

/// Bounds every request of `router`: by [`REQUEST_TIMEOUT`], by
/// [`MAX_BODY_BYTES`] on the body stream itself (so the cap holds for leptos
/// server functions, which read the body without axum's extractors), and by
/// [`MAX_IN_FLIGHT`] with load shedding.
///
/// axum applies a router layer to each route separately, so the in-flight
/// limit is a [`GlobalConcurrencyLimitLayer`]: one semaphore shared by every
/// route, rather than [`MAX_IN_FLIGHT`] permits per route.
pub fn bounded(router: Router) -> Router {
	router
		.layer(TimeoutLayer::with_status_code(
			StatusCode::REQUEST_TIMEOUT,
			REQUEST_TIMEOUT,
		))
		.layer(RequestBodyLimitLayer::new(MAX_BODY_BYTES))
		.layer(
			ServiceBuilder::new()
				.layer(HandleErrorLayer::new(|_: BoxError| async {
					StatusCode::SERVICE_UNAVAILABLE
				}))
				.load_shed()
				.layer(GlobalConcurrencyLimitLayer::new(MAX_IN_FLIGHT)),
		)
}
