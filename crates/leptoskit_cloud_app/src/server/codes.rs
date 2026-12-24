//! Codes for a phone's camera, as pictures: `/_leptoskit/codes/<hostname>.svg`
//! opens the app at that hostname. A pull request's comment shows one, and a
//! comment can only link to a picture.
//!
//! It draws only what the cloud serves, so nobody can have it send people
//! somewhere else.

use leptoskit::auth::client::qr_code;
use leptoskit::server::axum::Router;
use leptoskit::server::axum::extract::Path;
use leptoskit::server::axum::extract::State;
use leptoskit::server::axum::http::StatusCode;
use leptoskit::server::axum::http::header;
use leptoskit::server::axum::response::IntoResponse;
use leptoskit::server::axum::response::Response;
use leptoskit::server::axum::routing::get;
use leptoskit_db::Db;

/// How many pixels wide a module is.
const MODULE: u32 = 8;

/// The codes of the environments in `db`.
pub fn routes(db: Db) -> Router {
	Router::new()
		.route("/_leptoskit/codes/{file}", get(code))
		.with_state(db)
}

async fn code(State(db): State<Db>, Path(file): Path<String>) -> Response {
	let Some(hostname) = file.strip_suffix(".svg") else {
		return StatusCode::NOT_FOUND.into_response();
	};

	match leptoskit_cloud::server::is_served(&db, hostname).await {
		Ok(true) => {}
		Ok(false) => return StatusCode::NOT_FOUND.into_response(),
		Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
	}

	match qr_code(&format!("https://{hostname}/")) {
		Some(code) => (
			[
				(header::CONTENT_TYPE, "image/svg+xml"),
				(header::CACHE_CONTROL, "public, max-age=3600"),
			],
			code.svg(MODULE),
		)
			.into_response(),
		None => StatusCode::NOT_FOUND.into_response(),
	}
}
