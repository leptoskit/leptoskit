#![cfg(feature = "updates")]
#![allow(unsafe_code)]

use std::fs;
use std::mem::MaybeUninit;
use std::ptr;
use std::slice;

use leptoskit_bridge_ffi::Buffer;
#[cfg(feature = "codepush-http")]
use leptoskit_bridge_ffi::app::App;
use leptoskit_bridge_ffi::lk_buffer_release;
use leptoskit_bridge_ffi::updates::*;
use leptoskit_codepush::bundle_directory;
use serde_json::Value;
use tempfile::TempDir;

#[path = "updates/rollout.rs"]
mod rollout;

fn take(buffer: Buffer) -> Vec<u8> {
	// SAFETY: Each owned output buffer is copied then released exactly once.
	unsafe {
		let bytes = slice::from_raw_parts(buffer.data, buffer.len).to_vec();
		lk_buffer_release(buffer);
		bytes
	}
}

fn fixture() -> (TempDir, Vec<u8>, Vec<u8>, String) {
	fixture_with(
		&serde_json::json!({"abi": 1, "shell": "test-shell", "plugins": []}),
		&serde_json::json!({"abi": 1, "shell": "test-shell", "plugins": []}),
	)
}

/// A store build whose signed guest runtime and trusted host runtime are
/// supplied separately, so tests can cross the legacy/versioned boundary.
fn fixture_with(
	guest_runtime: &Value,
	host_runtime: &Value,
) -> (TempDir, Vec<u8>, Vec<u8>, String) {
	let temporary = TempDir::new().unwrap();
	let source = temporary.path().join("demo/release");
	let container = temporary.path().join("embedded.lkb");
	let directory = temporary
		.path()
		.join("installed")
		.to_str()
		.unwrap()
		.to_owned();
	let runtime = guest_runtime.clone();
	let configuration = serde_json::to_vec(&serde_json::json!({
		"enabled": false,
		"app": "demo",
		"channel": "production",
		"server": "https://updates.example.invalid",
		"public_keys": [],
		"runtime": host_runtime,
		"allow_http": false
	}))
	.unwrap();

	fs::create_dir_all(&source).unwrap();
	// A structurally valid module with no native exports: the updater must
	// preserve its receipt so the UI runtime can report construction failure.
	fs::write(source.join("app.wasm"), b"\0asm\x01\0\0\0").unwrap();
	fs::write(
		source.join("runtime.json"),
		serde_json::to_vec(&runtime).unwrap(),
	)
	.unwrap();
	bundle_directory(&source, &container).unwrap();
	let embedded = fs::read(container).unwrap();
	(temporary, configuration, embedded, directory)
}

fn open_fixture(configuration: &[u8], embedded: &[u8], directory: &str) -> *mut Updates {
	let mut error = MaybeUninit::uninit();

	// SAFETY: The input slices outlive this call and diagnostic storage is
	// writable.
	unsafe {
		let updates = lk_updates_open(
			configuration.as_ptr(),
			configuration.len(),
			embedded.as_ptr(),
			embedded.len(),
			directory.as_ptr(),
			directory.len(),
			error.as_mut_ptr(),
		);
		assert!(
			!updates.is_null(),
			"{}",
			String::from_utf8_lossy(&take(error.assume_init()))
		);
		updates
	}
}

fn assert_invalid_configuration(length: usize, message: &str) {
	let mut error = MaybeUninit::uninit();

	// SAFETY: Malformed slices fail validation before dereference; output is
	// writable.
	unsafe {
		assert!(
			lk_updates_open(
				ptr::null(),
				length,
				ptr::null(),
				0,
				ptr::null(),
				0,
				error.as_mut_ptr()
			)
			.is_null()
		);
		assert!(
			String::from_utf8(take(error.assume_init()))
				.unwrap()
				.contains(message)
		);
	}
}

#[test]
fn overlapping_open_reports_a_diagnostic_until_destroy_releases_the_store() {
	let (_temporary, configuration, embedded, directory) = fixture();
	let mut error = MaybeUninit::uninit();

	// SAFETY: Inputs outlive the calls, each owner stays on this thread,
	// and the failed open's diagnostic is released exactly once.
	unsafe {
		let owner = open_fixture(&configuration, &embedded, &directory);
		let competing = lk_updates_open(
			configuration.as_ptr(),
			configuration.len(),
			embedded.as_ptr(),
			embedded.len(),
			directory.as_ptr(),
			directory.len(),
			error.as_mut_ptr(),
		);
		assert!(competing.is_null());
		assert!(
			String::from_utf8(take(error.assume_init()))
				.unwrap()
				.contains("already owned")
		);
		lk_updates_destroy(owner);
		let replacement = open_fixture(&configuration, &embedded, &directory);
		lk_updates_destroy(replacement);
	}
}

#[test]
#[cfg(feature = "codepush-http")]
fn launch_transfers_independent_buffers_and_preserves_receipt_for_runtime_validation() {
	let (_temporary, configuration, embedded, directory) = fixture();
	let mut wasm = MaybeUninit::uninit();
	let mut metadata = MaybeUninit::uninit();

	// SAFETY: All input/output storage remains live for calls; this test owns
	// the updater exclusively and releases each output allocation once.
	unsafe {
		let updates = open_fixture(&configuration, &embedded, &directory);
		assert_eq!(
			lk_updates_launch(updates, wasm.as_mut_ptr(), metadata.as_mut_ptr()),
			0
		);
		let metadata: Value = serde_json::from_slice(&take(metadata.assume_init())).unwrap();
		assert_eq!(metadata["version"], "0.1.0");
		assert_eq!(metadata["build"], 1);
		assert_eq!(metadata["candidate"], false);
		let receipt = metadata["receipt"].as_str().unwrap();
		assert_ne!(receipt, "");

		let mut report = MaybeUninit::uninit();
		assert_eq!(lk_updates_sync(updates, report.as_mut_ptr()), 0);
		let report: Value = serde_json::from_slice(&take(report.assume_init())).unwrap();
		assert_eq!(report["status"], "current");
		assert_eq!(report["version"], "0.1.0");
		assert_eq!(report["contract"], "legacy");
		assert_eq!(lk_updates_confirm(updates, ptr::null(), 1), -1);
		assert!(
			String::from_utf8(take(lk_updates_error(updates)))
				.unwrap()
				.contains("null")
		);
		assert_eq!(
			lk_updates_confirm(updates, receipt.as_ptr(), receipt.len()),
			0
		);
		assert_eq!(take(lk_updates_error(updates)), [] as [u8; 0]);
		lk_updates_destroy(updates);

		// Wasm remains owned after the updater is destroyed. The runtime,
		// rather than FFI launch, validates its import/export contract on the
		// UI thread.
		let wasm = take(wasm.assume_init());
		assert_eq!(wasm, b"\0asm\x01\0\0\0");
		assert!(App::new(&wasm).is_err());
	}
}

#[test]
#[cfg(feature = "codepush-http")]
fn versioned_contract_states_reach_the_native_update_report() {
	let protocol = serde_json::json!({"guest_abi": 1, "bridge": 1});
	let requirements = serde_json::json!({
		"format_version": 1,
		"protocol": protocol,
		"required": []
	});
	let descriptor = |plugins: Value| {
		serde_json::json!({
			"format_version": 1,
			"platform": "ios",
			"flavor": "ios",
			"experimental": false,
			"protocol": {"guest_abi": 1, "bridge": 1},
			"capabilities": [],
			"plugins": plugins
		})
	};
	let guest = |plugins: Value| {
		serde_json::json!({
			"abi": 1,
			"shell": "test-shell",
			"plugins": plugins,
			"format_version": 2,
			"requirements": requirements
		})
	};
	let host = |grants: Value, plugins: Value| {
		serde_json::json!({
			"abi": 1,
			"shell": "test-shell",
			"plugins": grants,
			"format_version": 2,
			"host": descriptor(plugins)
		})
	};

	for (guest_runtime, host_runtime, expected) in [
		(
			guest(serde_json::json!([])),
			host(serde_json::json!([]), serde_json::json!([])),
			"verified",
		),
		(
			guest(serde_json::json!(["echo"])),
			host(
				serde_json::json!(["echo"]),
				serde_json::json!([{
					"name": "echo",
					"state": "unsupported",
					"detail": "this host does not run it"
				}]),
			),
			"incomplete",
		),
	] {
		let (_temporary, configuration, embedded, directory) =
			fixture_with(&guest_runtime, &host_runtime);
		let mut report = MaybeUninit::uninit();

		// SAFETY: The trusted configuration and embedded container outlive the
		// owner; the report points at writable storage and is released once.
		unsafe {
			let updates = open_fixture(&configuration, &embedded, &directory);
			assert_eq!(lk_updates_sync(updates, report.as_mut_ptr()), 0);
			let report: Value = serde_json::from_slice(&take(report.assume_init())).unwrap();
			assert_eq!(report["status"], "current");
			assert_eq!(report["contract"], expected);
			lk_updates_destroy(updates);
		}
	}
}

#[test]
fn null_owner_and_invalid_open_inputs_fail_with_owned_diagnostics() {
	let mut output = MaybeUninit::uninit();

	// SAFETY: Null handles are accepted; invalid foreign slices fail before
	// dereference. Every diagnostic allocation is released once.
	unsafe {
		assert_invalid_configuration(1, "null");
		assert_invalid_configuration(usize::MAX, "exceeds");
		assert!(
			lk_updates_open(
				ptr::null(),
				0,
				ptr::null(),
				0,
				ptr::null(),
				0,
				ptr::null_mut()
			)
			.is_null()
		);
		assert_eq!(
			lk_updates_launch(ptr::null_mut(), output.as_mut_ptr(), ptr::null_mut()),
			-1
		);
		assert_eq!(lk_updates_sync(ptr::null_mut(), output.as_mut_ptr()), -1);
		assert_eq!(lk_updates_confirm(ptr::null_mut(), ptr::null(), 0), -1);
		assert_eq!(lk_updates_reject(ptr::null_mut(), ptr::null(), 0), -1);
		assert_eq!(
			take(lk_updates_error(ptr::null_mut())),
			b"invalid update owner"
		);
		lk_updates_destroy(ptr::null_mut());
	}
}

#[test]
fn invalid_output_and_receipt_arguments_do_not_consume_the_owner() {
	let (_temporary, configuration, embedded, directory) = fixture();
	let mut output = MaybeUninit::uninit();

	// SAFETY: The owner and output storage are exclusively borrowed, while
	// malformed/null input slices are rejected without dereference.
	unsafe {
		let updates = open_fixture(&configuration, &embedded, &directory);
		assert_eq!(
			lk_updates_launch(updates, output.as_mut_ptr(), output.as_mut_ptr()),
			-1
		);
		assert!(
			String::from_utf8(take(lk_updates_error(updates)))
				.unwrap()
				.contains("distinct")
		);
		assert_eq!(lk_updates_sync(updates, ptr::null_mut()), -1);
		assert_eq!(lk_updates_reject(updates, ptr::null(), usize::MAX), -1);
		assert!(
			String::from_utf8(take(lk_updates_error(updates)))
				.unwrap()
				.contains("exceeds")
		);
		assert_eq!(lk_updates_reject(updates, [255].as_ptr(), 1), -1);
		assert!(
			String::from_utf8(take(lk_updates_error(updates)))
				.unwrap()
				.contains("UTF-8")
		);
		#[cfg(feature = "codepush-http")]
		{
			assert_eq!(lk_updates_sync(updates, output.as_mut_ptr()), 0);
			take(output.assume_init());
		}
		#[cfg(not(feature = "codepush-http"))]
		{
			assert_eq!(lk_updates_sync(updates, output.as_mut_ptr()), -1);
			assert!(
				String::from_utf8(take(lk_updates_error(updates)))
					.unwrap()
					.contains("HTTP")
			);
		}
		lk_updates_destroy(updates);
	}
}

#[test]
fn recovered_selector_diagnostic_is_visible_to_native_hosts() {
	let (_temporary, configuration, embedded, directory) = fixture();
	fs::create_dir_all(&directory).unwrap();
	fs::write(
		std::path::Path::new(&directory).join("state.json"),
		b"broken selector",
	)
	.unwrap();
	let mut wasm = MaybeUninit::uninit();
	let mut metadata = MaybeUninit::uninit();

	// SAFETY: The updater and outputs are exclusively borrowed until destroy;
	// all output allocations are transferred back exactly once.
	unsafe {
		let updates = open_fixture(&configuration, &embedded, &directory);
		assert_eq!(
			lk_updates_launch(updates, wasm.as_mut_ptr(), metadata.as_mut_ptr()),
			0
		);
		let metadata: Value = serde_json::from_slice(&take(metadata.assume_init())).unwrap();
		assert!(metadata["recovery"].as_str().unwrap().contains("selector"));
		take(wasm.assume_init());
		lk_updates_destroy(updates);
	}
}

#[test]
fn empty_directory_and_failed_reject_report_diagnostics() {
	let (_temporary, configuration, embedded, directory) = fixture();
	let mut error = MaybeUninit::uninit();
	let mut wasm = MaybeUninit::uninit();
	let mut metadata = MaybeUninit::uninit();

	// SAFETY: Inputs outlive each call, the owner is used on this thread only,
	// and every returned buffer is released once.
	unsafe {
		assert!(
			lk_updates_open(
				configuration.as_ptr(),
				configuration.len(),
				embedded.as_ptr(),
				embedded.len(),
				ptr::null(),
				0,
				error.as_mut_ptr(),
			)
			.is_null()
		);
		assert!(
			String::from_utf8(take(error.assume_init()))
				.unwrap()
				.contains("directory is empty")
		);

		let updates = open_fixture(&configuration, &embedded, &directory);
		assert_eq!(
			lk_updates_launch(updates, wasm.as_mut_ptr(), metadata.as_mut_ptr()),
			0
		);
		take(wasm.assume_init());
		let metadata: Value = serde_json::from_slice(&take(metadata.assume_init())).unwrap();
		let receipt = metadata["receipt"].as_str().unwrap();

		// The store baseline has no earlier release to fall back to.
		assert_eq!(
			lk_updates_reject(updates, receipt.as_ptr(), receipt.len()),
			-1
		);
		assert!(
			String::from_utf8(take(lk_updates_error(updates)))
				.unwrap()
				.contains("working baseline failed")
		);
		// An empty receipt is a stale one, not a null-pointer dereference.
		assert_eq!(lk_updates_confirm(updates, ptr::null(), 0), -1);
		assert!(
			String::from_utf8(take(lk_updates_error(updates)))
				.unwrap()
				.contains("stale launch receipt")
		);
		assert_eq!(
			lk_updates_confirm(updates, receipt.as_ptr(), receipt.len()),
			0
		);
		assert_eq!(take(lk_updates_error(updates)), [] as [u8; 0]);
		lk_updates_destroy(updates);
	}
}

#[test]
fn bundle_entry_copies_the_verified_guest_or_reports_why_not() {
	let (_temporary, _configuration, embedded, _directory) = fixture();
	let mut wasm = MaybeUninit::uninit();
	let mut error = MaybeUninit::uninit();

	// SAFETY: Inputs outlive each call and exactly one output buffer is
	// written per call, which is released once.
	unsafe {
		assert_eq!(
			lk_bundle_entry(
				embedded.as_ptr(),
				embedded.len(),
				wasm.as_mut_ptr(),
				error.as_mut_ptr()
			),
			0
		);
		assert_eq!(take(wasm.assume_init()), b"\0asm\x01\0\0\0");

		let mut wasm = MaybeUninit::uninit();
		let mut error = MaybeUninit::uninit();
		let truncated = &embedded[..embedded.len() / 2];
		assert_eq!(
			lk_bundle_entry(
				truncated.as_ptr(),
				truncated.len(),
				wasm.as_mut_ptr(),
				error.as_mut_ptr()
			),
			-1
		);
		assert_ne!(take(error.assume_init()), [] as [u8; 0]);

		let mut error = MaybeUninit::uninit();
		assert_eq!(
			lk_bundle_entry(ptr::null(), 1, wasm.as_mut_ptr(), error.as_mut_ptr()),
			-1
		);
		assert!(
			String::from_utf8(take(error.assume_init()))
				.unwrap()
				.contains("null")
		);
		assert_eq!(
			lk_bundle_entry(
				embedded.as_ptr(),
				embedded.len(),
				ptr::null_mut(),
				ptr::null_mut()
			),
			-1
		);
	}
}

#[test]
fn a_provenance_policy_reaches_the_update_store_and_must_be_valid() {
	let (_temporary, configuration, embedded, directory) = fixture();
	let mut configuration: Value = serde_json::from_slice(&configuration).unwrap();
	configuration["provenance"] = serde_json::json!({
		"repository": "https://github.com/example/demo",
		"approvers": ["b".repeat(64)],
		"threshold": 1
	});
	let valid = serde_json::to_vec(&configuration).unwrap();
	configuration["provenance"]["threshold"] = 2.into();
	let unreachable = serde_json::to_vec(&configuration).unwrap();
	let mut wasm = MaybeUninit::uninit();
	let mut metadata = MaybeUninit::uninit();

	let mut error = MaybeUninit::uninit();

	// SAFETY: Inputs outlive the calls, the owner stays on this thread, and
	// every output allocation is released once.
	unsafe {
		// The store-shipped bundle needs no approvals.
		let updates = open_fixture(&valid, &embedded, &directory);
		assert_eq!(
			lk_updates_launch(updates, wasm.as_mut_ptr(), metadata.as_mut_ptr()),
			0
		);
		take(wasm.assume_init());
		take(metadata.assume_init());
		lk_updates_destroy(updates);

		assert!(
			lk_updates_open(
				unreachable.as_ptr(),
				unreachable.len(),
				embedded.as_ptr(),
				embedded.len(),
				directory.as_ptr(),
				directory.len(),
				error.as_mut_ptr(),
			)
			.is_null()
		);
		assert!(
			String::from_utf8(take(error.assume_init()))
				.unwrap()
				.contains("provenance")
		);
	}
}

#[test]
fn launch_staged_returns_zero_when_idle_and_cleanup_reports_json() {
	let (_temporary, configuration, embedded, directory) = fixture();
	let mut wasm = MaybeUninit::uninit();
	let mut metadata = MaybeUninit::uninit();
	let mut report = MaybeUninit::uninit();

	// SAFETY: All pointers address live storage and outputs are released once.
	unsafe {
		let updates = open_fixture(&configuration, &embedded, &directory);
		assert_eq!(
			lk_updates_launch_staged(updates, wasm.as_mut_ptr(), metadata.as_mut_ptr()),
			0
		);
		assert_eq!(lk_updates_cleanup(updates, report.as_mut_ptr()), 0);
		let json: Value = serde_json::from_slice(&take(report.assume_init())).unwrap();
		assert_eq!(json["removed_releases"], 0);
		assert_eq!(json["removed_temp_files"], 0);
		assert_eq!(json["bytes_reclaimed"], 0);
		lk_updates_destroy(updates);
	}
}

#[test]
#[cfg(all(feature = "app", feature = "codepush-http"))]
fn lk_app_replace_guest_rejects_corrupt_wasm_and_preserves_running_app() {
	use leptoskit_bridge_ffi::app::lk_app_destroy;
	use leptoskit_bridge_ffi::app::lk_app_error;
	use leptoskit_bridge_ffi::app::lk_app_replace_guest;

	// Build a minimal valid guest module matching the native ABI.
	let valid_guest = br#"(module
		(import "leptoskit" "node_create" (func $create (param i64 i32)))
		(import "leptoskit" "commit" (func $commit))
		(memory (export "memory") 1)
		(func (export "leptoskit_main")
			(call $create (i64.const 1) (i32.const 0)) (call $commit))
		(func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) i32.const 0)
	)"#;

	let app = Box::into_raw(Box::new(App::new(valid_guest).unwrap()));

	// SAFETY: `app` is exclusively owned by this test and destroyed once below.
	unsafe {
		// Invalid Wasm must fail cleanly without panicking or corrupting `app`.
		let invalid = b"not valid wasm";
		assert_eq!(
			lk_app_replace_guest(app, invalid.as_ptr(), invalid.len()),
			-1
		);
		let err = String::from_utf8(take(lk_app_error(app))).unwrap();
		assert!(!err.is_empty());

		// Valid replacement succeeds and leaves the app ready to start.
		assert_eq!(
			lk_app_replace_guest(app, valid_guest.as_ptr(), valid_guest.len()),
			0
		);
		assert_eq!(take(lk_app_error(app)), [] as [u8; 0]);

		lk_app_destroy(app);
	}
}
