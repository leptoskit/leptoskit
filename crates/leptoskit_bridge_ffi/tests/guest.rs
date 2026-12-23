#![cfg(feature = "app")]
#![allow(unsafe_code)]

//! The guest thread runs a real guest: it starts it, answers its frames,
//! events, and plugin calls, posts transactions and requests for the UI
//! thread, and gives the app back when stopped.
use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::ptr;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use leptoskit_bridge::Bytes;
use leptoskit_bridge::Error;
use leptoskit_bridge::MethodId;
use leptoskit_bridge::Plugin;
use leptoskit_bridge::lifecycle::AppState;
use leptoskit_bridge_ffi::Buffer;
use leptoskit_bridge_ffi::NativeRequest;
use leptoskit_bridge_ffi::app::*;
use leptoskit_bridge_ffi::lk_buffer_release;

/// Renders a view at start and asks for display frames. Adds a label for
/// each frame, for each of its 70 calls to the platform's `native` plugin
/// when it is answered, and for each event. Labels always get a native view;
/// an empty `View` would be flattened away.
const GUEST: &str = r#"(module
 (import "leptoskit" "node_create" (func $create (param i64 i32)))
 (import "leptoskit" "node_insert" (func $insert (param i64 i64 i32)))
 (import "leptoskit" "commit" (func $commit))
 (import "leptoskit_plugins_v1" "resolve" (func $resolve (param i32 i32) (result i64)))
 (import "leptoskit_plugins_v1" "submit" (func $submit (param i32 i32 i32 i32) (result i64)))
 (import "leptoskit_plugins_v1" "take_result" (func $take (param i64 i32 i32) (result i64)))
 (memory (export "memory") 1)
 (data (i32.const 16) "leptoskit.frame")
 (data (i32.const 48) "native")
 (global $frame (mut i64) (i64.const -1))
 (global $next (mut i64) (i64.const 2))
 (global $first (mut i64) (i64.const 0))
 (global $calls (mut i32) (i32.const 0))
 (func $node
   (call $create (global.get $next) (i32.const 1))
   (call $insert (i64.const 1) (global.get $next) (i32.const 0))
   (global.set $next (i64.add (global.get $next) (i64.const 1)))
   (call $commit))
 (func $request_frame
   (global.set $frame
     (call $submit (i32.wrap_i64 (call $resolve (i32.const 16) (i32.const 15))) (i32.const 0) (i32.const 0) (i32.const 0))))
 (func (export "leptoskit_main")
   (local $i i32)
   (call $create (i64.const 1) (i32.const 0))
   (call $commit)
   (call $request_frame)
   (loop $submit
     (global.set $first
       (call $submit (i32.wrap_i64 (call $resolve (i32.const 48) (i32.const 6))) (i32.const 1) (i32.const 0) (i32.const 0)))
     (local.set $i (i32.add (local.get $i) (i32.const 1)))
     (br_if $submit (i32.lt_u (local.get $i) (i32.const 70)))))
 ;; Where the host writes an event's text, which this guest never reads.
 (func (export "leptoskit_alloc") (param i32) (result i32) (i32.const 32768))
 (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32)
   (call $node)
   (i32.const 1))
 (func (export "leptoskit_plugins_ready"))
 (func (export "leptoskit_poll")
   (local $id i64)
   (if (i64.ge_s (call $take (global.get $frame) (i32.const 1024) (i32.const 64)) (i64.const 0))
     (then (call $node) (call $request_frame)))
   ;; Calls were numbered from the last one down; take every reply.
   (local.set $id (i64.sub (global.get $first) (i64.const 69)))
   (loop $replies
     (if (i64.ge_s (call $take (local.get $id) (i32.const 1024) (i32.const 64)) (i64.const 0))
       (then (call $node)))
     (local.set $id (i64.add (local.get $id) (i64.const 1)))
     (br_if $replies (i64.le_s (local.get $id) (global.get $first)))))
)"#;

/// Counts notifications; the test owns it until `release`.
struct Notifications(AtomicUsize);

unsafe extern "C" fn notify(context: *mut c_void) {
	// SAFETY: The context is the live `Notifications` the test passed.
	unsafe { &*context.cast::<Notifications>() }
		.0
		.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" fn release(context: *mut c_void) {
	// SAFETY: The guest returns the allocation the test leaked, once.
	drop(unsafe { Box::from_raw(context.cast::<Notifications>()) });
}

fn take(buffer: Buffer) -> Vec<u8> {
	// SAFETY: The FFI returned this live owned buffer, released exactly once.
	unsafe {
		let bytes = std::slice::from_raw_parts(buffer.data, buffer.len).to_vec();
		lk_buffer_release(buffer);
		bytes
	}
}

/// Polls `check` until it returns `Some`, as the UI thread would on each
/// notification, failing after five seconds.
fn wait<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
	let deadline = Instant::now() + Duration::from_secs(5);

	loop {
		if let Some(value) = check() {
			return value;
		}

		assert!(Instant::now() < deadline, "timed out waiting for {what}");
		std::thread::sleep(Duration::from_millis(1));
	}
}

/// The next transaction: its root and its mutation count.
unsafe fn transaction(guest: *const Guest) -> Option<(i64, u32)> {
	// SAFETY: The test lends its live guest.
	let bytes = take(unsafe { lk_guest_take_render(guest) });

	(!bytes.is_empty()).then(|| {
		assert_eq!(&bytes[..4], b"LKB1");
		(
			i64::from_le_bytes(bytes[4..12].try_into().unwrap()),
			u32::from_le_bytes(bytes[12..16].try_into().unwrap()),
		)
	})
}

/// Every platform request waiting now.
unsafe fn requests(guest: *const Guest) -> Vec<u64> {
	let mut ids = Vec::new();

	loop {
		let mut request = MaybeUninit::<NativeRequest>::uninit();
		let mut worker = ptr::null_mut();
		let mut job = ptr::null_mut();
		// SAFETY: The test lends its guest and writable outputs.
		let status = unsafe {
			lk_guest_next_request(guest, request.as_mut_ptr(), &raw mut worker, &raw mut job)
		};

		if status == 0 {
			return ids;
		}

		assert_eq!(status, 1);
		assert!(worker.is_null() && job.is_null(), "a platform plugin call");
		// SAFETY: A taken request was written; its payload is released once.
		let request = unsafe { request.assume_init() };
		assert_eq!(request.method, 1);
		ids.push(request.id);
		// SAFETY: As above.
		unsafe { lk_buffer_release(request.payload) };
	}
}

fn app() -> *mut App {
	app_running(GUEST)
}

fn app_running(guest: &str) -> *mut App {
	let mut diagnostic = MaybeUninit::uninit();
	// SAFETY: The input outlives the call and the output is writable.
	let app = unsafe {
		create(
			guest.as_ptr(),
			guest.len(),
			diagnostic.as_mut_ptr(),
			|app| {
				app.with_host(|host| {
					let bridge = host.plugins();
					let id = bridge.register("native", [MethodId(1)])?;
					bridge.grant(id, MethodId(1), true)
				})
			},
		)
	};
	assert!(!app.is_null());
	// SAFETY: The app is live and owned here.
	assert_eq!(unsafe { lk_app_enable_frames(app) }, 0);
	app
}

fn spawn(app: *mut App) -> (*mut Guest, &'static Notifications) {
	let notifications = Box::into_raw(Box::new(Notifications(AtomicUsize::new(0))));
	// SAFETY: The app is lent until the guest stops; the context lives until
	// `release`.
	let guest = unsafe {
		lk_guest_spawn(
			app,
			GuestCallbacks {
				context: notifications.cast(),
				notify: Some(notify),
				release: Some(release),
			},
		)
	};
	assert!(!guest.is_null());
	// SAFETY: The context lives until the guest is stopped, after the test's
	// last read.
	(guest, unsafe { &*notifications })
}

#[test]
fn the_guest_thread_runs_the_guest_and_posts_for_the_ui_thread() {
	let app = app();
	let (guest, notifications) = spawn(app);

	// SAFETY: The guest is live until stopped at the end.
	unsafe {
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		let (root, _) = wait("the first transaction", || transaction(guest));
		assert!(root >= 0, "the first transaction names its root");
		assert!(notifications.0.load(Ordering::SeqCst) > 0);
		assert_eq!(lk_guest_frame_requested(guest), 1);

		// The guest moves at most 64 calls ahead of the UI thread, and more as
		// the UI thread takes them.
		let mut calls = Vec::new();
		wait("the platform calls", || {
			lk_guest_ack(guest);
			calls.extend(requests(guest));
			(calls.len() == 70).then_some(())
		});

		for id in calls {
			assert_eq!(lk_guest_complete(guest, id, 0, b"ok".as_ptr(), 2), 0);
		}

		let mut rendered = 0;
		wait("a view per reply", || {
			while let Some((_, count)) = transaction(guest) {
				rendered += count;
			}

			(rendered >= 70).then_some(())
		});

		// A display frame renders a view and asks for the next frame.
		assert_eq!(lk_guest_frame(guest, 1_000_000, 16_666_667), 0);
		wait("the frame's view", || transaction(guest));
		assert_eq!(lk_guest_frame_requested(guest), 1);

		// An event reaches the guest through the node it was rendered as.
		let press = lk_guest_event(guest, usize::try_from(root).unwrap(), 0, ptr::null(), 0);
		assert_eq!(press, 0);
		wait("the event's view", || transaction(guest));

		assert_eq!(lk_guest_failed(guest), 0);
		assert_eq!(take(lk_guest_error(guest)), b"");
		assert_eq!(lk_guest_stop(guest), 0);

		// The app is the caller's again.
		assert_eq!(lk_app_render_pending(app), 0);
		lk_app_destroy(app);
	}
}

#[test]
fn the_guest_draws_at_the_text_size_the_person_chose() {
	let app = app();
	let (guest, _) = spawn(app);

	// SAFETY: The guest is live until stopped, and the app is the caller's
	// again after that.
	unsafe {
		assert_eq!(lk_guest_set_text_scale(guest, 1.5), 0);
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		wait("the first transaction", || transaction(guest));
		assert_eq!(lk_guest_set_text_scale(guest, 2.0), 0);
		// Steps run in order, so the frame's view comes after the new size.
		assert_eq!(lk_guest_frame(guest, 1_000_000, 16_666_667), 0);
		wait("the frame's view", || transaction(guest));
		assert_eq!(lk_guest_failed(guest), 0);
		assert_eq!(lk_guest_stop(guest), 0);
		let factor = (*app).with_host(|host| host.surface().text_scale().factor());
		assert!((factor - 2.0).abs() < f32::EPSILON, "{factor}");
		lk_app_destroy(app);
	}
}

#[test]
fn a_text_size_that_is_no_size_fails_the_guest() {
	let app = app();
	let (guest, _) = spawn(app);

	// SAFETY: As above.
	unsafe {
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		assert_eq!(lk_guest_set_text_scale(guest, f32::NAN), 0);
		wait("the failure", || {
			(lk_guest_failed(guest) == 1).then_some(())
		});
		let reason = String::from_utf8(take(lk_guest_error(guest))).unwrap();
		assert!(reason.contains("text scale"), "{reason}");
		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}

#[test]
fn the_guest_measures_its_text_again_in_new_fonts() {
	/// Shows one label.
	const LABEL: &str = r#"(module
 (import "leptoskit" "node_create" (func $create (param i64 i32)))
 (import "leptoskit" "node_set_props" (func $props (param i64 i32 i32)))
 (import "leptoskit" "commit" (func $commit))
 (memory (export "memory") 1)
 (data (i32.const 16) "{\"text\":\"Hello\"}")
 (func (export "leptoskit_main")
   (call $create (i64.const 1) (i32.const 1))
   (call $props (i64.const 1) (i32.const 16) (i32.const 16))
   (call $commit))
 (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) (i32.const 0)))"#;
	static MEASURED: AtomicUsize = AtomicUsize::new(0);

	unsafe extern "C" fn measure(
		_: *mut c_void,
		_: *const u8,
		_: usize,
		size: f32,
		_: u32,
		_: i32,
		_: f32,
		_: bool,
		_: f32,
		out: *mut f32,
	) -> bool {
		MEASURED.fetch_add(1, Ordering::SeqCst);
		// SAFETY: The bridge lends two writable floats.
		unsafe {
			out.write(size);
			out.add(1).write(size);
		}
		true
	}

	unsafe extern "C" fn unused(_: *mut c_void) {}

	let app = app_running(LABEL);
	let measurer = NativeTextMeasurer {
		context: ptr::null_mut(),
		measure: Some(measure),
		release: Some(unused),
	};
	// SAFETY: The app is live and not lent yet, and nothing needs releasing.
	assert_eq!(unsafe { lk_app_set_text_measurer(app, measurer) }, 0);
	let (guest, _) = spawn(app);

	// SAFETY: As above.
	unsafe {
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		wait("the label", || transaction(guest));
		let before = MEASURED.load(Ordering::SeqCst);
		assert_eq!(lk_guest_fonts_changed(guest), 0);
		wait("another measurement", || {
			(MEASURED.load(Ordering::SeqCst) > before).then_some(())
		});
		assert_eq!(lk_guest_failed(guest), 0);
		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}

/// Sends a text edit, as typing `text` into the view does.
unsafe fn edit(guest: *const Guest, text: &str) {
	// SAFETY: The test lends its live guest, and the text outlives the call.
	let sent = unsafe { lk_guest_event(guest, 0, 1, text.as_ptr(), text.len()) };
	assert_eq!(sent, 0);
}

#[test]
fn settled_events_have_their_answers_in_the_transactions() {
	let app = app();
	let (guest, _) = spawn(app);

	// SAFETY: The guest is live until stopped.
	unsafe {
		assert_eq!(lk_guest_events_settled(guest), 1, "nothing was sent");
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		let (root, _) = wait("the first transaction", || transaction(guest));
		let root = usize::try_from(root).unwrap();
		while transaction(guest).is_some() {}

		// The guest adds a view for each event. Typing goes on while it
		// answers, as on a phone.
		for round in 0..200 {
			let sent = round % 3 + 1;

			for _ in 0..sent {
				assert_eq!(lk_guest_event(guest, root, 1, b"a".as_ptr(), 1), 0);
			}

			let mut added = 0;
			wait("the answers", || {
				lk_guest_ack(guest);
				let settled = lk_guest_events_settled(guest);

				while let Some((_, count)) = transaction(guest) {
					added += count;
				}

				(settled == 1).then_some(())
			});
			assert!(
				added >= sent,
				"{added} changes hold the answers to {sent} events"
			);
		}

		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
		assert_eq!(lk_guest_events_settled(ptr::null()), -1);
	}
}

#[test]
fn an_edit_that_changes_nothing_still_notifies() {
	let app = routed_app();
	let (guest, notifications) = spawn(app);

	// SAFETY: The guest is live until stopped.
	unsafe {
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		wait("the first transaction", || transaction(guest));

		// A guest that refuses an edit renders nothing, and the field still
		// has to go back to its value.
		for letter in ["a", "b", "c"] {
			lk_guest_ack(guest);
			let before = notifications.0.load(Ordering::SeqCst);
			edit(guest, letter);
			wait("the notification", || {
				(notifications.0.load(Ordering::SeqCst) > before).then_some(())
			});
			assert_eq!(lk_guest_events_settled(guest), 1);
			assert!(transaction(guest).is_none());
		}

		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}

/// Offers the guest a key press at the root, as the UI thread does before a
/// control acts on it.
unsafe fn press_key(guest: *const Guest, key: &str, typing: bool) -> i32 {
	let press = format!(r#"{{"key":"{key}","ctrl":false,"alt":false,"shift":false,"meta":false}}"#);
	// SAFETY: The test lends its live guest, and the text outlives the call.
	unsafe { lk_guest_key(guest, 0, press.as_ptr(), press.len(), typing) }
}

#[test]
fn a_key_press_is_answered_before_the_control_acts_on_it() {
	// The first guest handles every event, and the second none.
	for (app, handled) in [(app(), 1), (routed_app(), 0)] {
		let (guest, _) = spawn(app);

		// SAFETY: The guest is live until stopped.
		unsafe {
			assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
			wait("the first transaction", || transaction(guest));

			for key in ["ArrowDown", "Escape", "Enter"] {
				assert_eq!(press_key(guest, key, false), handled, "{key}");
			}

			wait("the settled keys", || {
				lk_guest_ack(guest);
				while transaction(guest).is_some() {}
				(lk_guest_events_settled(guest) == 1).then_some(())
			});
			assert_eq!(lk_guest_failed(guest), 0);
			assert_eq!(lk_guest_stop(guest), 0);
			lk_app_destroy(app);
			assert_eq!(press_key(ptr::null(), "Escape", false), -1);
		}
	}
}

/// Asks the slow plugin for something on each event, which it handles.
const SLOW_GUEST: &str = r#"(module
 (import "leptoskit" "node_create" (func $create (param i64 i32)))
 (import "leptoskit" "commit" (func $commit))
 (import "leptoskit_plugins_v1" "resolve" (func $resolve (param i32 i32) (result i64)))
 (import "leptoskit_plugins_v1" "submit" (func $submit (param i32 i32 i32 i32) (result i64)))
 (memory (export "memory") 1)
 (data (i32.const 16) "slow")
 (func (export "leptoskit_main")
   (call $create (i64.const 1) (i32.const 0))
   (call $commit))
 (func (export "leptoskit_alloc") (param i32) (result i32) (i32.const 32768))
 (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32)
   (drop (call $submit (i32.wrap_i64 (call $resolve (i32.const 16) (i32.const 4))) (i32.const 1) (i32.const 0) (i32.const 0)))
   (i32.const 1))
 (func (export "leptoskit_plugins_ready"))
 (func (export "leptoskit_poll"))
)"#;

/// Keeps the guest's thread busy for a while each time it is asked.
struct Slow(&'static AtomicUsize);

impl Plugin for Slow {
	fn name(&self) -> &'static str {
		"slow"
	}

	fn methods(&self) -> &'static [MethodId] {
		&[MethodId(1)]
	}

	fn invoke(&mut self, _: MethodId, payload: Bytes) -> Result<Bytes, Error> {
		self.0.fetch_add(1, Ordering::SeqCst);
		std::thread::sleep(Duration::from_millis(300));

		Ok(payload)
	}
}

#[test]
fn a_busy_guest_does_not_hold_up_typing_and_still_hears_every_key() {
	static ASKED: AtomicUsize = AtomicUsize::new(0);

	let mut diagnostic = MaybeUninit::uninit();
	// SAFETY: The input outlives the call and the output is writable.
	let app = unsafe {
		create(
			SLOW_GUEST.as_ptr(),
			SLOW_GUEST.len(),
			diagnostic.as_mut_ptr(),
			|app| app.install(Box::new(Slow(&ASKED))).map(|_| ()),
		)
	};
	assert!(!app.is_null());
	let (guest, _) = spawn(app);

	// SAFETY: The guest is live until stopped.
	unsafe {
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		wait("the first transaction", || transaction(guest));
		press_key(guest, "a", true);
		wait("the slow plugin", || {
			(ASKED.load(Ordering::SeqCst) == 1).then_some(())
		});

		// The guest is busy now, so the field has every letter without it.
		let started = Instant::now();

		for key in ["b", "c", "d", "e"] {
			assert_eq!(press_key(guest, key, true), 0, "{key}");
		}

		assert!(started.elapsed() < Duration::from_millis(200));
		assert_eq!(lk_guest_events_settled(guest), 0);

		// It hears them all once it is free.
		wait("every key", || {
			(ASKED.load(Ordering::SeqCst) == 5).then_some(())
		});
		wait("the settled keys", || {
			(lk_guest_events_settled(guest) == 1).then_some(())
		});
		assert_eq!(press_key(guest, "f", false), 1, "a free guest answers");
		assert_eq!(lk_guest_failed(guest), 0);
		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}

#[test]
fn a_malformed_key_fails_the_guest_and_the_next_is_not_waited_for() {
	let app = app();
	let (guest, _) = spawn(app);

	// SAFETY: The guest is live until stopped.
	unsafe {
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		wait("the first transaction", || transaction(guest));
		assert_eq!(lk_guest_key(guest, 0, b"{".as_ptr(), 1, false), -1);
		assert_eq!(lk_guest_failed(guest), 1);
		let started = Instant::now();
		assert_eq!(press_key(guest, "Escape", false), 0);
		assert!(started.elapsed() < Duration::from_millis(80));
		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}

#[test]
fn a_malformed_event_fails_the_guest_and_it_still_stops() {
	let app = app();
	let (guest, _) = spawn(app);

	// SAFETY: The guest is live until stopped.
	unsafe {
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		wait("the first transaction", || transaction(guest));
		assert_eq!(lk_guest_event(guest, 0, 77, ptr::null(), 0), -1);
		assert_eq!(lk_guest_failed(guest), 1);
		// The guest's error names the event and the view it was for.
		assert_eq!(
			take(lk_guest_error(guest)),
			b"event 77 for view 0: unknown event kind"
		);

		// A failed guest drops what it is sent.
		assert_eq!(lk_guest_frame(guest, 2_000_000, 16_666_667), 0);
		std::thread::sleep(Duration::from_millis(20));
		assert!(transaction(guest).is_none());
		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}

#[test]
fn a_guest_failure_is_reported_with_its_reason() {
	let app = app();
	let (guest, notifications) = spawn(app);

	// SAFETY: The guest is live until stopped.
	unsafe {
		// The viewport is checked on the guest thread, as `lk_app_start` does.
		assert_eq!(lk_guest_start(guest, -1.0, 844.0), 0);
		wait("the failure", || {
			(lk_guest_failed(guest) == 1).then_some(())
		});
		assert!(notifications.0.load(Ordering::SeqCst) > 0);
		assert_eq!(
			String::from_utf8(take(lk_guest_error(guest))).unwrap(),
			"invalid viewport or application already started"
		);
		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}

#[test]
fn rive_ticks_check_their_input_and_report_no_scenes() {
	let app = app();
	let (guest, _) = spawn(app);

	// SAFETY: The guest is live until stopped.
	unsafe {
		assert_eq!(
			lk_guest_rive_tick(guest, f64::NAN, 2.0, 1, ptr::null(), 0),
			-1
		);
		assert_eq!(lk_guest_rive_tick(guest, 0.016, 2.0, 4, ptr::null(), 0), -1);
		assert_eq!(lk_guest_rive_tick(guest, 0.016, 2.0, 1, ptr::null(), 3), -1);
		assert_eq!(lk_guest_rive_tick(guest, 0.016, 2.0, 1, ptr::null(), 0), 0);
		assert_eq!(lk_guest_has_rive(guest), 0);
		let (mut node, mut width, mut height) = (0, 0, 0);
		assert_eq!(
			take(lk_guest_take_rive_frame(
				guest,
				&raw mut node,
				&raw mut width,
				&raw mut height
			)),
			b""
		);
		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}

#[test]
fn spawning_needs_an_app_and_both_callbacks() {
	// SAFETY: Null inputs are rejected before any use.
	unsafe {
		assert!(
			lk_guest_spawn(
				ptr::null_mut(),
				GuestCallbacks {
					context: ptr::null_mut(),
					notify: Some(notify),
					release: Some(release),
				}
			)
			.is_null()
		);
		let app = app();
		assert!(
			lk_guest_spawn(
				app,
				GuestCallbacks {
					context: ptr::null_mut(),
					notify: None,
					release: Some(release),
				}
			)
			.is_null()
		);
		assert_eq!(lk_guest_stop(ptr::null_mut()), -1);
		assert_eq!(lk_guest_start(ptr::null(), 1.0, 1.0), -1);
		assert_eq!(lk_guest_frame_requested(ptr::null()), -1);
		assert_eq!(lk_guest_next_cancelled(ptr::null()), 0);
		assert_eq!(
			lk_guest_complete_worker(ptr::null(), 1, ptr::null_mut()),
			-1
		);
		assert_eq!(
			lk_guest_complete(ptr::null(), 1, Error::Cancelled as i32, ptr::null(), 0),
			-1
		);
		lk_app_destroy(app);
	}
}

/// One route deep: Back pops it, then has nothing left to pop. Popping
/// changes the label only when the host flushes, as a router's signal does.
const ROUTED_GUEST: &str = r#"(module
 (import "leptoskit" "node_create" (func $create (param i64 i32)))
 (import "leptoskit" "node_set_props" (func $props (param i64 i32 i32)))
 (import "leptoskit" "commit" (func $commit))
 (memory (export "memory") 1)
 ;; `{"text":"Depth 1"}`: 18 bytes, with the digit at offset 79.
 (data (i32.const 64) "{\"text\":\"Depth 1\"}")
 (global $depth (mut i32) (i32.const 1))
 (global $dirty (mut i32) (i32.const 0))
 (func (export "leptoskit_main")
   (call $create (i64.const 1) (i32.const 1))
   (call $props (i64.const 1) (i32.const 64) (i32.const 18))
   (call $commit))
 ;; Where the host writes an event's text, which this guest never reads.
 (func (export "leptoskit_alloc") (param i32) (result i32) (i32.const 32768))
 (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32)
   (i32.const 0))
 (func (export "leptoskit_system_back") (result i32)
   (if (result i32) (i32.eqz (global.get $depth))
     (then (i32.const 0))
     (else
       (global.set $depth (i32.sub (global.get $depth) (i32.const 1)))
       (global.set $dirty (i32.const 1))
       (i32.const 1))))
 (func (export "leptoskit_flush")
   (if (global.get $dirty)
     (then
       (i32.store8 (i32.const 79) (i32.add (i32.const 48) (global.get $depth)))
       (call $props (i64.const 1) (i32.const 64) (i32.const 18))
       (call $commit)
       (global.set $dirty (i32.const 0)))))
)"#;

fn routed_app() -> *mut App {
	let mut diagnostic = MaybeUninit::uninit();
	// SAFETY: The input outlives the call and the output is writable.
	let app = unsafe {
		create(
			ROUTED_GUEST.as_ptr(),
			ROUTED_GUEST.len(),
			diagnostic.as_mut_ptr(),
			|_| Ok(()),
		)
	};
	assert!(!app.is_null());
	app
}

/// Waits for the next answer to a system Back offer.
unsafe fn system_back_answer(guest: *const Guest) -> i32 {
	wait("a system Back answer", || {
		// SAFETY: The test lends its live guest.
		let answer = unsafe { lk_guest_take_system_back(guest) };
		(answer != SYSTEM_BACK_NONE).then_some(answer)
	})
}

#[test]
fn system_back_reaches_the_guest_and_its_answers_come_back_in_order() {
	let app = routed_app();
	let (guest, _) = spawn(app);

	// SAFETY: The guest is live until stopped.
	unsafe {
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		wait("the first transaction", || transaction(guest));
		assert_eq!(lk_guest_take_system_back(guest), SYSTEM_BACK_NONE);

		// Two offers before either is answered: the first pops the route,
		// and the second finds nothing left, as two quick presses would.
		assert_eq!(lk_guest_system_back(guest), 0);
		assert_eq!(lk_guest_system_back(guest), 0);
		assert_eq!(system_back_answer(guest), SYSTEM_BACK_WENT_BACK);
		assert_eq!(system_back_answer(guest), SYSTEM_BACK_LEAVE);
		assert_eq!(lk_guest_take_system_back(guest), SYSTEM_BACK_NONE);

		// The popped route reached the screen through the host's flush.
		let (_, mutations) = wait("the popped route", || transaction(guest));
		assert!(mutations > 0);

		assert_eq!(lk_guest_failed(guest), 0);
		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}

#[test]
fn system_back_leaves_when_the_guest_has_no_export() {
	let app = app();
	let (guest, _) = spawn(app);

	// SAFETY: The guest is live until stopped.
	unsafe {
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		assert_eq!(lk_guest_system_back(guest), 0);
		assert_eq!(system_back_answer(guest), SYSTEM_BACK_LEAVE);
		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);

		assert_eq!(lk_guest_system_back(ptr::null()), -1);
		assert_eq!(lk_guest_take_system_back(ptr::null()), -1);
	}
}

/// Reads the app's lifecycle, then waits for each change, reporting every state
/// it is told to the platform's `native` plugin. A failed call reports 255.
const LIFECYCLE_GUEST: &str = r#"(module
 (import "leptoskit" "node_create" (func $create (param i64 i32)))
 (import "leptoskit" "commit" (func $commit))
 (import "leptoskit_plugins_v1" "resolve" (func $resolve (param i32 i32) (result i64)))
 (import "leptoskit_plugins_v1" "submit" (func $submit (param i32 i32 i32 i32) (result i64)))
 (import "leptoskit_plugins_v1" "take_result" (func $take (param i64 i32 i32) (result i64)))
 (memory (export "memory") 1)
 (data (i32.const 16) "leptoskit.lifecycle")
 (data (i32.const 48) "native")
 (global $call (mut i64) (i64.const 0))
 (func $ask (param $method i32) (param $len i32)
   (local $plugin i64)
   (local.set $plugin (call $resolve (i32.const 16) (i32.const 19)))
   (if (i64.lt_s (local.get $plugin) (i64.const 0))
     (then (i32.store8 (i32.const 0) (i32.const 255)) (call $report))
     (else
       (global.set $call
         (call $submit (i32.wrap_i64 (local.get $plugin)) (local.get $method) (i32.const 0) (local.get $len))))))
 (func $report
   (drop (call $submit (i32.wrap_i64 (call $resolve (i32.const 48) (i32.const 6))) (i32.const 1) (i32.const 0) (i32.const 1))))
 (func (export "leptoskit_main")
   (call $create (i64.const 1) (i32.const 0)) (call $commit)
   (call $ask (i32.const 0) (i32.const 0)))
 (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) i32.const 0)
 (func (export "leptoskit_plugins_ready"))
 (func (export "leptoskit_poll")
   (if (i64.ne (global.get $call) (i64.const 0))
     (then
       (if (i64.eq (call $take (global.get $call) (i32.const 0) (i32.const 1)) (i64.const 1))
         (then (call $report) (call $ask (i32.const 1) (i32.const 1)))))))
)"#;

fn lifecycle_app() -> *mut App {
	let mut diagnostic = MaybeUninit::uninit();
	// SAFETY: The input outlives the call and the output is writable.
	let app = unsafe {
		create(
			LIFECYCLE_GUEST.as_ptr(),
			LIFECYCLE_GUEST.len(),
			diagnostic.as_mut_ptr(),
			|app| {
				app.with_host(|host| {
					let bridge = host.plugins();
					let id = bridge.register("native", [MethodId(1)])?;
					bridge.grant(id, MethodId(1), true)
				})
			},
		)
	};
	assert!(!app.is_null());
	app
}

/// The next state the guest reported.
fn reported(guest: *const Guest) -> u8 {
	wait("the guest to report its lifecycle", || {
		let mut request = MaybeUninit::<NativeRequest>::uninit();
		let (mut worker, mut job) = (ptr::null_mut(), ptr::null_mut());
		// SAFETY: The test lends its guest and writable outputs; a taken
		// request's payload and id are used once.
		unsafe {
			if lk_guest_next_request(guest, request.as_mut_ptr(), &raw mut worker, &raw mut job)
				== 0
			{
				return None;
			}

			let request = request.assume_init();
			assert_eq!(lk_guest_complete(guest, request.id, 0, ptr::null(), 0), 0);
			Some(take(request.payload)[0])
		}
	})
}

#[test]
fn the_guest_is_told_every_lifecycle_change_in_order() {
	let app = lifecycle_app();

	// SAFETY: The app and guest are live until stopped and destroyed.
	unsafe {
		assert_eq!(lk_app_enable_lifecycle(app, 1), 0);
		let (guest, _) = spawn(app);
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		assert_eq!(reported(guest), 1, "the state the host started with");

		assert_eq!(lk_guest_set_lifecycle(guest, 0), 0);
		assert_eq!(reported(guest), 0);

		// Faster than the guest asks: it still hears of both, in order.
		assert_eq!(lk_guest_set_lifecycle(guest, 2), 0);
		assert_eq!(lk_guest_set_lifecycle(guest, 0), 0);
		assert_eq!(reported(guest), 2);
		assert_eq!(reported(guest), 0);

		// The same state again is no change: only the next one is reported.
		assert_eq!(lk_guest_set_lifecycle(guest, 0), 0);
		assert_eq!(lk_guest_set_lifecycle(guest, 1), 0);
		assert_eq!(reported(guest), 1);

		assert_eq!(lk_guest_failed(guest), 0);
		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}

#[test]
fn plugins_see_the_app_leave_the_screen_before_the_guest_thread_runs() {
	let app = lifecycle_app();

	// SAFETY: The app and guest are live until stopped and destroyed.
	unsafe {
		// What a Rust plugin is given: nothing on the guest thread writes it.
		let plugin = (*app).lifecycle().clone();
		assert_eq!(lk_app_enable_lifecycle(app, 2), 0);
		assert_eq!(plugin.state(), AppState::Background);

		// The guest never starts, so no step could have delivered this.
		let (guest, _) = spawn(app);
		assert_eq!(lk_guest_set_lifecycle(guest, 0), 0);
		assert_eq!(plugin.state(), AppState::Active);
		assert_eq!(lk_guest_set_lifecycle(guest, 2), 0);
		assert_eq!(plugin.state(), AppState::Background);

		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}

#[test]
fn a_guest_on_a_host_without_a_lifecycle_is_told_it_is_unavailable() {
	let app = lifecycle_app();

	// SAFETY: The app and guest are live until stopped and destroyed.
	unsafe {
		// No `lk_app_enable_lifecycle`, as no host called before it existed.
		let (guest, _) = spawn(app);
		assert_eq!(lk_guest_start(guest, 390.0, 844.0), 0);
		assert_eq!(
			reported(guest),
			255,
			"the plugin does not resolve, and the call does not wait"
		);
		// A host that reports changes anyway delivers nothing and fails
		// nothing.
		assert_eq!(lk_guest_set_lifecycle(guest, 2), 0);
		assert_eq!(lk_guest_set_lifecycle(guest, 0), 0);
		assert_eq!(lk_guest_failed(guest), 0);
		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}

#[test]
fn an_unknown_lifecycle_state_is_refused_and_changes_nothing() {
	let app = lifecycle_app();

	// SAFETY: The app and guest are live until stopped and destroyed; null is
	// checked.
	unsafe {
		assert_eq!(lk_app_enable_lifecycle(app, 3), -1);
		assert_eq!(lk_app_enable_lifecycle(app, -1), -1);
		assert_eq!(lk_app_enable_lifecycle(ptr::null_mut(), 0), -1);
		assert_eq!(lk_app_enable_lifecycle(app, 2), 0);
		assert_eq!(
			lk_app_enable_lifecycle(app, 0),
			-1,
			"it is enabled once, before the guest starts"
		);
		let plugin = (*app).lifecycle().clone();
		let (guest, _) = spawn(app);

		for state in [-1, 3, 258] {
			assert_eq!(lk_guest_set_lifecycle(guest, state), -1);
		}

		assert_eq!(lk_guest_set_lifecycle(ptr::null(), 0), -1);
		assert_eq!(plugin.state(), AppState::Background);
		assert_eq!(lk_guest_stop(guest), 0);
		lk_app_destroy(app);
	}
}
