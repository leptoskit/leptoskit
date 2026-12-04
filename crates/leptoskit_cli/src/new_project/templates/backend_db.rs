//! Backend implementation, kept out of browser and native application bundles.
//!
//! The app's queries and mutations are declared in `__CRATE___shared`, so the
//! browser and the native apps call them by name; their bodies compile only
//! here, on the server, through that crate's `server` feature. [`router`]
//! mounts those operations alongside the backend's own endpoints such as
//! `GET /api/health`.

use leptoskit::db::Db;
use leptoskit::rpc::server::RateLimit;
use leptoskit::rpc::server::Server;
use leptoskit::server::axum;
use leptoskit::server::axum::Json;
use leptoskit::server::axum::http::StatusCode;
use leptoskit::server::axum::response::IntoResponse;
use leptoskit::server::axum::routing::get;

// Linking the shared crate registers its queries and mutations, for the
// routes below and for the spec `leptoskit rpc generate` exports.
extern crate __CRATE___shared as _;

pub mod rpc;

/// The app's queries and mutations, run on `db`. Every caller is anonymous
/// until [`Server::identify`] says who they are; [`Server::live`] serves the
/// same operations over the live socket.
///
/// Each caller may make 120 calls a minute from an address nobody is signed
/// in from, or 600 once signed in, over HTTP and the live socket together;
/// past that they are answered `429` with how long to wait. Tune it with
/// `RateLimit::new().anonymous(…)` and `.signed_in(…)`, and narrow one
/// operation with `#[rpc::mutation(rate_limit = 5 / 1h)]`. Behind a proxy,
/// add `.client_ip_header("…")` with the header it sets, so callers are
/// counted by their own address rather than the proxy's.
pub fn operations(db: Db) -> Server {
	Server::new(db).rate_limit(RateLimit::new())
}

/// Installs `POST /api/<name>` for every query and mutation in
/// `operations`, and the backend's own axum routes.
pub fn router<S>(operations: &Server) -> axum::Router<S>
where
	S: Clone + Send + Sync + 'static,
{
	operations
		.router()
		.route("/api/health", get(health_handler))
}

async fn health_handler() -> impl IntoResponse {
	match rpc::health().await {
		Ok(health) => Json(health).into_response(),
		Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.ser().body).into_response(),
	}
}
