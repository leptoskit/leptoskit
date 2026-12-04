//! Web SSR entrypoint. Application UI and backend handlers live in their
//! crates.
//!
//! Everything the server is built from comes through `leptoskit::server`:
//! `axum`, `tokio`, and `LeptoskitRoutes` are re-exported there, so this
//! package depends on `leptoskit` alone.

use std::net::SocketAddr;

use arena_app::shell;
use leptoskit::server::LeptoskitRoutes as _;
use leptoskit::server::tokio;
use leptoskit::web::ShellOptions;
use leptoskit::web::SsrOptions;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
	let mut shell_options = ShellOptions::from_env();
	shell_options.output_name = "arena_app".to_owned();

	let site_root = std::env::var("LEPTOSKIT_SITE_ROOT")
		.or_else(|_| std::env::var("LEPTOS_SITE_ROOT"))
		.unwrap_or_else(|_| "dist".to_owned());
	let address: SocketAddr = std::env::var("LEPTOSKIT_SITE_ADDR")
		.or_else(|_| std::env::var("LEPTOS_SITE_ADDR"))
		.unwrap_or_else(|_| "127.0.0.1:3000".to_owned())
		.parse()?;

	let package_dir = format!("{site_root}/{}", shell_options.site_pkg_dir);
	let assets_dir = format!("{site_root}/assets");
	let ssr = SsrOptions::new(shell_options);

	// The built files are served with their precompressed brotli and gzip
	// copies when the browser accepts them.
	let app = arena_backend::router()
		.nest_service(
			"/pkg",
			leptoskit::server::static_files(package_dir.as_ref()),
		)
		.nest_service(
			"/assets",
			leptoskit::server::static_files(assets_dir.as_ref()),
		)
		.leptoskit_routes(ssr, ["/"], shell);
	let listener = tokio::net::TcpListener::bind(address).await?;

	println!("listening on http://{address}");
	// Serves until Ctrl-C or the SIGTERM a container runtime sends, finishing
	// the requests in flight first.
	leptoskit::server::serve_listener(listener, app).await?;

	Ok(())
}
