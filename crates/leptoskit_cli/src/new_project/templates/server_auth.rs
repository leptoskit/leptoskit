//! Web SSR entrypoint. Application UI and backend handlers live in their
//! crates.
//!
//! Everything the server is built from comes through `leptoskit::server`:
//! `axum`, `tokio`, and `LeptoskitRoutes` are re-exported there, so this
//! package depends on `leptoskit` alone.

mod sign_in;

use __CRATE___app::routes;
use __CRATE___app::shell;
use leptoskit::rpc::server::Roles;
use leptoskit::server::GracefulShutdown;
use leptoskit::server::LeptoskitRoutes as _;
use leptoskit::server::Readiness;
use leptoskit::server::tokio;
use leptoskit::web::ShellOptions;
use leptoskit::web::SsrOptions;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
	// Release verification reads this executable's checkpoint without starting
	// the application. No database URL, sign-in keys, or port is needed.
	if leptoskit::db::export_migration_contract_if_requested(
		__CRATE___db::MIGRATIONS,
		__CRATE___db::MIGRATION_SCHEMA,
	)? {
		return Ok(());
	}

	// `leptoskit rpc spec` and `leptoskit rpc generate` run this binary with
	// `LEPTOSKIT_RPC_SPEC_OUT` set to read the published API: this writes it
	// there and exits, before anything below reads configuration, opens the
	// database, loads the sign-in keys or binds a port. Otherwise it checks
	// that no two operations share a route.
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

	// `--role` (or `LEPTOSKIT_ROLE`) picks which parts of the app this
	// process runs, every one unless it says: `web` serves the pages, the
	// API and sign-in, and `live` the live socket. `worker` and `capture` are
	// for the job workers and replication capture once the app has them, so
	// one binary can run as any part of a larger deployment.
	let roles = Roles::from_env_and_args()?;
	let package_dir = format!("{site_root}/{}", shell_options.site_pkg_dir);
	let assets_dir = format!("{site_root}/assets");
	let ssr = SsrOptions::new(shell_options);
	// `/readyz` answers 200 once every check passes, so a load balancer only
	// sends traffic to an instance that can serve it. It checks only what
	// this process runs.
	let readiness = Readiness::new();
	let migrated = readiness.check("migrations");
	let live_ready = roles.live().then(|| readiness.check("live"));
	// The database, migrated before the first request.
	let url = __DATABASE_URL__;

	let db = leptoskit::db::Db::connect(&url).await?;

	for name in db
		.migrate_startup(__CRATE___db::MIGRATIONS, __CRATE___db::MIGRATION_SCHEMA)
		.await?
	{
		println!("applied migration {name}");
	}

	migrated.pass();

	// Sign-in, from `[auth]` in leptoskit.toml. Each new account gets a
	// `User` row.
	let auth = sign_in::service::<__CRATE___db::User>(&db)?;

	// The queries and mutations in `__CRATE___shared`, each run as whoever
	// signed in, so the tables' policies apply: `POST {path}/<name>`
	// (`/rpc` by default, with the JSON routes also kept on `/api`), and the
	// live socket at `[rpc].live_path`, or `{path}/live`, where a screen or
	// a generated client subscribes to a query and receives every change to
	// its result. Once `[auth] origin` names the site, the socket refuses
	// pages from anywhere else; native apps, which send no `Origin`, sign in
	// with a token.
	let rpc = leptoskit::config::LeptoskitConfig::from_toml(
		include_str!("../leptoskit.toml"),
		std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
	)?
	.rpc;
	let operations = __CRATE___backend::operations(db.clone())
		.rpc_config(&rpc)
		.identify(auth.clone());

	let live = match auth.origin() {
		Some(origin) => operations.live().origin(origin),
		None => operations.live(),
	};

	if let Some(ready) = live_ready {
		live.start().await?;
		ready.pass();
	}

	let routes = leptoskit_router::ssr::route_listings(routes::axum_route_list());
	// The pages, the API and sign-in, with the `web` role. The built files
	// are served with their precompressed brotli and gzip copies when the
	// browser accepts them.
	let mut app = if roles.web() {
		__CRATE___backend::router(&operations)
			.merge(auth.router())
			// The native apps' association files, for their passkeys.
			.merge(sign_in::associations()?)
			.nest_service(
				"/pkg",
				leptoskit::server::static_files(package_dir.as_ref()),
			)
			.nest_service(
				"/assets",
				leptoskit::server::static_files(assets_dir.as_ref()),
			)
			.leptoskit_routes(ssr, routes, shell)
	} else {
		leptoskit::server::axum::Router::new()
	};

	if roles.live() {
		app = app.merge(live.router());
	}

	// The sign-in layer wraps every route above: it finds each request's
	// session and gives handlers a database that acts for whoever is signed
	// in. `/healthz` and `/readyz` join after it, so a probe never needs a
	// session.
	let app = app.layer(auth.layer()).merge(readiness.routes());
	let listener = tokio::net::TcpListener::bind(address).await?;

	println!("listening on http://{address}");
	// Serves until Ctrl-C or the SIGTERM a container runtime sends. Then
	// `/readyz` fails, every live socket is told to reconnect elsewhere (with
	// jitter, so they don't all come back at once), and after a few seconds
	// for the load balancer to notice, the server stops accepting and
	// finishes the requests in flight.
	let draining = live.clone();
	let shutdown = GracefulShutdown::new()
		.readiness(&readiness)
		.signal(async move {
			leptoskit::server::shutdown_signal().await;
			draining.drain();
		});
	leptoskit::server::serve_listener_with(listener, app, shutdown).await?;

	Ok(())
}
