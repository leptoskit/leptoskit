#![cfg(all(feature = "server", feature = "site"))]
use std::path::Path;

use axum::Router;
use axum::body::Body;
use axum::body::to_bytes;
use axum::http::Request;
use axum::http::StatusCode;
use leptoskit_app::landing::Mode;
use tower::ServiceExt as _;

fn web_assets(root: &Path) {
	std::fs::create_dir_all(root.join("pkg")).unwrap();
	std::fs::create_dir_all(root.join("console")).unwrap();
	std::fs::create_dir_all(root.join("play")).unwrap();
	std::fs::create_dir_all(root.join("rive")).unwrap();
	for (path, bytes) in [
		("index.html", include_str!("../web/index.html")),
		("console/index.html", include_str!("../web/index.html")),
		("bootstrap.js", include_str!("../web/bootstrap.js")),
		("landing.css", include_str!("../web/landing.css")),
		("landing.mjs", include_str!("../web/landing.mjs")),
		("play/index.html", "fixture playground"),
		("play/playground.mjs", include_str!("../web/playground.mjs")),
		("play/frame.html", include_str!("../web/play-frame.html")),
		("play/frame.mjs", include_str!("../web/play-frame.mjs")),
		("playground.css", include_str!("../web/playground.css")),
		("console.css", include_str!("../web/console.css")),
		("pkg/leptoskit_app.js", "fixture module"),
		("pkg/leptoskit_app_bg.wasm", "fixture wasm"),
		(
			"pkg/__wasm_split.______________________.js",
			"fixture chunk loader",
		),
		(
			"pkg/__wasm_split_manifest.json",
			r#"{"mount_console_1":["split_mount_console_1"]}"#,
		),
		("pkg/split_mount_console_1.wasm", "fixture console chunk"),
		("rive/rive.js", "fixture runtime"),
		("rive/rive.wasm", "fixture runtime wasm"),
		("rive/brand.riv", "fixture scene"),
	] {
		std::fs::write(root.join(path), bytes).unwrap();
	}
}

#[tokio::test]
async fn one_origin_serves_the_landing_real_docs_console_and_api() {
	let directory = tempfile::tempdir().unwrap();
	web_assets(directory.path());
	let docs = directory.path().join("docs");
	leptoskit_docs_site::site(leptoskit_docs_site::book())
		.url("https://deploy.example.test/docs/")
		.build(&docs)
		.unwrap();
	let api = Router::new().route("/healthz", axum::routing::get(|| async { "healthy" }));
	let app =
		leptoskit_app::site::router(api, directory.path(), &docs, "https://deploy.example.test")
			.unwrap();
	assert_playground_policy(&app).await;

	for path in [
		"/",
		"/play/",
		"/play/playground.mjs",
		"/playground.css",
		"/console/",
		"/docs/",
		"/docs/guide/29-hosted-deployments.html",
		"/docs/_leptoskit/theme.js",
		"/docs/_leptoskit/search.json",
		"/docs/assets/fonts/skribble/SkribbleNotoSketch-Regular.woff2",
		"/docs/theme/skribble.css",
		"/docs/_leptoskit/generated/brand-mint.svg",
		"/rive/rive.js",
		"/rive/rive.wasm",
		"/healthz",
	] {
		let response = app
			.clone()
			.oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
			.await
			.unwrap();
		assert_eq!(response.status(), StatusCode::OK, "{path}");
		assert!(
			response.headers()["content-security-policy"]
				.to_str()
				.unwrap()
				.contains("script-src 'self'")
		);
		let body = to_bytes(response.into_body(), 2 * 1024 * 1024)
			.await
			.unwrap();

		if path == "/" {
			let html = String::from_utf8(body.to_vec()).unwrap();
			assert!(html.contains("One tree."));
			assert!(html.contains("href=\"/docs/\""));
			assert!(html.contains("href=\"/console/\""));
			assert!(html.contains("<h1"));
		}
	}
	for path in [
		"/docs/missing.html",
		"/console/missing",
		"/api/v1/missing",
		"/missing",
	] {
		let response = app
			.clone()
			.oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
			.await
			.unwrap();
		assert_eq!(
			response.status(),
			StatusCode::NOT_FOUND,
			"{path} must not become a console page"
		);
	}
	// The book's players frame the examples' builds from under `/docs/play/`,
	// which alone may be framed, by this origin only, and read from the
	// opaque origin of a sandboxed frame.
	let played = docs.join("play/gallery");
	std::fs::create_dir_all(played.join("pkg")).unwrap();
	std::fs::write(played.join("index.html"), "<!doctype html>").unwrap();
	std::fs::write(played.join("pkg/gallery_bg.wasm"), "fixture wasm").unwrap();
	for path in [
		"/docs/play/gallery/",
		"/docs/play/gallery/pkg/gallery_bg.wasm",
	] {
		let response = app
			.clone()
			.oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
			.await
			.unwrap();
		assert_eq!(response.status(), StatusCode::OK, "{path}");
		let policy = response.headers()["content-security-policy"]
			.to_str()
			.unwrap();
		assert!(
			policy.contains("frame-ancestors 'self'"),
			"{path}: {policy}"
		);
		assert!(policy.contains("base-uri 'self'"), "{path}: {policy}");
		assert!(policy.contains("img-src 'self' data:"), "{path}: {policy}");
		assert_eq!(response.headers()["access-control-allow-origin"], "*");
	}

	for path in ["/docs/", "/console/", "/"] {
		let response = app
			.clone()
			.oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
			.await
			.unwrap();
		let policy = response.headers()["content-security-policy"]
			.to_str()
			.unwrap();
		assert!(
			policy.contains("frame-ancestors 'none'"),
			"{path} must not be framed: {policy}"
		);
		// The book's screenshots and AppKit renders are hosted on Backblaze.
		assert!(
			policy.contains("img-src 'self' https://f002.backblazeb2.com"),
			"{path} must load the hosted images: {policy}"
		);
		assert!(
			!response
				.headers()
				.contains_key("access-control-allow-origin"),
			"{path}"
		);
	}

	for path in ["/docs", "/console"] {
		let response = app
			.clone()
			.oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
			.await
			.unwrap();
		assert_eq!(response.status(), StatusCode::PERMANENT_REDIRECT);
		assert_eq!(response.headers()["location"], format!("{path}/"));
	}

	let owner = reactive_graph::owner::Owner::new();
	owner.with(|| check_documentation_links(&leptoskit_app::landing::screen(Mode::Hosted), &docs));
	// The public tree offers the same sections, and its documentation links
	// reach the real book too.
	let owner = reactive_graph::owner::Owner::new();
	owner.with(|| check_documentation_links(&leptoskit_app::landing::screen(Mode::Public), &docs));
	let html = std::fs::read_to_string(docs.join("index.html")).unwrap();
	assert!(!html.contains("fonts.googleapis.com"));
	assert!(
		!html.contains("<script>"),
		"the strict CSP permits only external scripts"
	);
	assert!(html.contains("https://deploy.example.test/docs/"));

	for url in include_str!("../web/landing.css").split("url(\"").skip(1) {
		let path = url
			.split('"')
			.next()
			.unwrap()
			.strip_prefix("/docs/")
			.unwrap();
		assert!(
			docs.join(path).is_file(),
			"the landing page's {path} must be packaged"
		);
	}
}

async fn assert_playground_policy(app: &Router) {
	for (path, header, required) in [
		(
			"/play/frame.html",
			"content-security-policy",
			"connect-src 'none'",
		),
		(
			"/play/frame.html",
			"content-security-policy",
			"script-src 'self' blob:",
		),
		(
			"/play/frame.html",
			"content-security-policy",
			"frame-ancestors 'self'",
		),
		("/play/frame.mjs", "access-control-allow-origin", "*"),
		(
			"/play/",
			"content-security-policy",
			leptoskit_app::playground::SERVICE,
		),
		(
			"/play/linux/",
			"content-security-policy",
			"connect-src 'self'",
		),
		(
			"/play/linux/",
			"cross-origin-embedder-policy",
			"require-corp",
		),
		("/play/linux/", "cross-origin-opener-policy", "same-origin"),
		("/play/linux.mjs", "content-type", "text/javascript"),
	] {
		let response = app
			.clone()
			.oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
			.await
			.unwrap();
		assert_eq!(response.status(), StatusCode::OK, "{path}");
		assert!(
			response.headers()[header]
				.to_str()
				.unwrap()
				.contains(required),
			"{path}: {header}"
		);
	}

	let play = app
		.clone()
		.oneshot(
			Request::builder()
				.uri("/play/")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert!(
		play.headers().get("cross-origin-embedder-policy").is_none(),
		"the compiler playground must stay embeddable beside its compile service"
	);
	let linux = app
		.clone()
		.oneshot(
			Request::builder()
				.uri("/play/linux/")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	let policy = linux.headers()["content-security-policy"].to_str().unwrap();
	assert!(
		!policy.contains(leptoskit_app::playground::SERVICE),
		"the Linux guest must not be allowed to call the compile service: {policy}"
	);
	let body = to_bytes(linux.into_body(), 1024 * 1024).await.unwrap();
	let html = String::from_utf8(body.to_vec()).unwrap();
	assert!(html.contains("fetch-unkernel-playground.sh"));
	assert!(html.contains("Boot Alpine"));
	let redirect = app
		.clone()
		.oneshot(
			Request::builder()
				.uri("/play/linux")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(redirect.status(), StatusCode::PERMANENT_REDIRECT);
	assert_eq!(redirect.headers()["location"], "/play/linux/");
}

#[test]
fn the_playground_links_the_linux_guest() {
	let owner = reactive_graph::owner::Owner::new();
	let html = owner.with(|| leptoskit_app::playground::html("https://leptoskit.dev"));
	assert!(html.contains("href=\"/play/linux/\""));
	assert!(html.contains("Linux guest"));
}

#[tokio::test]
async fn one_origin_serves_llms_txt_and_markdown_chapters() {
	let directory = tempfile::tempdir().unwrap();
	web_assets(directory.path());
	let docs = directory.path().join("docs");
	leptoskit_docs_site::site(leptoskit_docs_site::book())
		.url("https://deploy.example.test/docs/")
		.build(&docs)
		.unwrap();
	let app = leptoskit_app::site::router(
		Router::new(),
		directory.path(),
		&docs,
		"https://deploy.example.test",
	)
	.unwrap();

	for path in [
		"/llms.txt",
		"/llms-full.txt",
		"/docs/llms.txt",
		"/docs/llms-full.txt",
		"/docs/platforms/ios.md",
	] {
		let response = app
			.clone()
			.oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
			.await
			.unwrap();
		assert_eq!(response.status(), StatusCode::OK, "{path}");
		let body = to_bytes(response.into_body(), 8 * 1024 * 1024)
			.await
			.unwrap();
		let text = String::from_utf8(body.to_vec()).unwrap();
		assert!(!text.is_empty(), "{path}");
		if path.ends_with("llms.txt") {
			assert!(text.contains("platforms/ios.md"), "{path}");
		}
	}
}

fn check_documentation_links(element: &leptoskit::prelude::Element, docs: &Path) {
	if let Some(href) = element
		.props
		.href()
		.and_then(|href| href.strip_prefix("/docs/"))
	{
		let path = if href.is_empty() { "index.html" } else { href };
		assert!(
			docs.join(path).is_file(),
			"public link {href} must reach the real book"
		);
	}

	for child in &element.children {
		check_documentation_links(child, docs);
	}
}

#[test]
fn the_public_landing_html_offers_documentation_without_account_actions() {
	let html = leptoskit_app::site::landing_html("https://leptoskit.dev", Mode::Public);
	assert!(
		html.contains("<link rel=\"canonical\" href=\"https://leptoskit.dev/\""),
		"the public page's canonical origin is the public domain"
	);
	assert!(
		!html.contains("/console"),
		"the public page must not link to the console"
	);
	for offered in [
		"Open console",
		"Connect your infrastructure",
		"billing",
		"checkout",
		"LET US HELP YOU LAUNCH",
		"Contact your service operator",
	] {
		assert!(
			!html.contains(offered),
			"the public page must not offer {offered}"
		);
	}
	assert!(html.contains("href=\"/docs/\""));
	assert!(html.contains(leptoskit_app::landing::REPOSITORY));
	let demo_button = html
		.split("<button")
		.find(|button| button.split('>').next().unwrap().contains("demo-increment"))
		.expect("the static demo includes its button")
		.split('>')
		.next()
		.unwrap();
	assert!(
		demo_button.contains("disabled"),
		"the static button waits for its interactive Wasm replacement"
	);

	// The polished page keeps its drawing style, responsive assets, and the
	// real interactive example's mount point.
	for kept in [
		"id=\"live-demo\"",
		"/landing.mjs",
		"/docs/theme/skribble.css",
		"/docs/_leptoskit/theme.js",
	] {
		assert!(html.contains(kept), "the public page must keep {kept}");
	}
	// Each line of a section title is an element of its own, so it wraps
	// evenly on its own instead of across the forced break.
	for line in [
		"id=\"capabilities-intro-title-0\">Bring the idea. <",
		"id=\"capabilities-intro-title-1\">The foundations are here. <",
	] {
		assert!(
			html.contains(line),
			"the title line {line} must stand alone"
		);
	}
	// The hosted page keeps rendering its console and hosted-service offers.
	let hosted = leptoskit_app::site::landing_html("https://deploy.example.test", Mode::Hosted);
	assert!(hosted.contains("href=\"/console/\""));
	assert!(hosted.contains("Connect your infrastructure"));
	assert!(
		hosted.contains("<link rel=\"canonical\" href=\"https://deploy.example.test/\""),
		"the packager's explicit origin stays the canonical origin"
	);
}

#[test]
fn an_incomplete_website_artifact_cannot_be_served() {
	let directory = tempfile::tempdir().unwrap();
	web_assets(directory.path());
	let result = leptoskit_app::site::router(
		Router::new(),
		directory.path(),
		&directory.path().join("docs"),
		"https://deploy.example.test",
	);
	assert!(
		result
			.unwrap_err()
			.to_string()
			.contains("missing documentation")
	);
}

/// The console loads as a chunk of its own, so an artifact without one of the
/// chunks its manifest names cannot serve the console.
#[test]
fn a_website_without_the_console_chunk_cannot_be_served() {
	let directory = tempfile::tempdir().unwrap();
	web_assets(directory.path());
	std::fs::remove_file(directory.path().join("pkg/split_mount_console_1.wasm")).unwrap();
	let result = leptoskit_app::site::router(
		Router::new(),
		directory.path(),
		&directory.path().join("docs"),
		"https://deploy.example.test",
	);
	assert!(
		result
			.unwrap_err()
			.to_string()
			.contains("missing website asset pkg/split_mount_console_1.wasm")
	);
}

/// Every file the client and the landing page name must ship; a missing one
/// is named rather than served as a broken page.
#[test]
fn a_website_missing_a_named_asset_cannot_be_served() {
	let directory = tempfile::tempdir().unwrap();
	web_assets(directory.path());
	std::fs::remove_file(directory.path().join("rive/brand.riv")).unwrap();
	let result = leptoskit_app::site::router(
		Router::new(),
		directory.path(),
		&directory.path().join("docs"),
		"https://deploy.example.test",
	);
	assert!(
		result
			.unwrap_err()
			.to_string()
			.contains("missing website asset rive/brand.riv")
	);
}

/// Without the split manifest, the artifact cannot be checked: the manifest
/// itself is one of the files every site must ship.
#[test]
fn a_website_without_its_split_manifest_cannot_be_served() {
	let directory = tempfile::tempdir().unwrap();
	web_assets(directory.path());
	std::fs::remove_file(directory.path().join("pkg/__wasm_split_manifest.json")).unwrap();
	let result = leptoskit_app::site::router(
		Router::new(),
		directory.path(),
		&directory.path().join("docs"),
		"https://deploy.example.test",
	);
	assert!(
		result
			.unwrap_err()
			.to_string()
			.contains("missing website asset pkg/__wasm_split_manifest.json")
	);
}

/// A split manifest that cannot be read, such as one the publisher forgot to
/// make readable, fails before the site accepts traffic.
#[test]
fn an_unreadable_split_manifest_cannot_be_served() {
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt as _;
		let directory = tempfile::tempdir().unwrap();
		web_assets(directory.path());
		let manifest = directory.path().join("pkg/__wasm_split_manifest.json");
		std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o000)).unwrap();
		// A privileged runner reads it anyway; there is no unreadable file
		// to hand the packager there.
		if std::fs::read(&manifest).is_ok() {
			return;
		}

		let result = leptoskit_app::site::router(
			Router::new(),
			directory.path(),
			&directory.path().join("docs"),
			"https://deploy.example.test",
		);
		assert!(
			result
				.unwrap_err()
				.to_string()
				.contains("could not read pkg/__wasm_split_manifest.json")
		);
	}
}
