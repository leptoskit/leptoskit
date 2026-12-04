//! Web SSR entrypoint. Application UI and backend handlers live in their
//! crates.
//!
//! Everything the server is built from comes through `leptoskit::server`:
//! `axum`, `tokio`, and `LeptoskitRoutes` are re-exported there, so this
//! package depends on `leptoskit` alone.

use __CRATE___app::routes;
use __CRATE___app::shell;
use leptoskit::server::GracefulShutdown;
use leptoskit::server::LeptoskitRoutes as _;
use leptoskit::server::Readiness;
use leptoskit::server::tokio;
use leptoskit::web::ShellOptions;
use leptoskit::web::SsrOptions;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
	// `leptoskit rpc spec` and `leptoskit rpc generate` run this binary with
	// `LEPTOSKIT_RPC_SPEC_OUT` set to read the published API: this writes it
	// there and exits, before anything below reads configuration or binds a
	// port. Otherwise it checks that no two functions share a route.
	leptoskit::rpc::spec::export_if_requested();

	let mut shell_options = ShellOptions::from_env();
	if std::env::var_os("LEPTOSKIT_OUTPUT_NAME").is_none()
		&& std::env::var_os("LEPTOS_OUTPUT_NAME").is_none()
	{
		shell_options.output_name = "__CRATE___app".into();
	}

	let site_root = std::env::var("LEPTOSKIT_SITE_ROOT")
		.or_else(|_| std::env::var("LEPTOS_SITE_ROOT"))
		.unwrap_or_else(|_| "dist".to_owned());
	let address: std::net::SocketAddr = std::env::var("LEPTOSKIT_SITE_ADDR")
		.or_else(|_| std::env::var("LEPTOS_SITE_ADDR"))
		.unwrap_or_else(|_| "127.0.0.1:3000".to_owned())
		.parse()?;
	let package_dir = format!("{site_root}/{}", shell_options.site_pkg_dir);
	let assets_dir = format!("{site_root}/assets");
	let ssr = SsrOptions::new(shell_options);
	// `/readyz` answers 200 once every check passes, so a load balancer only
	// sends traffic to an instance that can serve it. Add a check with
	// `readiness.check("name")` for work that has to finish first.
	let readiness = Readiness::new();
	let routes = leptoskit_router::ssr::route_listings(routes::axum_route_list());
	// The built files are served with their precompressed brotli and gzip
	// copies when the browser accepts them.
	let app = __CRATE___backend::router()
		.nest_service(
			"/pkg",
			leptoskit::server::static_files(package_dir.as_ref()),
		)
		.nest_service(
			"/assets",
			leptoskit::server::static_files(assets_dir.as_ref()),
		)
		.leptoskit_routes(ssr, routes, shell)
		.merge(readiness.routes());
	let listener = tokio::net::TcpListener::bind(address).await?;

	println!("listening on http://{address}");
	// Serves until Ctrl-C or the SIGTERM a container runtime sends. Then
	// `/readyz` fails, and after a few seconds for the load balancer to
	// notice, the server stops accepting and finishes the requests in flight.
	let shutdown = GracefulShutdown::new().readiness(&readiness);
	leptoskit::server::serve_listener_with(listener, app, shutdown).await?;

	Ok(())
}
