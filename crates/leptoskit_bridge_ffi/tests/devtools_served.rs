//! An app nobody launched with a hub, such as the LeptosKit app on a phone:
//! it reports to the hub that the server of the guest it runs names, and to
//! none while it runs a guest whose server names none.
//!
//! The report is the process's, so this file holds one test that walks
//! through every step in order.

#![cfg(all(
	feature = "devtools",
	feature = "dev-reload",
	not(target_arch = "wasm32")
))]
#![allow(unsafe_code)]

use std::mem::MaybeUninit;

use leptoskit_bridge_ffi::Buffer;
use leptoskit_bridge_ffi::app::*;
use leptoskit_bridge_ffi::development::lk_dev_destroy;
use leptoskit_bridge_ffi::development::lk_dev_next;
use leptoskit_bridge_ffi::development::lk_dev_open;
use leptoskit_bridge_ffi::devtools::lk_devtools_active;
use leptoskit_bridge_ffi::lk_buffer_release;
use leptoskit_codepush::dev::HUB_HEADER;
use leptoskit_codepush::hash_bytes;

#[path = "../../leptoskit_devtools/tests/support/hub.rs"]
mod hub;

use hub::Hub;

/// A guest that shows `text`.
fn guest(text: &str) -> String {
	let props = format!("{{\"text\":\"{text}\"}}");
	format!(
		r#"(module
  (import "leptoskit" "node_create" (func $create (param i64 i32)))
  (import "leptoskit" "node_set_props" (func $props (param i64 i32 i32)))
  (import "leptoskit" "commit" (func $commit))
  (memory (export "memory") 1)
  (data (i32.const 0) "{}")
  (func (export "leptoskit_main")
    (call $create (i64.const 1) (i32.const 1))
    (call $props (i64.const 1) (i32.const 0) (i32.const {}))
    (call $commit))
  (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) (i32.const 0)))"#,
		props.replace('"', "\\22"),
		props.len(),
	)
}

/// Has the server offer a guest that shows `text`, and name `hub` with it.
fn offer(server: &Hub, text: &str, hub: Option<&str>) {
	let wasm = guest(text);
	let hub = hub.map_or_else(String::new, |hub| format!("{HUB_HEADER}: {hub}\r\n"));
	server.page(
		"/guest",
		format!(
			"HTTP/1.1 200 OK\r\nETag: \"{}\"\r\n{hub}Content-Length: {}\r\nConnection: \
			 close\r\n\r\n{wasm}",
			hash_bytes(wasm.as_bytes()),
			wasm.len()
		),
	);
}

/// Follows the server and starts an app from the guest it serves, as a
/// phone does.
fn receive(server: &Hub) -> *mut App {
	let url = format!("{}/guest", server.url);
	let mut error = MaybeUninit::<Buffer>::uninit();
	let mut wasm = MaybeUninit::<Buffer>::uninit();
	let mut diagnostic = MaybeUninit::uninit();
	// SAFETY: Every input lives for its call and every output is writable;
	// each owner and buffer is released once, on this thread.
	unsafe {
		let development = lk_dev_open(
			url.as_ptr(),
			url.len(),
			std::ptr::null(),
			0,
			error.as_mut_ptr(),
		);
		assert!(!development.is_null());
		assert_eq!(lk_dev_next(development, wasm.as_mut_ptr()), 1);
		let wasm = wasm.assume_init();
		let app = create(wasm.data, wasm.len, diagnostic.as_mut_ptr(), |_| Ok(()));
		lk_buffer_release(wasm);
		lk_dev_destroy(development);
		assert!(!app.is_null());
		assert_eq!(lk_app_start(app, 320.0, 480.0), 0);
		lk_buffer_release(lk_app_render(app));
		app
	}
}

#[test]
fn an_app_reports_to_the_hub_of_the_server_its_guest_came_from() {
	let (server, other) = (Hub::start(), Hub::start());

	// `leptoskit dev` names no hub to a phone.
	offer(&server, "Quiet", None);
	let quiet = receive(&server);
	assert_eq!(lk_devtools_active(), 0);

	// Only a path names a hub: an address could lead anywhere.
	offer(&server, "Elsewhere", Some(&other.url));
	let elsewhere = receive(&server);
	assert_eq!(lk_devtools_active(), 0);

	offer(&server, "Shown", Some("/"));
	let shown = receive(&server);
	assert_eq!(lk_devtools_active(), 1);
	let (session, snapshot) = server.snapshot(0);
	assert_eq!(snapshot.tree.nodes[0].text.as_deref(), Some("Shown"));

	// The next guest's server names its own.
	offer(&other, "Other", Some("/"));
	let next = receive(&other);
	let (_, snapshot) = other.snapshot(0);
	assert_eq!(snapshot.tree.nodes[0].text.as_deref(), Some("Other"));
	let still_open = server.shared.state.lock().unwrap().open.contains(&session);
	assert!(!still_open);

	for app in [quiet, elsewhere, shown, next] {
		// SAFETY: Each app is live and destroyed once on this thread.
		unsafe { lk_app_destroy(app) };
	}
}
