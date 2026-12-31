//! The pages' browser half, served as a browser asks for it.

mod support;

use axum::http::StatusCode;
use axum::http::header;
use leptoskit_admin::BASE;

use crate::support::ADMIN;
use crate::support::Browser;

/// A client starts only when the browser gets every file its JavaScript
/// imports, and those are in folders of their own.
#[tokio::test]
async fn a_client_directory_is_served_with_every_file_it_imports() {
	let client = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/client");
	let world = support::world_configured(None, true, |admin| admin.client_dir(client)).await;
	let mut browser = Browser::default();
	let javascript = "text/javascript; charset=utf-8";

	for (file, content_type) in [
		("leptoskit_admin_pages.js", javascript),
		("leptoskit_admin_pages_bg.wasm", "application/wasm"),
		(
			"snippets/leptoskit_web-0c938b5ee1188aa1/inline0.js",
			javascript,
		),
		(
			"snippets/leptoskit_web-0c938b5ee1188aa1/src/post.js",
			javascript,
		),
	] {
		let path = format!("{BASE}/pkg/{file}");
		let response = browser.get(&world.admin, ADMIN, &path).await;
		assert_eq!(response.status(), StatusCode::OK, "{file}");
		assert_eq!(response.headers()[header::CONTENT_TYPE], content_type);
	}

	for file in [
		"snippets",
		"snippets/leptoskit_web-0c938b5ee1188aa1/inline0.js.br",
		"snippets/../../Cargo.toml",
		"snippets/%2e%2e/%2e%2e/Cargo.toml",
	] {
		let path = format!("{BASE}/pkg/{file}");
		let response = browser.get(&world.admin, ADMIN, &path).await;
		assert_eq!(response.status(), StatusCode::NOT_FOUND, "{file}");
	}
}
