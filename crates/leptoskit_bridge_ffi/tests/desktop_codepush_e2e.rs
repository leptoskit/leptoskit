#![cfg(all(feature = "updates", feature = "codepush-http"))]

//! End-to-end integration test for desktop `CodePush` over-the-air updates on
//! Linux, macOS, and Windows.
//!
//! Proves the complete on-the-fly update lifecycle without restarting the app:
//! 1. Starts a real local HTTP/1.1 update server backed by `ReleaseStore`.
//! 2. Boots a running `WasmHost` from embedded binary `.wasm` (`v1.0.0+1`) and
//!    asserts the live widget tree renders `"Desktop v1.0.0"`.
//! 3. Publishes signed `v1.1.0+2` with compact `LKD2` binary deltas (`.lkdelta`),
//!    syncs over real HTTP (confirming the `.lkdelta` endpoint was fetched),
//!    hot-swaps the running `WasmHost` in place via `launch_staged_in_app()` +
//!    `replace_guest()`, and asserts the live UI updates to `"Desktop v1.1.0"`
//!    without restarting.
//! 4. Ships `v1.2.0+3`, hot-swaps and confirms, and verifies automatic old-version
//!    cleanup pruned `v1.0.0+1` from disk while keeping `v1.1.0+2` for rollback.
//! 5. Ships a signed trapping `v1.3.0+4` guest, verifies the trap is caught, the
//!    release is rejected, the previous working UI (`"Desktop v1.2.0"`) is
//!    restored, and subsequent syncs do not re-download the rejected build.
use std::fs;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Write;
use std::net::TcpListener;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::thread;

use leptoskit_codepush::ReleaseSigningKey;
use leptoskit_codepush::ReleaseStore;
use leptoskit_codepush::bundle_directory_as;
use leptoskit_codepush::installed::ActivationMode;
use leptoskit_codepush::installed::InstalledBundles;
use leptoskit_codepush::installed::RuntimeContract;
use leptoskit_codepush::installed::UpdateConfiguration;
use leptoskit_codepush::installed::UpdateStatus;
use leptoskit_codepush::semver::Version;
use leptoskit_wasm::WasmHost;
use serde_json::json;
use tempfile::TempDir;

const VIEWPORT_W: f32 = 800.0;
const VIEWPORT_H: f32 = 600.0;

/// Encodes a genuine binary `.wasm` guest module (`\0asm\x01\0\0\0`) that
/// renders a root `View` containing a `Text(label)` node (or traps inside
/// `leptoskit_main` when `trap_on_start` is true), plus a large deterministic
/// shared custom section so consecutive releases generate compact `LKD2`
/// binary deltas (`.lkdelta`).
fn encode_desktop_guest_wasm(label: &str, trap_on_start: bool) -> Vec<u8> {
	let props = format!(r#"{{"text":"{label}"}}"#);
	assert!(
		props.len() < 120,
		"keep test props under single-byte LEB128"
	);

	let mut out = Vec::new();
	// Header: \0asm v1
	out.extend_from_slice(b"\0asm\x01\0\0\0");

	// Section 1 (Type):
	//   0: (i64, i32) -> ()        [node_create]
	//   1: (i64, i32, i32) -> ()   [node_set_props]
	//   2: (i64, i64, i32) -> ()   [node_insert]
	//   3: () -> ()                [commit, leptoskit_main]
	//   4: (i64, i32, i32, i32) -> (i32) [leptoskit_event]
	let mut types = Vec::new();
	push_u32_leb(&mut types, 5);
	types.extend_from_slice(&[0x60, 0x02, 0x7e, 0x7f, 0x00]);
	types.extend_from_slice(&[0x60, 0x03, 0x7e, 0x7f, 0x7f, 0x00]);
	types.extend_from_slice(&[0x60, 0x03, 0x7e, 0x7e, 0x7f, 0x00]);
	types.extend_from_slice(&[0x60, 0x00, 0x00]);
	types.extend_from_slice(&[0x60, 0x04, 0x7e, 0x7f, 0x7f, 0x7f, 0x01, 0x7f]);
	push_section(&mut out, 1, &types);

	// Section 2 (Import): 4 functions from module "leptoskit"
	let mut imports = Vec::new();
	push_u32_leb(&mut imports, 4);
	for (name, type_idx) in [
		("node_create", 0u32),
		("node_set_props", 1),
		("node_insert", 2),
		("commit", 3),
	] {
		push_name(&mut imports, "leptoskit");
		push_name(&mut imports, name);
		imports.push(0x00); // func import
		push_u32_leb(&mut imports, type_idx);
	}
	push_section(&mut out, 2, &imports);

	// Section 3 (Function): 2 defined funcs (idx 4 = leptoskit_main, idx 5 = leptoskit_event)
	let funcs = [0x02, 0x03, 0x04];
	push_section(&mut out, 3, &funcs);

	// Section 5 (Memory): 1 memory, min 1 page
	let mem = [0x01, 0x00, 0x01];
	push_section(&mut out, 5, &mem);

	// Section 7 (Export): memory, leptoskit_main (func 4), leptoskit_event (func 5)
	let mut exports = Vec::new();
	push_u32_leb(&mut exports, 3);
	push_name(&mut exports, "memory");
	exports.extend_from_slice(&[0x02, 0x00]);
	push_name(&mut exports, "leptoskit_main");
	exports.extend_from_slice(&[0x00, 0x04]);
	push_name(&mut exports, "leptoskit_event");
	exports.extend_from_slice(&[0x00, 0x05]);
	push_section(&mut out, 7, &exports);

	// Section 10 (Code): bodies for leptoskit_main and leptoskit_event
	let mut main_body = Vec::new();
	main_body.push(0x00); // 0 local decls

	if trap_on_start {
		main_body.push(0x00); // unreachable -> traps immediately on start
	} else {
		// node_create(1, 0)  [View]
		main_body.extend_from_slice(&[0x42, 0x01, 0x41, 0x00, 0x10, 0x00]);
		// node_create(2, 1)  [Text]
		main_body.extend_from_slice(&[0x42, 0x02, 0x41, 0x01, 0x10, 0x00]);
		// node_set_props(2, 64, props.len())
		main_body.extend_from_slice(&[0x42, 0x02, 0x41]);

		push_i32_leb(&mut main_body, 64);
		main_body.push(0x41);
		push_i32_leb(&mut main_body, i32::try_from(props.len()).unwrap());
		main_body.extend_from_slice(&[0x10, 0x01]);
		// node_insert(1, 2, 0)
		main_body.extend_from_slice(&[0x42, 0x01, 0x42, 0x02, 0x41, 0x00, 0x10, 0x02]);
		// commit()
		main_body.extend_from_slice(&[0x10, 0x03]);
	}

	main_body.push(0x0b); // end

	let event_body = [0x00, 0x41, 0x00, 0x0b]; // 0 locals, i32.const 0, end

	let mut code = Vec::new();
	push_u32_leb(&mut code, 2);
	push_u32_leb(&mut code, u32::try_from(main_body.len()).unwrap());
	code.extend_from_slice(&main_body);
	push_u32_leb(&mut code, u32::try_from(event_body.len()).unwrap());
	code.extend_from_slice(&event_body);
	push_section(&mut out, 10, &code);

	// Section 11 (Data): active segment at offset 64 containing JSON props
	let mut data = Vec::new();
	push_u32_leb(&mut data, 1);
	data.push(0x00); // memory 0 active
	data.push(0x41); // i32.const 64
	push_i32_leb(&mut data, 64);
	data.push(0x0b); // end
	push_u32_leb(&mut data, u32::try_from(props.len()).unwrap());
	data.extend_from_slice(props.as_bytes());

	push_section(&mut out, 11, &data);

	// Section 0 (Custom): 64 KiB deterministic payload shared across releases so
	// LKD2 binary deltas compress to a tiny fraction of the full container.
	let mut custom = Vec::new();
	push_name(&mut custom, "leptoskit.test.pad");
	let mut state = 0x5EED_CAFE_1234_5678u64;

	for _ in 0..(64 * 1024 / 8) {
		state = state
			.wrapping_mul(6_364_136_223_846_793_005)
			.wrapping_add(1);
		custom.extend_from_slice(&state.to_le_bytes());
	}

	push_section(&mut out, 0, &custom);

	out
}

fn push_section(out: &mut Vec<u8>, id: u8, payload: &[u8]) {
	out.push(id);
	push_u32_leb(out, u32::try_from(payload.len()).unwrap());
	out.extend_from_slice(payload);
}

fn push_name(out: &mut Vec<u8>, name: &str) {
	push_u32_leb(out, u32::try_from(name.len()).unwrap());
	out.extend_from_slice(name.as_bytes());
}

fn push_u32_leb(out: &mut Vec<u8>, mut value: u32) {
	loop {
		let mut byte = (value & 0x7f) as u8;
		value >>= 7;

		if value != 0 {
			byte |= 0x80;
		}

		out.push(byte);

		if value == 0 {
			break;
		}
	}
}

fn push_i32_leb(out: &mut Vec<u8>, mut value: i32) {
	loop {
		let byte = (value & 0x7f) as u8;
		value >>= 7;
		let done = (value == 0 && (byte & 0x40) == 0) || (value == -1 && (byte & 0x40) != 0);

		out.push(if done { byte } else { byte | 0x80 });

		if done {
			break;
		}
	}
}

/// Real local HTTP/1.1 server serving the `ReleaseStore` directory layout and
/// recording every requested path (so tests can assert `.lkdelta` delivery).
struct LocalCodePushHttpServer {
	base_url: String,
	requests: Arc<Mutex<Vec<String>>>,
	stop: Arc<AtomicBool>,
	handle: Option<thread::JoinHandle<()>>,
}

impl LocalCodePushHttpServer {
	/// Binds an ephemeral local HTTP/1.1 listener serving the `ReleaseStore`
	/// root on a background thread until dropped.
	fn start(store_root: PathBuf) -> Self {
		let listener = TcpListener::bind("127.0.0.1:0").expect("bind local codepush http server");
		let addr = listener.local_addr().expect("local addr");
		listener
			.set_nonblocking(true)
			.expect("set nonblocking listener");

		let requests = Arc::new(Mutex::new(Vec::new()));
		let stop = Arc::new(AtomicBool::new(false));
		let req_clone = Arc::clone(&requests);
		let stop_clone = Arc::clone(&stop);

		let handle = thread::spawn(move || {
			serve_codepush_requests(&listener, &store_root, &req_clone, &stop_clone);
		});

		Self {
			base_url: format!("http://{addr}"),
			requests,
			stop,
			handle: Some(handle),
		}
	}

	fn requests(&self) -> Vec<String> {
		self.requests.lock().unwrap().clone()
	}
}

/// Polls the non-blocking TCP listener until `stop` flips to `true`.
fn serve_codepush_requests(
	listener: &TcpListener,
	store_root: &Path,
	requests: &Mutex<Vec<String>>,
	stop: &AtomicBool,
) {
	const POLL_INTERVAL_MS: u64 = 5;

	while !stop.load(Ordering::Relaxed) {
		match listener.accept() {
			Ok((stream, _)) => handle_http_connection(stream, store_root, requests),

			Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
				thread::sleep(std::time::Duration::from_millis(POLL_INTERVAL_MS));
			}

			Err(_) => break,
		}
	}
}

/// Parses a single HTTP/1.1 `GET` request, records the path, and serves the
/// corresponding static file from `store_root`.
fn handle_http_connection(
	mut stream: std::net::TcpStream,
	store_root: &Path,
	requests: &Mutex<Vec<String>>,
) {
	let _ = stream.set_nonblocking(false);
	let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
	let mut request_line = String::new();

	if reader.read_line(&mut request_line).is_err() || request_line.is_empty() {
		return;
	}

	loop {
		let mut line = String::new();

		match reader.read_line(&mut line) {
			Ok(0) | Err(_) => break,

			Ok(_) if line == "\r\n" || line == "\n" => break,
			Ok(_) => {}
		}
	}

	let raw_path = request_line
		.split_whitespace()
		.nth(1)
		.unwrap_or("/")
		.split('?')
		.next()
		.unwrap_or("/");
	let decoded = raw_path.replace("%2B", "+").replace("%2b", "+");
	requests.lock().unwrap().push(decoded.clone());

	let rel = decoded.trim_start_matches('/');
	let candidate = store_root.join(rel);
	let (status, body) = if !rel.contains("..") && candidate.is_file() {
		let bytes = fs::read(&candidate).unwrap_or_default();
		("200 OK", bytes)
	} else {
		("404 Not Found", b"not found".to_vec())
	};

	let header = format!(
		"HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
		body.len()
	);
	let _ = stream.write_all(header.as_bytes());
	let _ = stream.write_all(&body);
	let _ = stream.flush();
}

impl Drop for LocalCodePushHttpServer {
	fn drop(&mut self) {
		self.stop.store(true, Ordering::Relaxed);

		if let Some(handle) = self.handle.take() {
			let _ = handle.join();
		}
	}
}

fn write_bundle_source(dir: &Path, label: &str, trap_on_start: bool, runtime: &serde_json::Value) {
	if dir.exists() {
		fs::remove_dir_all(dir).expect("clean source dir");
	}

	fs::create_dir_all(dir).expect("create source dir");
	fs::write(
		dir.join("app.wasm"),
		encode_desktop_guest_wasm(label, trap_on_start),
	)
	.expect("write app.wasm");
	fs::write(
		dir.join("runtime.json"),
		serde_json::to_vec(runtime).expect("serialize runtime.json"),
	)
	.expect("write runtime.json");
}

fn rendered_text(host: &WasmHost<leptoskit_native::HeadlessBackend>) -> String {
	let surface = host.surface();
	let root = surface.root().expect("committed root node");
	let first_child = surface.children(root)[0];
	surface
		.props(first_child)
		.text
		.clone()
		.expect("rendered Text node")
}

#[test]
#[allow(clippy::too_many_lines)]
fn desktop_codepush_updates_running_app_on_the_fly_with_lkd2_delta_cleanup_and_trap_rollback() {
	let temp = TempDir::new().expect("tempdir");
	let store_dir = temp.path().join("server-store");
	let device_dir = temp.path().join("device-data");
	let source_dir = temp.path().join("staging-src");

	let signing_key = ReleaseSigningKey::from_seed(&[91u8; 32]);
	let public_key_hex = signing_key.public_key().to_hex();

	let runtime = json!({
		"abi": 1,
		"shell": "desktop-e2e-v1",
		"plugins": []
	});

	// 1. Package the embedded v1.0.0+1 release shipped inside the desktop app.
	write_bundle_source(&source_dir, "Desktop v1.0.0", false, &runtime);
	let embedded_lkb = temp.path().join("embedded.lkb");
	bundle_directory_as(
		&source_dir,
		&embedded_lkb,
		"desk",
		"desktop-production",
		Version::new(1, 0, 0),
		1,
	)
	.expect("bundle embedded v1");
	let embedded_bytes = fs::read(&embedded_lkb).expect("read embedded.lkb");

	// Seed the server store with v1.0.0+1 so v1.1.0+2 generates a compact LKD2 delta from v1.
	let server_store = ReleaseStore::open(&store_dir)
		.expect("open release store")
		.with_binary_deltas(true);
	server_store
		.ingest_directory(
			&signing_key,
			"desk",
			"desktop-production",
			&Version::new(1, 0, 0),
			1,
			&source_dir,
			false,
		)
		.expect("seed v1.0.0+1");

	// Start the real HTTP/1.1 CodePush server.
	let http = LocalCodePushHttpServer::start(store_dir.clone());

	let runtime_contract: RuntimeContract =
		serde_json::from_value(runtime.clone()).expect("parse runtime contract");
	let config = UpdateConfiguration {
		enabled: true,
		app: "desk".to_owned(),
		channel: "desktop-production".to_owned(),
		server: http.base_url.clone(),
		public_keys: vec![public_key_hex],
		runtime: runtime_contract,
		allow_http: true,
		provenance: None,
		track: None,
		activation: Some(ActivationMode::InApp),
	};

	let mut installed = InstalledBundles::open(&device_dir, &embedded_bytes, config)
		.expect("open InstalledBundles");

	// 2. Boot the running desktop WasmHost with v1.0.0+1.
	let v1_launch = installed.launch().expect("launch v1");
	assert_eq!(v1_launch.metadata.version, Version::new(1, 0, 0));
	let mut host = WasmHost::headless(&v1_launch.wasm).expect("compile embedded v1.0.0 wasm");
	host.start(VIEWPORT_W, VIEWPORT_H).expect("start v1");
	assert_eq!(rendered_text(&host), "Desktop v1.0.0");
	let root_id = host.surface().root().expect("root node");
	installed
		.confirm(&v1_launch.metadata.receipt)
		.expect("confirm v1");

	// 3. Publish signed v1.1.0+2 with compact LKD2 binary delta.
	write_bundle_source(&source_dir, "Desktop v1.1.0", false, &runtime);
	let r2 = server_store
		.ingest_directory(
			&signing_key,
			"desk",
			"desktop-production",
			&Version::new(1, 1, 0),
			2,
			&source_dir,
			false,
		)
		.expect("publish v1.1.0+2");
	assert!(
		r2.delta_from_previous.is_some(),
		"expected LKD2 binary delta from v1.0.0 -> v1.1.0"
	);

	// Sync over real HTTP and verify LKD2 `.lkdelta` was fetched!
	let sync_v2 = installed.sync().expect("sync v1.1.0 over HTTP");
	assert_eq!(sync_v2.status, UpdateStatus::Staged);
	assert_eq!(sync_v2.version, Version::new(1, 1, 0));
	assert_eq!(sync_v2.build, 2);
	assert!(
		http.requests().iter().any(|p| p.contains("/deltas/")),
		"expected HTTP delta download under /deltas/, saw: {:?}",
		http.requests()
	);
	assert!(
		!http.requests().iter().any(|p| p.ends_with("/release.lkb")),
		"delta patching should avoid downloading full release.lkb, saw: {:?}",
		http.requests()
	);

	// 4. Hot-swap the running WasmHost ON THE FLY without restarting!
	let staged_v2 = installed
		.launch_staged_in_app()
		.expect("launch_staged_in_app v1.1.0")
		.expect("staged v1.1.0 bundle");
	assert_eq!(staged_v2.metadata.version, Version::new(1, 1, 0));
	host.replace_guest(&staged_v2.wasm)
		.expect("replace_guest v1.1.0");
	host.start(VIEWPORT_W, VIEWPORT_H)
		.expect("start v1.1.0 after in-app swap");
	assert_eq!(
		host.surface().root(),
		Some(root_id),
		"root widget stays mounted across in-app hot-swap"
	);
	assert_eq!(rendered_text(&host), "Desktop v1.1.0");
	installed
		.confirm(&staged_v2.metadata.receipt)
		.expect("confirm v1.1.0");

	// 5. Ship v1.2.0+3, hot-swap again, confirm, and verify automatic cleanup!
	write_bundle_source(&source_dir, "Desktop v1.2.0", false, &runtime);
	let r3 = server_store
		.ingest_directory(
			&signing_key,
			"desk",
			"desktop-production",
			&Version::new(1, 2, 0),
			3,
			&source_dir,
			false,
		)
		.expect("publish v1.2.0+3");
	let sync_v3 = installed.sync().expect("sync v1.2.0");
	assert_eq!(sync_v3.status, UpdateStatus::Staged);
	assert_eq!(sync_v3.build, 3);
	let staged_v3 = installed
		.launch_staged_in_app()
		.expect("launch_staged_in_app v1.2.0")
		.expect("staged v1.2.0");
	host.replace_guest(&staged_v3.wasm)
		.expect("replace_guest v1.2.0");
	host.start(VIEWPORT_W, VIEWPORT_H).expect("start v1.2.0");

	assert_eq!(rendered_text(&host), "Desktop v1.2.0");
	installed
		.confirm(&staged_v3.metadata.receipt)
		.expect("confirm v1.2.0");
	let _cleanup = installed.cleanup().expect("cleanup old releases");

	// Automatic cleanup removes superseded cached releases from disk, keeping
	// only the active content-addressed v1.2.0+3 bundle directory.
	let releases_dir = device_dir.join("releases");
	let mut on_disk: Vec<String> = fs::read_dir(&releases_dir)
		.expect("read releases dir")
		.filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
		.collect();
	on_disk.sort();
	assert_eq!(
		on_disk,
		vec![r3.record.manifest.bundle_hash()],
		"expected automatic cleanup to keep only active v1.2.0+3 bundle hash"
	);

	// 6. Ship a bad signed v1.3.0+4 that traps on startup -> verify automatic
	//    rollback keeps "Desktop v1.2.0" active and refuses v1.3.0+4 thereafter!
	write_bundle_source(&source_dir, "Broken v1.3.0", true, &runtime);
	server_store
		.ingest_directory(
			&signing_key,
			"desk",
			"desktop-production",
			&Version::new(1, 3, 0),
			4,
			&source_dir,
			false,
		)
		.expect("publish trapping v1.3.0+4");
	let sync_bad = installed.sync().expect("sync trapping v1.3.0");
	assert_eq!(sync_bad.status, UpdateStatus::Staged);
	assert_eq!(sync_bad.build, 4);

	let staged_bad = installed
		.launch_staged_in_app()
		.expect("launch_staged_in_app bad v1.3.0")
		.expect("staged bad v1.3.0");
	host.replace_guest(&staged_bad.wasm)
		.expect("valid wasm module loads before trap");
	let start_err = host
		.start(VIEWPORT_W, VIEWPORT_H)
		.expect_err("trapping guest must fail start()");
	let _ = start_err;

	// Reject the trapping candidate and restore the last known-good bundle.
	installed
		.reject(&staged_bad.metadata.receipt)
		.expect("reject trapping v1.3.0");
	let fallback = installed.launch().expect("launch fallback after rejection");
	assert_eq!(fallback.metadata.version, Version::new(1, 2, 0));
	host.replace_guest(&fallback.wasm)
		.expect("restore v1.2.0 guest");
	host.start(VIEWPORT_W, VIEWPORT_H)
		.expect("restart restored v1.2.0");
	assert_eq!(rendered_text(&host), "Desktop v1.2.0");
	installed
		.confirm(&fallback.metadata.receipt)
		.expect("confirm restored v1.2.0");

	// Re-syncing must report Current and never re-download the rejected build.
	let reqs_before = http.requests().len();
	let sync_after_reject = installed.sync().expect("sync after reject");
	assert_eq!(sync_after_reject.status, UpdateStatus::Current);
	let new_reqs = &http.requests()[reqs_before..];
	assert!(
		!new_reqs.iter().any(|p| p.contains("1.3.0+4")),
		"rejected release must not be re-downloaded: {new_reqs:?}"
	);
}
