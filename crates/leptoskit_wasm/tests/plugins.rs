mod common;

use leptoskit_bridge::Bytes;
use leptoskit_bridge::Error;
use leptoskit_bridge::Event;
use leptoskit_bridge::MethodId;
use leptoskit_native::HeadlessBackend;
use leptoskit_wasm::WasmError;
use leptoskit_wasm::WasmHost;

const ECHO_METHOD: MethodId = MethodId(7);

fn host(main: &str, ready: &str) -> WasmHost<HeadlessBackend> {
	let module = format!(
		r#"(module
			(import "leptoskit_plugins_v1" "submit" (func $submit (param i32 i32 i32 i32) (result i64)))
			(import "leptoskit_plugins_v1" "result_len" (func $len (param i64) (result i64)))
			(import "leptoskit_plugins_v1" "take_result" (func $take (param i64 i32 i32) (result i64)))
			(import "leptoskit_plugins_v1" "event_info" (func $info (param i32) (result i32)))
			(import "leptoskit_plugins_v1" "take_event" (func $event (param i32 i32) (result i64)))
			(memory (export "memory") 1)
			(data (i32.const 0) "hello")
			(global $id (mut i64) (i64.const 0))
			(func (export "leptoskit_main") {main})
			(func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) i32.const 0)
			(func (export "leptoskit_plugins_ready") {ready})
		)"#
	);
	WasmHost::headless(module.as_bytes()).unwrap()
}

#[test]
fn binary_call_round_trip_preserves_bytes_and_consumes_once() {
	let mut host = host(
		"(global.set $id (call $submit (i32.const 0) (i32.const 7) (i32.const 0) (i32.const 5)))",
		r"
		(if (i64.ne (call $len (global.get $id)) (i64.const 5)) (then unreachable))
		(if (i64.ne (call $take (global.get $id) (i32.const 16) (i32.const 4)) (i64.const -6))
			(then unreachable))
		(if (i64.ne (call $take (global.get $id) (i32.const 16) (i32.const 5)) (i64.const 5))
			(then unreachable))
		(if (i32.ne (i32.load8_u (i32.const 16)) (i32.const 104)) (then unreachable))
		(if (i64.ne (call $len (global.get $id)) (i64.const -9)) (then unreachable))
		",
	);
	let plugin = host.plugins().register("echo", [ECHO_METHOD]).unwrap();
	host.plugins().grant(plugin, ECHO_METHOD, true).unwrap();
	host.start(100.0, 100.0).unwrap();
	let request = host.plugins().next_request().unwrap();
	assert_eq!(request.payload.as_ref(), b"hello");
	host.plugins()
		.complete(request.id, Ok(request.payload))
		.unwrap();
	host.wake_plugins().unwrap();
	assert_eq!(host.plugins().buffered_bytes(), 0);
}

/// A native build leaves out a plugin the platform can't run instead of
/// registering a stand-in, so resolving its name is what reports
/// `Unavailable` to the guest.
#[test]
fn an_unregistered_plugin_resolves_to_unavailable_without_queueing_work() {
	let module = r#"(module
		(import "leptoskit_plugins_v1" "resolve" (func $resolve (param i32 i32) (result i64)))
		(memory (export "memory") 1)
		(data (i32.const 0) "hapticsecho")
		(func (export "leptoskit_main")
			;; -(Unavailable as i32) - 1
			(if (i64.ne (call $resolve (i32.const 0) (i32.const 7)) (i64.const -2))
				(then unreachable))
			(if (i64.lt_s (call $resolve (i32.const 7) (i32.const 4)) (i64.const 0))
				(then unreachable)))
		(func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) i32.const 0)
	)"#;
	let mut host = WasmHost::headless(module.as_bytes()).unwrap();
	host.plugins().register("echo", [ECHO_METHOD]).unwrap();
	host.start(100.0, 100.0).unwrap();
	assert!(host.plugins().next_request().is_none());
}

#[test]
fn denied_calls_do_not_read_guest_memory_or_queue_work() {
	let mut host = host(
		r"(if (i64.ne
			(call $submit (i32.const 0) (i32.const 7) (i32.const -1) (i32.const 5))
			(i64.const -3)) (then unreachable))",
		"",
	);
	host.plugins().register("echo", [ECHO_METHOD]).unwrap();
	host.start(100.0, 100.0).unwrap();
	assert!(host.plugins().next_request().is_none());
}

#[test]
fn invalid_guest_pointer_traps_before_allocating_a_request() {
	let mut host = host(
		"(drop (call $submit (i32.const 0) (i32.const 7) (i32.const 65534) (i32.const 5)))",
		"",
	);
	let plugin = host.plugins().register("echo", [ECHO_METHOD]).unwrap();
	host.plugins().grant(plugin, ECHO_METHOD, true).unwrap();
	assert!(host.start(100.0, 100.0).is_err());
	assert!(host.plugins().next_request().is_none());
	assert_eq!(host.plugins().buffered_bytes(), 0);
}

#[test]
fn invalid_destination_does_not_lose_reply() {
	let mut host = host(
		"(global.set $id (call $submit (i32.const 0) (i32.const 7) (i32.const 0) (i32.const 0)))",
		"(drop (call $take (global.get $id) (i32.const 65535) (i32.const 5)))",
	);
	let plugin = host.plugins().register("echo", [ECHO_METHOD]).unwrap();
	host.plugins().grant(plugin, ECHO_METHOD, true).unwrap();
	host.start(100.0, 100.0).unwrap();
	let request = host.plugins().next_request().unwrap();
	host.plugins()
		.complete(request.id, Ok(Bytes::from_static(b"reply")))
		.unwrap();
	assert!(host.wake_plugins().is_err());
	assert_eq!(
		host.plugins().take_result(request.id).unwrap(),
		Some(Ok(Bytes::from_static(b"reply")))
	);
}

#[test]
fn resource_reply_commits_only_after_a_successful_guest_copy() {
	use std::sync::Arc;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	struct Lease {
		commits: Arc<AtomicUsize>,
		discards: Arc<AtomicUsize>,
		committed: bool,
	}
	impl leptoskit_bridge::ReplyGuard for Lease {
		fn commit(&mut self) {
			assert!(!self.committed, "resource must transfer exactly once");
			self.committed = true;
			self.commits.fetch_add(1, Ordering::SeqCst);
		}
	}
	impl Drop for Lease {
		fn drop(&mut self) {
			if !self.committed {
				self.discards.fetch_add(1, Ordering::SeqCst);
			}
		}
	}
	for (attempt, traps) in [
		(
			"(drop (call $take (global.get $id) (i32.const 65534) (i32.const 6)))",
			true,
		),
		(
			"(if (i64.ne (call $take (global.get $id) (i32.const 20) (i32.const 5)) (i64.const \
			 -6)) (then unreachable))",
			false,
		),
	] {
		let ready = format!(
			r"
			(if (i32.eqz (i32.load (i32.const 60)))
				(then (i32.store (i32.const 60) (i32.const 1)) {attempt})
				(else
					(if (i64.ne (call $take (global.get $id) (i32.const 20) (i32.const 6)) (i64.const 6)) (then unreachable))
					(if (i32.ne (i32.load8_u (i32.const 20)) (i32.const 104)) (then unreachable))
					(if (i32.ne (i32.load8_u (i32.const 25)) (i32.const 101)) (then unreachable))))
			"
		);
		let mut host = host(
			"(global.set $id (call $submit (i32.const 0) (i32.const 7) (i32.const 0) (i32.const \
			 0)))",
			&ready,
		);
		let plugin = host.plugins().register("resource", [MethodId(7)]).unwrap();
		host.plugins().grant(plugin, MethodId(7), true).unwrap();
		host.start(100.0, 100.0).unwrap();
		let request = host.plugins().next_request().unwrap();
		let commits = Arc::new(AtomicUsize::new(0));
		let discards = Arc::new(AtomicUsize::new(0));
		host.plugins()
			.complete_reply(
				request.id,
				Ok(leptoskit_bridge::Reply::guarded(
					Bytes::from_static(b"handle"),
					Lease {
						commits: Arc::clone(&commits),
						discards: Arc::clone(&discards),
						committed: false,
					},
				)),
			)
			.unwrap();
		assert_eq!(host.wake_plugins().is_err(), traps);
		assert_eq!(commits.load(Ordering::SeqCst), 0);
		assert_eq!(discards.load(Ordering::SeqCst), 0);
		assert_eq!(host.plugins().buffered_bytes(), 6);
		host.wake_plugins().unwrap();
		assert_eq!(commits.load(Ordering::SeqCst), 1);
		assert_eq!(host.plugins().buffered_bytes(), 0);
		drop(host);
		assert_eq!(discards.load(Ordering::SeqCst), 0);
	}
}

#[test]
fn native_failures_and_events_reach_the_guest() {
	let mut host = host(
		"(global.set $id (call $submit (i32.const 0) (i32.const 7) (i32.const 0) (i32.const 0)))",
		r"
		(if (i64.ne (call $take (global.get $id) (i32.const 0) (i32.const 0)) (i64.const -7))
			(then unreachable))
		(if (i32.ne (call $info (i32.const 32)) (i32.const 1)) (then unreachable))
		(if (i32.ne (i32.load (i32.const 36)) (i32.const 42)) (then unreachable))
		(if (i32.ne (i32.load (i32.const 40)) (i32.const 3)) (then unreachable))
		(if (i64.ne (call $event (i32.const 48) (i32.const 3)) (i64.const 3)) (then unreachable))
		(if (i32.ne (i32.load8_u (i32.const 48)) (i32.const 97)) (then unreachable))
		(if (i32.ne (call $info (i32.const 32)) (i32.const 0)) (then unreachable))
		",
	);
	let plugin = host.plugins().register("echo", [ECHO_METHOD]).unwrap();
	host.plugins().grant(plugin, ECHO_METHOD, true).unwrap();
	host.start(100.0, 100.0).unwrap();
	let request = host.plugins().next_request().unwrap();
	host.plugins()
		.complete(request.id, Err(Error::Cancelled))
		.unwrap();
	host.plugins()
		.emit(Event {
			plugin,
			kind: 42,
			payload: Bytes::from_static(b"abc"),
		})
		.unwrap();
	host.wake_plugins().unwrap();
}

#[test]
fn optional_poll_preserves_absence_non_functions_and_signature_errors() {
	for (poll, valid) in [
		("", true),
		(
			r#"(global (export "leptoskit_poll") i32 (i32.const 0))"#,
			true,
		),
		(r#"(func (export "leptoskit_poll"))"#, true),
		(r#"(func (export "leptoskit_poll") (param i32))"#, false),
		(
			r#"(func (export "leptoskit_poll") (result i32) i32.const 0)"#,
			false,
		),
	] {
		let module = format!(
			r#"(module
				(import "leptoskit_plugins_v1" "submit" (func $submit (param i32 i32 i32 i32) (result i64)))
				(memory (export "memory") 1)
				(func (export "leptoskit_main"))
				(func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) i32.const 0)
				(func (export "leptoskit_plugins_ready")
					(drop (call $submit (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0))))
				{poll}
			)"#
		);
		let mut host = WasmHost::headless(module.as_bytes()).unwrap();
		let plugin = host.plugins().register("echo", [MethodId(0)]).unwrap();
		host.plugins().grant(plugin, MethodId(0), true).unwrap();
		host.start(100.0, 100.0).unwrap();
		let result = host.wake_plugins();
		assert_eq!(result.is_ok(), valid, "{poll}: {result:?}");

		if !valid {
			assert!(matches!(result, Err(WasmError::Trap(_))));
		}

		assert!(
			host.plugins().next_request().is_some(),
			"readiness must run before poll"
		);
	}
}

#[test]
/// Missing exports and malformed signatures must retain distinct errors.
fn mandatory_readiness_is_checked_only_when_waking() {
	for (ready, missing) in [
		("", true),
		(
			r#"(global (export "leptoskit_plugins_ready") i32 (i32.const 0))"#,
			true,
		),
		(
			r#"(func (export "leptoskit_plugins_ready") (param i32))"#,
			false,
		),
		(
			r#"(func (export "leptoskit_plugins_ready") (result i32) i32.const 0)"#,
			false,
		),
	] {
		let module = format!(
			r#"(module
				(func (export "leptoskit_main"))
				(func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) i32.const 0)
				{ready}
			)"#
		);
		let mut host = WasmHost::headless(module.as_bytes()).unwrap();
		host.start(100.0, 100.0).unwrap();
		let error = host.wake_plugins().unwrap_err();

		if missing {
			assert!(
				matches!(error, WasmError::MissingExport(ref name) if name == "leptoskit_plugins_ready")
			);
		} else {
			assert!(matches!(error, WasmError::Trap(_)));
		}
	}
}

#[test]
fn cached_memory_handles_work_during_instantiation_and_after_growth() {
	let module = r#"(module
		(import "leptoskit_plugins_v1" "resolve" (func $resolve (param i32 i32) (result i64)))
		(import "leptoskit_plugins_v1" "submit" (func $submit (param i32 i32 i32 i32) (result i64)))
		(import "leptoskit_plugins_v1" "take_result" (func $take (param i64 i32 i32) (result i64)))
		(memory (export "memory") 1)
		(data (i32.const 0) "hello")
		(global $id (mut i64) (i64.const 0))
		(func $initialize (drop (call $resolve (i32.const 0) (i32.const 5))))
		(start $initialize)
		(func (export "leptoskit_main")
			(if (i32.ne (memory.grow (i32.const 1)) (i32.const 1)) (then unreachable))
			(memory.copy (i32.const 65536) (i32.const 0) (i32.const 5))
			(global.set $id (call $submit (i32.const 0) (i32.const 0) (i32.const 65536) (i32.const 5))))
		(func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) i32.const 0)
		(func (export "leptoskit_plugins_ready")
			(if (i64.ne (call $take (global.get $id) (i32.const 65546) (i32.const 5))
				(i64.const 5)) (then unreachable))
			(if (i32.ne (i32.load8_u (i32.const 65546)) (i32.const 104)) (then unreachable)))
	)"#;
	let mut host = WasmHost::headless(module.as_bytes()).unwrap();
	let plugin = host.plugins().register("echo", [MethodId(0)]).unwrap();
	host.plugins().grant(plugin, MethodId(0), true).unwrap();
	host.start(100.0, 100.0).unwrap();
	let request = host.plugins().next_request().unwrap();
	assert_eq!(request.payload.as_ref(), b"hello");
	host.plugins()
		.complete(request.id, Ok(request.payload))
		.unwrap();

	host.wake_plugins().unwrap();
	assert_eq!(host.plugins().buffered_bytes(), 0);
}

#[test]
fn compiled_rust_guest_handles_async_calls_events_and_cancellation() {
	let Some(wasm) = common::load_guest_fixture(common::GuestFixture {
		env_var: "LEPTOSKIT_PLUGIN_GUEST",
		package: "plugin_guest_probe",
		release: true,
		features: &[],
		target_subdir: "",
	}) else {
		return;
	};
	let mut host = WasmHost::headless(&wasm).unwrap();
	host.plugins().register("unrelated", [MethodId(0)]).unwrap();
	let plugin = host
		.plugins()
		.register("echo", [MethodId(0), MethodId(1), MethodId(2)])
		.unwrap();

	for method in [MethodId(0), MethodId(2)] {
		host.plugins().grant(plugin, method, true).unwrap();
	}

	host.start(100.0, 100.0).unwrap();
	let cancelled = complete_guest_calls(&mut host, plugin);
	host.dispatch_wire(0, leptoskit_wasm::EventKind::Press, None)
		.unwrap();
	assert_eq!(host.plugins().next_cancelled(), Some(cancelled.id));
	assert_eq!(
		host.plugins().complete(cancelled.id, Ok(Bytes::new())),
		Err(Error::InvalidCall)
	);
	host.plugins()
		.emit(Event {
			plugin,
			kind: 42,
			payload: Bytes::from_static(b"native event"),
		})
		.unwrap();
	host.wake_plugins().unwrap();
	host.dispatch_wire(0, leptoskit_wasm::EventKind::Press, None)
		.unwrap();

	let request = host.plugins().next_request().unwrap();
	assert_eq!(request.method, MethodId(2));
	assert_eq!(request.payload.as_ref(), b"passed");
	host.plugins()
		.complete(request.id, Ok(Bytes::new()))
		.unwrap();
	host.wake_plugins().unwrap();
	host.dispatch_wire(0, leptoskit_wasm::EventKind::Press, None)
		.unwrap();
	assert_eq!(host.plugins().buffered_bytes(), 0);
}

fn complete_guest_calls(
	host: &mut WasmHost<HeadlessBackend>,
	plugin: leptoskit_bridge::PluginId,
) -> leptoskit_bridge::Request {
	let cancelled = host.plugins().next_request().unwrap();
	assert_eq!(cancelled.payload.as_ref(), b"cancel running");
	let request = host.plugins().next_request().unwrap();
	assert_eq!(request.payload.as_ref(), b"echo");

	let routed = host.plugins().next_request().unwrap();
	let mut identities = plugin.0.to_le_bytes().to_vec();
	identities.extend_from_slice(&cancelled.id.0.to_le_bytes());
	identities.extend_from_slice(&request.id.0.to_le_bytes());
	assert_eq!(routed.plugin, plugin);
	assert_eq!(routed.payload.as_ref(), identities);
	assert!(
		host.plugins().next_request().is_none(),
		"cancelled request leaked"
	);

	host.plugins()
		.complete(request.id, Ok(request.payload))
		.unwrap();
	host.plugins()
		.complete(routed.id, Err(Error::Cancelled))
		.unwrap();
	host.wake_plugins().unwrap();

	cancelled
}

/// Copying a payload is host work the interpreter doesn't meter, so a guest
/// looping over submit and cancel must still exhaust its fuel instead of
/// copying megabytes per instruction for as long as the budget allows.
#[test]
fn plugin_payload_copies_consume_fuel() {
	let module = r#"(module
		(import "leptoskit_plugins_v1" "submit" (func $submit (param i32 i32 i32 i32) (result i64)))
		(import "leptoskit_plugins_v1" "cancel" (func $cancel (param i64) (result i32)))
		(memory (export "memory") 17)
		(func (export "leptoskit_main") (local $i i32)
			(loop $more
				(drop (call $cancel
					(call $submit (i32.const 0) (i32.const 7) (i32.const 0) (i32.const 1048576))))
				(local.set $i (i32.add (local.get $i) (i32.const 1)))
				(br_if $more (i32.lt_u (local.get $i) (i32.const 512)))))
		(func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) i32.const 0))"#;
	let mut host = WasmHost::headless(module.as_bytes()).unwrap();
	let plugin = host.plugins().register("echo", [ECHO_METHOD]).unwrap();
	host.plugins().grant(plugin, ECHO_METHOD, true).unwrap();
	// Ample for the loop's own instructions, but not for 512 MiB of copies.
	host.set_fuel_budget(1_000_000);
	let error = host.start(100.0, 100.0).unwrap_err();
	assert!(matches!(error, WasmError::OutOfFuel), "{error}");
}

fn register_rollout(host: &mut WasmHost<HeadlessBackend>, last: u32) -> leptoskit_bridge::PluginId {
	let methods = (0..=last).map(MethodId);
	let plugin = host
		.plugins()
		.register("leptoskit.rollout", methods.clone())
		.unwrap();

	for method in methods {
		host.plugins().grant(plugin, method, true).unwrap();
	}

	plugin
}

/// Drive the same compiled guest against missing, pre-receipt and current hosts.
/// Every response resumes exactly one step so an implicit fallback fails the next assertion.
#[test]
fn compiled_rust_guest_rollout_requires_one_fresh_admission_per_operation() {
	let Some(wasm) = common::load_guest_fixture(common::GuestFixture {
		env_var: "LEPTOSKIT_PLUGIN_GUEST",
		package: "plugin_guest_probe",
		release: true,
		features: &[],
		target_subdir: "",
	}) else {
		return;
	};
	let new_host = || {
		let mut host = WasmHost::headless(&wasm).unwrap();
		let probe = host
			.plugins()
			.register("rollout.fixture", [MethodId(0)])
			.unwrap();
		host.plugins().grant(probe, MethodId(0), true).unwrap();
		(host, probe)
	};
	let (mut missing, probe) = new_host();
	missing.start(100.0, 100.0).unwrap();
	let result = missing.plugins().next_request().unwrap();
	assert_eq!(result.plugin, probe);
	assert_eq!(result.payload.as_ref(), b"missing");

	let (mut older, probe) = new_host();
	register_rollout(&mut older, 4);
	older.start(100.0, 100.0).unwrap();
	let result = older.plugins().next_request().unwrap();
	assert_eq!(result.plugin, probe);
	assert_eq!(result.payload.as_ref(), b"older");

	let (mut host, probe) = new_host();
	let rollout = register_rollout(&mut host, 6);
	host.start(100.0, 100.0).unwrap();
	let resume = |host: &mut WasmHost<HeadlessBackend>, id, reply| {
		host.plugins().complete(id, reply).unwrap();
		host.wake_plugins().unwrap();
		host.dispatch_wire(0, leptoskit_wasm::EventKind::Press, None)
			.unwrap();
	};
	let next = |host: &mut WasmHost<HeadlessBackend>, plugin, method, bytes: &[u8]| {
		let request = host.plugins().next_request().unwrap();
		assert_eq!(request.plugin, plugin);
		assert_eq!(request.method, MethodId(method));
		assert_eq!(request.payload.as_ref(), bytes);
		request.id
	};
	let empty = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
	let receipt = b"0123456789abcdef0123456789abcdef";

	for reply in [
		Bytes::from_static(&[0]),
		Bytes::from([empty.as_slice(), b"malformed"].concat()),
		Bytes::from([empty.as_slice(), receipt].concat()),
	] {
		let id = next(&mut host, rollout, 5, &[0]);
		resume(&mut host, id, Ok(reply));
	}

	let id = next(&mut host, rollout, 6, &[&[1][..], receipt].concat());
	resume(&mut host, id, Ok(Bytes::copy_from_slice(&empty)));

	let denied = [1, 7, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
	for reply in [
		Ok(Bytes::from_static(&[0])),
		Err(Error::Native),
		Err(Error::Unavailable),
		Ok(Bytes::from_static(&[1])),
		Ok(Bytes::from([denied.as_slice(), b"bad"].concat())),
		Ok(Bytes::copy_from_slice(&denied)),
	] {
		let id = next(&mut host, rollout, 1, &[1, 1, 1]);
		resume(&mut host, id, reply);
	}
	let cancelled = next(&mut host, rollout, 1, &[1, 1, 1]);
	let barrier = next(&mut host, probe, 0, b"cancel");
	resume(&mut host, barrier, Ok(Bytes::new()));

	assert_eq!(host.plugins().next_cancelled(), Some(cancelled));
	let granted = Bytes::from([empty.as_slice(), b"old"].concat());
	assert_eq!(
		host.plugins().complete(cancelled, Ok(granted)),
		Err(Error::InvalidCall)
	);
	let mut store = vec![1, 6, 1, 1];
	store.extend_from_slice(&4_000_000_000_u64.to_le_bytes());
	for (method, request, reply) in [
		(
			1,
			&[0, 0, 0][..],
			Ok(Bytes::from([empty.as_slice(), b"new"].concat())),
		),
		(2, b"\0new", Ok(Bytes::copy_from_slice(&empty))),
		(2, b"\0new", Err(Error::Native)),
		(3, &[1], Ok(Bytes::copy_from_slice(&empty))),
		(
			4,
			&4_000_000_000_u64.to_le_bytes(),
			Ok(Bytes::from_static(&[1])),
		),
		(0, &[0, 0], Ok(Bytes::copy_from_slice(&empty))),
		(0, &[2, 1], Ok(Bytes::from(store))),
		(1, &[1, 1, 1], Err(Error::Cancelled)),
	] {
		let id = next(&mut host, rollout, method, request);
		assert!(host.plugins().next_request().is_none());
		resume(&mut host, id, reply);
	}
	let passed = next(&mut host, probe, 0, b"passed");
	resume(&mut host, passed, Ok(Bytes::new()));
	assert!(host.plugins().next_request().is_none());
	assert_eq!(host.plugins().buffered_bytes(), 0);
}

#[test]
fn plugin_policy_enforces_allowlist_and_persists_across_replace_guest() {
	use leptoskit_wasm::PluginPolicy;

	// Guest attempts:
	// 1. resolve("secret") -> must fail with PermissionDenied (-3) even though registered!
	// 2. resolve("echo")   -> must succeed (>= 0)
	// 3. submit(echo, method=99) -> must fail with PermissionDenied (-3) even though granted!
	// 4. submit(echo, method=7)  -> must succeed (>= 0)
	let module = r#"(module
		(import "leptoskit_plugins_v1" "resolve" (func $resolve (param i32 i32) (result i64)))
		(import "leptoskit_plugins_v1" "submit" (func $submit (param i32 i32 i32 i32) (result i64)))
		(memory (export "memory") 1)
		(data (i32.const 0) "secretechohello")
		(global $echo (mut i32) (i32.const 0))
		(func (export "leptoskit_main")
			;; "secret" (0..6) must be PermissionDenied = -(2) - 1 = -3
			(if (i64.ne (call $resolve (i32.const 0) (i32.const 6)) (i64.const -3))
				(then unreachable))
			;; "echo" (6..10) must resolve
			(global.set $echo (i32.wrap_i64 (call $resolve (i32.const 6) (i32.const 4))))
			(if (i32.lt_s (global.get $echo) (i32.const 0))
				(then unreachable))
			;; method 99 is NOT in policy's allowed_methods -> PermissionDenied (-3)
			(if (i64.ne
				(call $submit (global.get $echo) (i32.const 99) (i32.const 10) (i32.const 5))
				(i64.const -3))
				(then unreachable))
			;; method 7 IS allowed -> positive call id
			(if (i64.lt_s
				(call $submit (global.get $echo) (i32.const 7) (i32.const 10) (i32.const 5))
				(i64.const 0))
				(then unreachable)))
		(func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) i32.const 0)
	)"#;

	let mut host = WasmHost::headless(module.as_bytes()).unwrap();
	let policy = PluginPolicy::deny_all().with_methods("echo", [7]);
	host.set_plugin_policy(Some(policy.clone()));
	assert_eq!(host.plugin_policy(), Some(&policy));

	let secret = host.plugins().register("secret", [MethodId(1)]).unwrap();
	host.plugins().grant(secret, MethodId(1), true).unwrap();
	let echo = host
		.plugins()
		.register("echo", [ECHO_METHOD, MethodId(99)])
		.unwrap();
	host.plugins().grant(echo, ECHO_METHOD, true).unwrap();
	host.plugins().grant(echo, MethodId(99), true).unwrap();

	host.start(100.0, 100.0).unwrap();
	let req = host
		.plugins()
		.next_request()
		.expect("allowed method queued");
	assert_eq!(req.method, ECHO_METHOD);
	assert_eq!(req.payload.as_ref(), b"hello");
	assert!(host.plugins().next_request().is_none());

	// Replacing the guest preserves the host-owned PluginPolicy automatically.
	host.replace_guest(module.as_bytes()).unwrap();
	assert_eq!(host.plugin_policy(), Some(&policy));

	let secret2 = host.plugins().register("secret", [MethodId(1)]).unwrap();
	host.plugins().grant(secret2, MethodId(1), true).unwrap();
	let echo2 = host
		.plugins()
		.register("echo", [ECHO_METHOD, MethodId(99)])
		.unwrap();
	host.plugins().grant(echo2, ECHO_METHOD, true).unwrap();
	host.plugins().grant(echo2, MethodId(99), true).unwrap();

	host.start(100.0, 100.0).unwrap();
	let req2 = host
		.plugins()
		.next_request()
		.expect("allowed method queued after replace_guest");
	assert_eq!(req2.method, ECHO_METHOD);
	assert!(host.plugins().next_request().is_none());
}
