#![cfg(all(
	feature = "app-core",
	not(feature = "updates"),
	not(feature = "dev-reload")
))]
#![allow(unsafe_code)]

//! Verifies that a slim `app-core` host built without `updates`,
//! `codepush-http`, `dev-reload`, `rive`, `wat`, or `detailed-errors` still
//! exports the C ABI symbols cleanly and executes binary `.wasm` guests.

use std::mem::MaybeUninit;
use std::ptr;
use std::slice;

use leptoskit_bridge_ffi::Buffer;
use leptoskit_bridge_ffi::app::create;
use leptoskit_bridge_ffi::app::lk_app_destroy;
use leptoskit_bridge_ffi::app::lk_app_has_rive;
use leptoskit_bridge_ffi::app::lk_app_start;
use leptoskit_bridge_ffi::development::lk_dev_destroy;
use leptoskit_bridge_ffi::development::lk_dev_error;
use leptoskit_bridge_ffi::development::lk_dev_next;
use leptoskit_bridge_ffi::development::lk_dev_open;
use leptoskit_bridge_ffi::lk_buffer_release;
use leptoskit_bridge_ffi::updates::lk_bundle_entry;
use leptoskit_bridge_ffi::updates::lk_updates_confirm;
use leptoskit_bridge_ffi::updates::lk_updates_destroy;
use leptoskit_bridge_ffi::updates::lk_updates_error;
use leptoskit_bridge_ffi::updates::lk_updates_launch;
use leptoskit_bridge_ffi::updates::lk_updates_observe_rollout;
use leptoskit_bridge_ffi::updates::lk_updates_open;
use leptoskit_bridge_ffi::updates::lk_updates_reject;
use leptoskit_bridge_ffi::updates::lk_updates_snooze_rollout_until;
use leptoskit_bridge_ffi::updates::lk_updates_sync;

fn take(buffer: Buffer) -> String {
	// SAFETY: Each owned output buffer is copied then released exactly once.
	let bytes = unsafe {
		let bytes = slice::from_raw_parts(buffer.data, buffer.len).to_vec();
		lk_buffer_release(buffer);
		bytes
	};
	String::from_utf8(bytes).expect("UTF-8 diagnostic")
}

/// Minimal binary `.wasm` module exporting `memory`, `leptoskit_main`, and
/// `leptoskit_event` (returns 0), requiring no WAT parser.
#[rustfmt::skip]
const MINIMAL_WASM_GUEST: &[u8] = &[
	0x00, 0x61, 0x73, 0x6d, // \0asm
	0x01, 0x00, 0x00, 0x00, // version 1
	// Type section: 2 types
	//   type 0: () -> ()
	//   type 1: (i64, i32, i32, i32) -> (i32)
	0x01, 0x0c, 0x02,
	0x60, 0x00, 0x00,
	0x60, 0x04, 0x7e, 0x7f, 0x7f, 0x7f, 0x01, 0x7f,
	// Function section: func 0 -> type 0, func 1 -> type 1
	0x03, 0x03, 0x02, 0x00, 0x01,
	// Memory section: 1 memory, min 1 page
	0x05, 0x03, 0x01, 0x00, 0x01,
	// Export section: "memory", "leptoskit_main", "leptoskit_event"
	0x07, 0x2d, 0x03,
	0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00,
	0x0e, b'l', b'e', b'p', b't', b'o', b's', b'k', b'i', b't', b'_', b'm', b'a', b'i', b'n', 0x00, 0x00,
	0x0f, b'l', b'e', b'p', b't', b'o', b's', b'k', b'i', b't', b'_', b'e', b'v', b'e', b'n', b't', 0x00, 0x01,
	// Code section: func 0 = empty, func 1 = i32.const 0
	0x0a, 0x09, 0x02,
	0x02, 0x00, 0x0b,
	0x04, 0x00, 0x41, 0x00, 0x0b,
];

#[test]
fn disabled_updates_and_dev_reload_stubs_report_diagnostics() {
	let mut error = MaybeUninit::uninit();
	let mut wasm = MaybeUninit::uninit();

	// SAFETY: All pointers are valid for their calls; owned buffers are freed.
	unsafe {
		let updates = lk_updates_open(
			ptr::null(),
			0,
			ptr::null(),
			0,
			ptr::null(),
			0,
			error.as_mut_ptr(),
		);
		assert!(updates.is_null());
		assert!(take(error.assume_init_read()).contains("not enabled"));

		assert_eq!(
			lk_updates_launch(ptr::null_mut(), wasm.as_mut_ptr(), error.as_mut_ptr()),
			-1
		);
		assert_eq!(lk_updates_sync(ptr::null_mut(), error.as_mut_ptr()), -1);
		assert_eq!(
			lk_updates_observe_rollout(ptr::null_mut(), ptr::null(), 0, error.as_mut_ptr()),
			-1
		);
		assert_eq!(lk_updates_snooze_rollout_until(ptr::null_mut(), 0), -1);
		assert_eq!(lk_updates_confirm(ptr::null_mut(), ptr::null(), 0), -1);
		assert_eq!(lk_updates_reject(ptr::null_mut(), ptr::null(), 0), -1);
		assert!(take(lk_updates_error(ptr::null_mut())).contains("not enabled"));
		lk_updates_destroy(ptr::null_mut());

		assert_eq!(
			lk_bundle_entry(ptr::null(), 0, wasm.as_mut_ptr(), error.as_mut_ptr()),
			-1
		);
		assert!(take(error.assume_init_read()).contains("not enabled"));

		let dev = lk_dev_open(ptr::null(), 0, ptr::null(), 0, error.as_mut_ptr());
		assert!(dev.is_null());
		assert!(take(error.assume_init_read()).contains("not enabled"));
		assert_eq!(lk_dev_next(ptr::null_mut(), wasm.as_mut_ptr()), -1);
		assert!(take(lk_dev_error(ptr::null_mut())).contains("not enabled"));
		lk_dev_destroy(ptr::null_mut());
	}
}

#[test]
fn slim_app_core_runs_binary_wasm_guest() {
	let mut error = MaybeUninit::uninit();

	// SAFETY: Guest bytes live for `create`, and the app is destroyed once.
	unsafe {
		let app = create(
			MINIMAL_WASM_GUEST.as_ptr(),
			MINIMAL_WASM_GUEST.len(),
			error.as_mut_ptr(),
			|_| Ok(()),
		);
		assert!(!app.is_null());
		assert_eq!(lk_app_start(app, 320.0, 640.0), 0);
		assert_eq!(lk_app_has_rive(app), 0);
		lk_app_destroy(app);
	}
}
