//! Server toolkit tests: static serving, health, SPA fallback, codepush mount.

use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use http_body_util::BodyExt;
use leptoskit_axum::GracefulShutdown;
use leptoskit_axum::ServeError;
use leptoskit_axum::ServeOptions;
use leptoskit_axum::dev_router;
use leptoskit_axum::is_content_hashed_asset;
use leptoskit_axum::serve;
use leptoskit_axum::serve_listener_with;
use leptoskit_axum::serve_router;
use leptoskit_axum::static_files;
use leptoskit_codepush::ReleaseStore;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tower::util::ServiceExt;

struct Scratch {
	path: PathBuf,
}

impl Scratch {
	fn new(tag: &str) -> Self {
		static COUNTER: AtomicU64 = AtomicU64::new(0);
		let unique = COUNTER.fetch_add(1, Ordering::SeqCst);
		let path = std::env::temp_dir().join(format!(
			"leptoskit_axum_test_{tag}_{}_{}",
			std::process::id(),
			unique
		));
		std::fs::create_dir_all(&path).expect("scratch");
		Self { path }
	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.path);
	}
}

async fn body_text(response: axum::response::Response) -> String {
	let bytes = response
		.into_body()
		.collect()
		.await
		.expect("collect body")
		.to_bytes();
	String::from_utf8(bytes.to_vec()).unwrap_or_default()
}

#[tokio::test]
async fn serves_static_files() {
	let scratch = Scratch::new("static");
	std::fs::write(scratch.path.join("app.wasm"), b"wasm bytes").expect("write");
	let router = dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0));

	let response = router
		.clone()
		.oneshot(Request::get("/app.wasm").body(Body::empty()).unwrap())
		.await
		.expect("request");
	assert_eq!(response.status(), StatusCode::OK);
	assert_eq!(
		response
			.headers()
			.get("content-type")
			.and_then(|value| value.to_str().ok()),
		Some("application/wasm")
	);
}

#[tokio::test]
async fn health_endpoint_answers() {
	let scratch = Scratch::new("health");
	let router = dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0));
	let response = router
		.clone()
		.oneshot(
			Request::get("/_leptoskit/health")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.expect("request");
	assert_eq!(response.status(), StatusCode::OK);
	assert_eq!(body_text(response).await, "ok");
}

#[tokio::test]
async fn unknown_paths_fall_back_to_index() {
	let scratch = Scratch::new("spa");
	std::fs::write(scratch.path.join("index.html"), b"<html>app</html>").expect("write");
	let router = dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0));

	let response = router
		.clone()
		.oneshot(
			Request::get("/some/client/route")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.expect("request");
	assert_eq!(response.status(), StatusCode::OK);
	assert_eq!(body_text(response).await, "<html>app</html>");
}

/// An `index.html` that exists but cannot be read is a `500` that says so
/// and nothing more: the site root's path stays on the server.
#[cfg(unix)]
#[tokio::test]
async fn an_unreadable_index_does_not_describe_the_site_root() {
	use std::os::unix::fs::PermissionsExt;

	let scratch = Scratch::new("unreadable-index");
	let index = scratch.path.join("index.html");
	std::fs::write(&index, b"<html>app</html>").expect("write");
	std::fs::set_permissions(&index, std::fs::Permissions::from_mode(0o000)).expect("chmod");

	if std::fs::read(&index).is_ok() {
		// A privileged user reads the file regardless of its mode, so there
		// is no failure to observe.
		return;
	}

	let router = dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0));

	let response = router
		.oneshot(
			Request::get("/some/client/route")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.expect("request");
	assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
	let body = body_text(response).await;
	assert_eq!(body, "could not read index.html");
	assert!(!body.contains(&scratch.path.display().to_string()));
}

#[tokio::test]
async fn codepush_routes_mount_under_api() {
	let scratch = Scratch::new("codepush");
	let store = ReleaseStore::open(scratch.path.join("releases")).expect("store");
	let router =
		dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0).with_release_store(store));

	let response = router
		.clone()
		.oneshot(
			Request::get("/api/codepush/app/production/check?version=1.0.0&build=1")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.expect("request");
	// No releases yet: up to date.
	assert_eq!(response.status(), StatusCode::OK);
	assert!(body_text(response).await.contains("up_to_date"));
}

fn header<'a>(response: &'a axum::response::Response, name: &str) -> Option<&'a str> {
	response
		.headers()
		.get(name)
		.and_then(|value| value.to_str().ok())
}

#[tokio::test]
async fn negotiates_precompressed_gzip_and_varies_on_encoding() {
	let scratch = Scratch::new("gzip");
	std::fs::write(scratch.path.join("app.js"), b"plain js").expect("write");
	std::fs::write(scratch.path.join("app.js.gz"), b"gzip js").expect("write");
	let router = dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0));

	let gzipped = router
		.clone()
		.oneshot(
			Request::get("/app.js")
				.header("accept-encoding", "gzip")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.expect("request");
	assert_eq!(gzipped.status(), StatusCode::OK);
	assert_eq!(header(&gzipped, "content-encoding"), Some("gzip"));
	assert_eq!(header(&gzipped, "vary"), Some("accept-encoding"));
	assert_eq!(body_text(gzipped).await, "gzip js");

	let plain = router
		.clone()
		.oneshot(Request::get("/app.js").body(Body::empty()).unwrap())
		.await
		.expect("request");
	assert_eq!(plain.status(), StatusCode::OK);
	assert_eq!(header(&plain, "content-encoding"), None);
	assert_eq!(header(&plain, "vary"), Some("accept-encoding"));
	assert_eq!(body_text(plain).await, "plain js");
}

#[tokio::test]
async fn missing_assets_are_not_found_instead_of_index() {
	let scratch = Scratch::new("missing_asset");
	std::fs::write(scratch.path.join("index.html"), b"<html>app</html>").expect("write");
	let router = dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0));

	let response = router
		.clone()
		.oneshot(
			Request::get("/pkg/app_bg.wasm")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.expect("request");
	assert_eq!(response.status(), StatusCode::NOT_FOUND);
	assert_ne!(body_text(response).await, "<html>app</html>");
}

#[tokio::test]
async fn non_navigation_methods_do_not_fall_back_to_index() {
	let scratch = Scratch::new("spa_post");
	std::fs::write(scratch.path.join("index.html"), b"<html>app</html>").expect("write");
	let router = dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0));

	let response = router
		.clone()
		.oneshot(
			Request::post("/some/client/route")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.expect("request");
	assert!(response.status().is_client_error(), "{}", response.status());
	assert_ne!(body_text(response).await, "<html>app</html>");
}

#[tokio::test]
async fn unknown_codepush_paths_are_not_found() {
	let scratch = Scratch::new("codepush_unknown");
	std::fs::write(scratch.path.join("index.html"), b"<html>app</html>").expect("write");
	let store = ReleaseStore::open(scratch.path.join("releases")).expect("store");
	let router =
		dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0).with_release_store(store));

	for path in ["/api/codepush/unknown", "/api/codepush/app/production/nope"] {
		let response = router
			.clone()
			.oneshot(Request::get(path).body(Body::empty()).unwrap())
			.await
			.expect("request");
		assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
	}
}

#[tokio::test]
async fn rejects_bind_addresses_that_are_not_ip_literals() {
	let scratch = Scratch::new("bad_address");
	let error = serve(ServeOptions::new(&scratch.path, "not an address", 0))
		.await
		.expect_err("invalid address");
	assert!(
		matches!(&error, ServeError::InvalidAddress { address, .. } if address == "not an address"),
		"{error:?}"
	);
}

/// An app's own router goes through the same binding as the toolkit's, so a
/// port that is already taken is reported as such rather than served twice.
#[tokio::test]
async fn an_apps_router_reports_an_address_it_cannot_bind() {
	let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
	let address = taken.local_addr().expect("address");
	let error = serve_router(address, axum::Router::new())
		.await
		.expect_err("the port is taken");
	assert!(
		matches!(&error, ServeError::Bind { address: bound, .. } if *bound == address),
		"{error:?}"
	);
}

#[tokio::test]
async fn static_files_serve_the_site_behind_an_apps_own_routes() {
	let scratch = Scratch::new("static_files");
	std::fs::create_dir_all(scratch.path.join("pkg")).expect("pkg");
	std::fs::write(scratch.path.join("pkg/app.js"), b"glue").expect("write");
	let router = axum::Router::new()
		.route(
			"/",
			axum::routing::get(|| async { "rendered on the server" }),
		)
		.fallback_service(static_files(&scratch.path));

	let page = router
		.clone()
		.oneshot(Request::get("/").body(Body::empty()).unwrap())
		.await
		.expect("request");
	assert_eq!(body_text(page).await, "rendered on the server");

	let asset = router
		.clone()
		.oneshot(Request::get("/pkg/app.js").body(Body::empty()).unwrap())
		.await
		.expect("request");
	assert_eq!(asset.status(), StatusCode::OK);
	assert_eq!(header(&asset, "vary"), Some("accept-encoding"));
	assert_eq!(body_text(asset).await, "glue");

	// A server-rendered site has no index.html, so an unknown route is a
	// real 404 rather than a fallback page.
	let missing = router
		.oneshot(Request::get("/no/such/page").body(Body::empty()).unwrap())
		.await
		.expect("request");
	assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_names_of_the_clients_functions_are_never_served() {
	let scratch = Scratch::new("function_names");
	std::fs::create_dir_all(scratch.path.join("assets")).expect("assets");
	std::fs::write(scratch.path.join("function-names"), b"app::secret_plan").expect("write");
	std::fs::write(scratch.path.join("assets/function-names"), b"a font").expect("write");
	std::fs::write(scratch.path.join("index.html"), b"the app").expect("write");
	let routers = [
		static_files(&scratch.path),
		dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0)),
		axum::Router::new().nest_service("/site", static_files(&scratch.path)),
	];

	for path in [
		"/function-names",
		"/function-names/",
		"//function-names",
		"/./function-names",
		"/function%2Dnames",
		"/%66unction-names?a=1",
		"/Function-Names",
		"/site/function-names",
		"/site/function%2dnames",
	] {
		for router in &routers {
			for method in ["GET", "HEAD"] {
				let request = Request::builder().method(method).uri(path);
				let response = router
					.clone()
					.oneshot(request.body(Body::empty()).unwrap())
					.await
					.expect("request");
				assert_ne!(body_text(response).await, "app::secret_plan", "{path}");
			}
		}
	}

	let get = |path: &str| {
		let request = Request::get(path).body(Body::empty()).unwrap();
		routers[0].clone().oneshot(request)
	};
	let refused = get("/function-names").await.expect("request");
	assert_eq!(refused.status(), StatusCode::NOT_FOUND);
	let asset = get("/assets/function-names").await.expect("request");
	assert_eq!(body_text(asset).await, "a font");
}

#[tokio::test]
async fn prefers_precompressed_brotli_when_the_client_accepts_it() {
	let scratch = Scratch::new("brotli");
	std::fs::write(scratch.path.join("app.wasm"), b"plain wasm").expect("write");
	std::fs::write(scratch.path.join("app.wasm.gz"), b"gzip wasm").expect("write");
	std::fs::write(scratch.path.join("app.wasm.br"), b"brotli wasm").expect("write");
	let router = dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0));

	for (accepts, encoding, body) in [
		("gzip, deflate, br", Some("br"), "brotli wasm"),
		("gzip", Some("gzip"), "gzip wasm"),
		("identity", None, "plain wasm"),
	] {
		let response = router
			.clone()
			.oneshot(
				Request::get("/app.wasm")
					.header("accept-encoding", accepts)
					.body(Body::empty())
					.unwrap(),
			)
			.await
			.expect("request");
		assert_eq!(response.status(), StatusCode::OK, "{accepts}");
		assert_eq!(header(&response, "content-encoding"), encoding, "{accepts}");
		assert_eq!(header(&response, "content-type"), Some("application/wasm"));
		assert_eq!(body_text(response).await, body, "{accepts}");
	}
}

#[tokio::test]
async fn static_files_sets_smart_cache_control_for_hashed_and_unhashed_assets() {
	assert!(is_content_hashed_asset("/pkg/app.a1b2c3d4.wasm"));
	assert!(is_content_hashed_asset("/pkg/chunk-0123456789abcdef.js"));
	assert!(is_content_hashed_asset(
		"/assets/0123456789abcdef0123456789abcdef/style.css"
	));
	assert!(!is_content_hashed_asset("/pkg/app.js"));
	assert!(!is_content_hashed_asset("/pkg/app_bg.wasm"));
	assert!(!is_content_hashed_asset("/index.html"));

	let scratch = Scratch::new("cache_control");
	std::fs::create_dir_all(scratch.path.join("pkg")).expect("pkg");
	std::fs::create_dir_all(scratch.path.join("assets/0123456789abcdef0123456789abcdef"))
		.expect("assets");
	std::fs::write(scratch.path.join("index.html"), b"<html>home</html>").expect("write");
	std::fs::write(scratch.path.join("pkg/app.js"), b"unhashed js").expect("write");
	std::fs::write(scratch.path.join("pkg/app_bg.wasm"), b"unhashed wasm").expect("write");
	std::fs::write(scratch.path.join("pkg/app.a1b2c3d4.wasm"), b"hashed wasm").expect("write");
	std::fs::write(
		scratch.path.join("pkg/chunk-0123456789abcdef.js"),
		b"hashed js",
	)
	.expect("write");
	std::fs::write(
		scratch
			.path
			.join("assets/0123456789abcdef0123456789abcdef/style.css"),
		b"body{}",
	)
	.expect("write");

	let router = axum::Router::new().fallback_service(static_files(&scratch.path));

	for path in [
		"/pkg/app.a1b2c3d4.wasm",
		"/pkg/chunk-0123456789abcdef.js",
		"/assets/0123456789abcdef0123456789abcdef/style.css",
	] {
		let response = router
			.clone()
			.oneshot(Request::get(path).body(Body::empty()).unwrap())
			.await
			.expect("request");
		assert_eq!(response.status(), StatusCode::OK, "{path}");
		assert_eq!(
			header(&response, "cache-control"),
			Some("public, max-age=31536000, immutable"),
			"{path}"
		);
		assert_eq!(header(&response, "vary"), Some("accept-encoding"), "{path}");
	}

	for path in ["/", "/index.html", "/pkg/app.js", "/pkg/app_bg.wasm"] {
		let response = router
			.clone()
			.oneshot(Request::get(path).body(Body::empty()).unwrap())
			.await
			.expect("request");
		assert_eq!(response.status(), StatusCode::OK, "{path}");
		assert_eq!(
			header(&response, "cache-control"),
			Some("public, max-age=0, must-revalidate"),
			"{path}"
		);
		assert_eq!(header(&response, "vary"), Some("accept-encoding"), "{path}");
	}

	// Partial (206) responses for hashed assets also receive immutable caching.
	let partial = router
		.clone()
		.oneshot(
			Request::get("/pkg/app.a1b2c3d4.wasm")
				.header("range", "bytes=0-5")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.expect("range request");
	assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
	assert_eq!(
		header(&partial, "cache-control"),
		Some("public, max-age=31536000, immutable")
	);

	// 404 responses do not receive a static Cache-Control header.
	let missing = router
		.oneshot(
			Request::get("/pkg/missing.wasm")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.expect("missing request");
	assert_eq!(missing.status(), StatusCode::NOT_FOUND);
	assert_eq!(header(&missing, "cache-control"), None);

	// Nested mounts preserve OriginalUri so `/assets/<hash>/...` stays immutable.
	let nested_dir = Scratch::new("nested_cache_control");
	std::fs::write(nested_dir.path.join("bundle.js"), b"nested").expect("write");
	let nested_router = axum::Router::new().nest_service(
		"/assets/0123456789abcdef0123456789abcdef",
		static_files(&nested_dir.path),
	);
	let nested = nested_router
		.oneshot(
			Request::get("/assets/0123456789abcdef0123456789abcdef/bundle.js")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.expect("nested request");
	assert_eq!(nested.status(), StatusCode::OK);
	assert_eq!(
		header(&nested, "cache-control"),
		Some("public, max-age=31536000, immutable")
	);
}

#[tokio::test]
async fn spa_fallback_emits_etag_handles_304_head_and_precompressed_variants() {
	let scratch = Scratch::new("spa_etag_head");
	let raw_html = b"<!doctype html><html><body>hello spa</body></html>";
	let br_bytes = b"precompressed-br-html";
	let gz_bytes = b"precompressed-gz-html";
	std::fs::write(scratch.path.join("index.html"), raw_html).expect("write");
	std::fs::write(scratch.path.join("index.html.br"), br_bytes).expect("write");
	std::fs::write(scratch.path.join("index.html.gz"), gz_bytes).expect("write");

	let router = dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0));
	let send = |method: &str, accept: Option<&str>, inm: Option<&str>| {
		let router = router.clone();
		let mut req = Request::builder().method(method).uri("/app/dashboard");
		if let Some(value) = accept {
			req = req.header("accept-encoding", value);
		}
		if let Some(value) = inm {
			req = req.header("if-none-match", value);
		}
		let request = req.body(Body::empty()).unwrap();
		async move { router.oneshot(request).await.expect("request") }
	};

	let initial = send("GET", None, None).await;
	assert_eq!(initial.status(), StatusCode::OK);
	assert_eq!(
		header(&initial, "content-type"),
		Some("text/html; charset=utf-8")
	);
	assert_eq!(header(&initial, "cache-control"), Some("no-cache"));
	assert_eq!(
		header(&initial, "content-length"),
		Some(raw_html.len().to_string().as_str())
	);
	let vary_values: Vec<&str> = initial
		.headers()
		.get_all("vary")
		.iter()
		.filter_map(|value| value.to_str().ok())
		.collect();
	assert_eq!(vary_values, ["accept-encoding"]);
	let etag = header(&initial, "etag").expect("etag").to_owned();
	assert!(etag.starts_with("W/\""), "expected weak etag, got {etag}");
	assert_eq!(body_text(initial).await.as_bytes(), raw_html.as_slice());

	// Matching If-None-Match returns 304 Not Modified with empty body.
	let not_modified = send("GET", None, Some(&etag)).await;
	assert_eq!(not_modified.status(), StatusCode::NOT_MODIFIED);
	assert_eq!(header(&not_modified, "etag"), Some(etag.as_str()));
	assert_eq!(header(&not_modified, "cache-control"), Some("no-cache"));
	assert_eq!(header(&not_modified, "vary"), Some("accept-encoding"));
	assert!(body_text(not_modified).await.is_empty());

	// HEAD returns headers and empty body for both identity and precompressed variants.
	let head_raw = send("HEAD", None, None).await;
	assert_eq!(head_raw.status(), StatusCode::OK);
	assert_eq!(
		header(&head_raw, "content-type"),
		Some("text/html; charset=utf-8")
	);
	assert_eq!(
		header(&head_raw, "content-length"),
		Some(raw_html.len().to_string().as_str())
	);
	assert_eq!(header(&head_raw, "etag"), Some(etag.as_str()));
	assert_eq!(header(&head_raw, "cache-control"), Some("no-cache"));
	assert!(body_text(head_raw).await.is_empty());

	let head_br = send("HEAD", Some("gzip, br"), None).await;
	assert_eq!(head_br.status(), StatusCode::OK);
	assert_eq!(header(&head_br, "content-encoding"), Some("br"));
	assert_eq!(
		header(&head_br, "content-length"),
		Some(br_bytes.len().to_string().as_str())
	);
	assert_eq!(header(&head_br, "etag"), Some(etag.as_str()));
	assert!(body_text(head_br).await.is_empty());

	let head_not_modified = send("HEAD", None, Some(&etag)).await;
	assert_eq!(head_not_modified.status(), StatusCode::NOT_MODIFIED);
	assert!(body_text(head_not_modified).await.is_empty());

	// Precompressed GET negotiates br, then gzip.
	let get_br = send("GET", Some("gzip, br"), None).await;
	assert_eq!(get_br.status(), StatusCode::OK);
	assert_eq!(header(&get_br, "content-encoding"), Some("br"));
	assert_eq!(header(&get_br, "etag"), Some(etag.as_str()));
	assert_eq!(body_text(get_br).await.as_bytes(), br_bytes.as_slice());

	let get_gz = send("GET", Some("br;q=0, gzip"), None).await;
	assert_eq!(get_gz.status(), StatusCode::OK);
	assert_eq!(header(&get_gz, "content-encoding"), Some("gzip"));
	assert_eq!(header(&get_gz, "etag"), Some(etag.as_str()));
	assert_eq!(body_text(get_gz).await.as_bytes(), gz_bytes.as_slice());
}

#[tokio::test]
async fn serve_listener_with_advertises_tuned_http2_flow_control_and_connect_protocol() {
	let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
	let address = listener.local_addr().expect("address");
	let (stop, stopped) = oneshot::channel::<()>();
	let shutdown = GracefulShutdown::new()
		.drain_delay(Duration::ZERO)
		.grace_period(Duration::from_secs(5))
		.signal(async move {
			let _ = stopped.await;
		});
	let server = tokio::spawn(serve_listener_with(listener, axum::Router::new(), shutdown));

	let mut stream = TcpStream::connect(address).await.expect("connect");
	// RFC 9113 client connection preface + empty client SETTINGS frame.
	stream
		.write_all(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\x00\x00\x00\x04\x00\x00\x00\x00\x00")
		.await
		.expect("write h2 preface");

	let mut initial_stream_window = None;
	let mut max_frame_size = None;
	let mut connect_protocol = None;
	let mut conn_window_increment = None;

	tokio::time::timeout(Duration::from_secs(5), async {
		while initial_stream_window.is_none() || conn_window_increment.is_none() {
			let mut frame_header = [0_u8; 9];
			stream
				.read_exact(&mut frame_header)
				.await
				.expect("read h2 frame header");
			let payload_len = (usize::from(frame_header[0]) << 16)
				| (usize::from(frame_header[1]) << 8)
				| usize::from(frame_header[2]);
			let frame_type = frame_header[3];
			let flags = frame_header[4];
			let stream_id = u32::from_be_bytes([
				frame_header[5],
				frame_header[6],
				frame_header[7],
				frame_header[8],
			]) & 0x7fff_ffff;
			let mut payload = vec![0_u8; payload_len];
			stream
				.read_exact(&mut payload)
				.await
				.expect("read h2 frame payload");

			if frame_type == 0x04 && (flags & 0x01) == 0 {
				parse_h2_settings(
					&payload,
					&mut initial_stream_window,
					&mut max_frame_size,
					&mut connect_protocol,
				);
			} else if frame_type == 0x08 && stream_id == 0 && payload.len() == 4 {
				let increment =
					u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]])
						& 0x7fff_ffff;
				conn_window_increment = Some(increment);
			}
		}
	})
	.await
	.expect("received h2 settings and connection window update");

	assert_eq!(initial_stream_window, Some(2 * 1024 * 1024));
	assert_eq!(max_frame_size, Some(64 * 1024));
	assert_eq!(connect_protocol, Some(1));
	assert_eq!(conn_window_increment, Some(4 * 1024 * 1024 - 65_535));

	drop(stream);
	stop.send(()).expect("signal");
	server.await.expect("join").expect("clean stop");
}

/// Sends one `GET` on an open HTTP/1 connection and reads its whole answer,
/// which ends with `body_end`.
async fn get_on(stream: &mut TcpStream, path: &str, body_end: &str) -> String {
	stream
		.write_all(format!("GET {path} HTTP/1.1\r\nhost: test\r\n\r\n").as_bytes())
		.await
		.expect("write the request");
	let mut answer = Vec::new();

	while !answer.ends_with(body_end.as_bytes()) {
		let mut chunk = [0_u8; 1024];
		let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
			.await
			.expect("an answer in time")
			.expect("read the answer");
		assert_ne!(read, 0, "the server closed the connection on {path}");
		answer.extend_from_slice(&chunk[..read]);
	}

	String::from_utf8(answer).expect("a text answer")
}

#[tokio::test]
async fn a_panicking_route_answers_500_and_keeps_the_connection() {
	let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
	let address = listener.local_addr().expect("address");
	let (stop, stopped) = oneshot::channel::<()>();
	let shutdown = GracefulShutdown::new()
		.drain_delay(Duration::ZERO)
		.grace_period(Duration::from_secs(5))
		.signal(async move {
			let _ = stopped.await;
		});
	let router = axum::Router::new()
		.route(
			"/panics",
			axum::routing::get(|| async {
				assert!(std::hint::black_box(false), "cannot pay SECRET-PAYEE");
			}),
		)
		.route("/works", axum::routing::get(|| async { "still here" }));
	let server = tokio::spawn(serve_listener_with(listener, router, shutdown));
	let mut stream = TcpStream::connect(address).await.expect("connect");

	let panicked = get_on(&mut stream, "/panics", "Internal Server Error").await;
	assert!(panicked.starts_with("HTTP/1.1 500 "), "{panicked}");
	assert!(!panicked.contains("SECRET-PAYEE"), "{panicked}");

	let works = get_on(&mut stream, "/works", "still here").await;
	assert!(works.starts_with("HTTP/1.1 200 "), "{works}");

	drop(stream);
	stop.send(()).expect("signal");
	server.await.expect("join").expect("clean stop");
}

fn parse_h2_settings(
	payload: &[u8],
	initial_stream_window: &mut Option<u32>,
	max_frame_size: &mut Option<u32>,
	connect_protocol: &mut Option<u32>,
) {
	for entry in payload.as_chunks::<6>().0 {
		let id = u16::from_be_bytes([entry[0], entry[1]]);
		let val = u32::from_be_bytes([entry[2], entry[3], entry[4], entry[5]]);
		match id {
			0x0004 => *initial_stream_window = Some(val),
			0x0005 => *max_frame_size = Some(val),
			0x0008 => *connect_protocol = Some(val),
			_ => {}
		}
	}
}

/// Hours at which a build was made.
const EARLIER: u64 = 9;
const MORNING: u64 = 10;
const LATER: u64 = 11;

/// Writes a file as a build at `hour` o'clock would have left it.
fn write_built_at(path: &std::path::Path, contents: &str, hour: u64) {
	std::fs::write(path, contents).expect("write");
	std::fs::File::options()
		.write(true)
		.open(path)
		.expect("open")
		.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + hour * 3600))
		.expect("date");
}

async fn ask(
	router: &axum::Router,
	method: &str,
	path: &str,
	headers: &[(&str, &str)],
) -> axum::response::Response {
	let mut request = Request::builder().method(method).uri(path);

	for (name, value) in headers {
		request = request.header(*name, *value);
	}

	router
		.clone()
		.oneshot(request.body(Body::empty()).expect("request"))
		.await
		.expect("response")
}

/// A rollback puts older files in place of newer ones. A browser that has the
/// newer ones must get the older, whether it remembers a tag or, from a server
/// before there were tags, only a date.
#[tokio::test]
async fn a_file_that_is_older_than_the_browsers_copy_is_sent() {
	let scratch = Scratch::new("rollback");
	let script = scratch.path.join("app.js");
	let router = axum::Router::new().fallback_service(static_files(&scratch.path));

	write_built_at(&script, "build A", MORNING);
	let first = ask(&router, "GET", "/app.js", &[]).await;
	assert_eq!(first.status(), StatusCode::OK);
	assert_eq!(header(&first, "last-modified"), None);
	let tag_a = header(&first, "etag").expect("a tag").to_owned();
	assert_eq!(body_text(first).await, "build A");

	write_built_at(&script, "build B", EARLIER);
	let long_after = "Fri, 01 Jan 2100 00:00:00 GMT";

	for known in [
		vec![("if-none-match", tag_a.as_str())],
		vec![("if-modified-since", long_after)],
		vec![
			("if-none-match", tag_a.as_str()),
			("if-modified-since", long_after),
		],
	] {
		let rolled_back = ask(&router, "GET", "/app.js", &known).await;
		assert_eq!(rolled_back.status(), StatusCode::OK, "{known:?}");
		assert_ne!(header(&rolled_back, "etag"), Some(tag_a.as_str()));
		assert_eq!(body_text(rolled_back).await, "build B", "{known:?}");
	}

	// The same contents are the same file, whenever they were built.
	write_built_at(&script, "build A", LATER);
	let again = ask(&router, "GET", "/app.js", &[("if-none-match", &tag_a)]).await;
	assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
}

#[tokio::test]
async fn an_unchanged_file_is_not_sent_again() {
	let scratch = Scratch::new("revalidate");
	std::fs::create_dir_all(scratch.path.join("a dir")).expect("dir");

	for file in ["app.js", "app.a1b2c3d4.js", "a dir/index.html"] {
		write_built_at(&scratch.path.join(file), file, MORNING);
	}

	let router = axum::Router::new().fallback_service(static_files(&scratch.path));

	for (path, cache_control) in [
		("/app.js", "public, max-age=0, must-revalidate"),
		("/app.a1b2c3d4.js", "public, max-age=31536000, immutable"),
		("/a%20dir/", "public, max-age=0, must-revalidate"),
	] {
		let first = ask(&router, "GET", path, &[]).await;
		let tag = header(&first, "etag").expect("a tag").to_owned();
		let strong = tag.strip_prefix("W/").expect("a weak tag").to_owned();

		for known in [
			tag.clone(),
			strong,
			format!("\"other\", {tag}"),
			"*".to_owned(),
		] {
			for method in ["GET", "HEAD"] {
				let response = ask(&router, method, path, &[("if-none-match", &known)]).await;
				assert_eq!(
					response.status(),
					StatusCode::NOT_MODIFIED,
					"{path} {known}"
				);
				assert_eq!(header(&response, "etag"), Some(tag.as_str()));
				assert_eq!(header(&response, "cache-control"), Some(cache_control));
				assert_eq!(header(&response, "vary"), Some("accept-encoding"));
				assert_eq!(body_text(response).await, "");
			}
		}

		let head = ask(&router, "HEAD", path, &[("if-none-match", "\"other\"")]).await;
		assert_eq!(head.status(), StatusCode::OK);
		assert_eq!(header(&head, "etag"), Some(tag.as_str()));
	}

	let missing = ask(&router, "GET", "/missing.js", &[("if-none-match", "*")]).await;
	assert_eq!(missing.status(), StatusCode::NOT_FOUND);
	let post = ask(&router, "POST", "/app.js", &[("if-none-match", "*")]).await;
	assert_eq!(post.status(), StatusCode::METHOD_NOT_ALLOWED);
}

/// One weak tag stands for a file in every encoding, and changes when any of
/// its copies does.
#[tokio::test]
async fn a_files_tag_covers_its_compressed_copies() {
	let scratch = Scratch::new("encodings");
	let plain = "plain ".repeat(100);
	write_built_at(&scratch.path.join("app.js"), &plain, MORNING);
	write_built_at(&scratch.path.join("app.js.br"), "br one", MORNING);
	write_built_at(&scratch.path.join("app.js.gz"), "gz one", MORNING);
	write_built_at(&scratch.path.join("alone.js"), &plain, MORNING);
	let router = dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0));

	let mut tags = std::collections::BTreeSet::new();

	for (accepts, encoding) in [
		("br", Some("br")),
		("gzip", Some("gzip")),
		("identity", None),
	] {
		let response = ask(&router, "GET", "/app.js", &[("accept-encoding", accepts)]).await;
		assert_eq!(header(&response, "content-encoding"), encoding);
		assert_eq!(header(&response, "vary"), Some("accept-encoding"));
		tags.insert(header(&response, "etag").expect("a tag").to_owned());
	}

	assert_eq!(tags.len(), 1);
	let tag = tags.pop_first().expect("a tag");
	assert!(tag.starts_with("W/"), "{tag}");

	write_built_at(&scratch.path.join("app.js.br"), "br two", EARLIER);
	let headers = [("accept-encoding", "br"), ("if-none-match", tag.as_str())];
	let changed = ask(&router, "GET", "/app.js", &headers).await;
	assert_eq!(changed.status(), StatusCode::OK);
	assert_eq!(body_text(changed).await, "br two");

	// Compressed on its way out, a file keeps its tag, which is weak.
	let alone = ask(&router, "GET", "/alone.js", &[("accept-encoding", "br")]).await;
	assert_eq!(header(&alone, "content-encoding"), Some("br"));
	let tag = header(&alone, "etag").expect("a tag").to_owned();
	let headers = [("accept-encoding", "br"), ("if-none-match", tag.as_str())];
	let again = ask(&router, "GET", "/alone.js", &headers).await;
	assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
}

#[tokio::test]
async fn a_download_that_resumes_never_joins_two_builds() {
	let scratch = Scratch::new("ranges");
	write_built_at(&scratch.path.join("film.mp4"), "0123456789", MORNING);
	let router = axum::Router::new().fallback_service(static_files(&scratch.path));

	let part = ask(&router, "GET", "/film.mp4", &[("range", "bytes=2-4")]).await;
	assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
	let tag = header(&part, "etag").expect("a tag").to_owned();
	assert_eq!(body_text(part).await, "234");

	for validator in [tag.as_str(), "\"other\"", "Fri, 01 Jan 2100 00:00:00 GMT"] {
		let headers = [("range", "bytes=2-4"), ("if-range", validator)];
		let whole = ask(&router, "GET", "/film.mp4", &headers).await;
		assert_eq!(whole.status(), StatusCode::OK, "{validator}");
		assert_eq!(body_text(whole).await, "0123456789");
	}

	let headers = [("range", "bytes=2-4"), ("if-none-match", tag.as_str())];
	let known = ask(&router, "GET", "/film.mp4", &headers).await;
	assert_eq!(known.status(), StatusCode::NOT_MODIFIED);
}
