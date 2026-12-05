use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::thread;

use crate::GraphRecorder;
use crate::Observer;
use crate::flight_recorder;
use crate::flight_recorder::FlightEventKind;
use crate::observer;
use crate::owner::MemorySharedContext;
use crate::owner::SharedContext as _;
use crate::prelude::*;
use crate::store::StorePath;

fn fresh_owner() -> Owner {
	Owner::new_root(None)
}

#[test]
fn signal_read_write_and_callable_syntax() {
	let owner = fresh_owner();
	owner.with(|| {
		let count = RwSignal::new(1_i32);
		assert_eq!(count.get(), 1);
		assert_eq!(count(), 1);

		count.set(5);
		assert_eq!(count(), 5);

		count.update(|n| *n += 3);
		assert_eq!(count.get_untracked(), 8);

		let (read, write) = signal("hello".to_owned());
		assert_eq!(read(), "hello");
		write.set("world".to_owned());
		assert_eq!(read(), "world");

		let erased: Signal<String> = read.into();
		assert_eq!(erased(), "world");
	});
	owner.dispose();
}

#[test]
fn diamond_memo_is_glitch_free_and_suppresses_equal_outputs() {
	let owner = fresh_owner();
	owner.with(|| {
		let source = RwSignal::new(2_i32);
		let is_even = Memo::new(move |_| source() % 2 == 0);
		let doubled = Memo::new(move |_| source() * 2);

		let effect_runs = Arc::new(AtomicUsize::new(0));
		let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));

		let runs_clone = Arc::clone(&effect_runs);
		let seen_clone = Arc::clone(&seen);
		let _eff = Effect::new(move |_| {
			runs_clone.fetch_add(1, Ordering::SeqCst);
			seen_clone.lock().push((is_even(), doubled()));
		});

		assert_eq!(effect_runs.load(Ordering::SeqCst), 1);
		assert_eq!(*seen.lock(), vec![(true, 4)]);

		// Changing 2 -> 4 changes doubled (4 -> 8) while is_even stays true.
		// Effect must run ONCE with the consistent pair (true, 8), never a
		// glitch.
		source.set(4);
		assert_eq!(effect_runs.load(Ordering::SeqCst), 2);
		assert_eq!(*seen.lock(), vec![(true, 4), (true, 8)]);

		// A separate effect depending ONLY on `is_even` must NOT re-run when 4
		// -> 6.
		let parity_runs = Arc::new(AtomicUsize::new(0));
		let parity_clone = Arc::clone(&parity_runs);
		let _parity_eff = Effect::new(move |_| {
			let _ = is_even();
			parity_clone.fetch_add(1, Ordering::SeqCst);
		});
		assert_eq!(parity_runs.load(Ordering::SeqCst), 1);

		source.set(6);
		assert_eq!(
			parity_runs.load(Ordering::SeqCst),
			1,
			"memo returning equal value suppresses downstream effect"
		);

		source.set(7);
		assert_eq!(parity_runs.load(Ordering::SeqCst), 2);
	});
	owner.dispose();
}

#[test]
fn batch_coalesces_multiple_writes_into_one_effect_run() {
	let owner = fresh_owner();
	owner.with(|| {
		let a = RwSignal::new(1_i32);
		let b = RwSignal::new(2_i32);
		let runs = Arc::new(AtomicUsize::new(0));
		let sum = Arc::new(AtomicUsize::new(0));

		let runs_c = Arc::clone(&runs);
		let sum_c = Arc::clone(&sum);
		let _eff = Effect::new(move |_| {
			runs_c.fetch_add(1, Ordering::SeqCst);
			sum_c.store((a() + b()) as usize, Ordering::SeqCst);
		});

		assert_eq!(runs.load(Ordering::SeqCst), 1);
		assert_eq!(sum.load(Ordering::SeqCst), 3);

		batch(|| {
			a.set(10);
			b.set(20);
			// Effects haven't flushed yet inside the batch.
			assert_eq!(runs.load(Ordering::SeqCst), 1);
		});

		assert_eq!(runs.load(Ordering::SeqCst), 2);
		assert_eq!(sum.load(Ordering::SeqCst), 30);
	});
	owner.dispose();
}

#[test]
fn owner_hierarchy_context_and_lifo_cleanups() {
	let log = Arc::new(parking_lot::Mutex::new(Vec::<&'static str>::new()));
	let root = fresh_owner();

	let child_signal = root.with(|| {
		provide_context(42_u32);
		let log_root = Arc::clone(&log);
		on_cleanup(move || log_root.lock().push("root"));

		let child = Owner::new();
		child.with(|| {
			assert_eq!(use_context::<u32>(), Some(42));
			provide_context("nested".to_owned());
			assert_eq!(expect_context::<String>(), "nested");

			let log_c1 = Arc::clone(&log);
			on_cleanup(move || log_c1.lock().push("child-1"));
			let log_c2 = Arc::clone(&log);
			on_cleanup(move || log_c2.lock().push("child-2"));

			RwSignal::new(99_i32)
		})
	});

	assert!(!child_signal.is_disposed());
	root.cleanup();
	assert!(child_signal.is_disposed());
	assert_eq!(*log.lock(), vec!["child-2", "child-1", "root"]);
}

#[test]
fn use_after_dispose_reports_exact_causal_provenance() {
	let root = fresh_owner();
	let leaked = root.with(|| RwSignal::new(123_i32));
	let node_id = leaked.id();

	root.cleanup();

	let tombstone = crate::owner::disposal_record(node_id).expect("disposal tombstone recorded");
	assert_eq!(tombstone.node, node_id);
	assert_eq!(tombstone.owner, Some(root.id()));
	assert!(tombstone.created_at.is_some());
	assert!(tombstone.disposed_at.is_some());

	let panic_result = std::panic::catch_unwind(|| leaked.get());
	let err = panic_result.expect_err("reading disposed signal must panic");
	let msg = err
		.downcast_ref::<String>()
		.map(String::as_str)
		.or_else(|| err.downcast_ref::<&str>().copied())
		.unwrap_or("");
	assert!(msg.contains("use-after-dispose"), "got: {msg}");
	assert!(msg.contains("created at:"), "got: {msg}");
	assert!(msg.contains("owned by:"), "got: {msg}");
	assert!(msg.contains("disposed at:"), "got: {msg}");
}

#[test]
fn concurrent_ssr_reads_and_writes_never_panic_on_contention() {
	let signal = ArcRwSignal::new(0_usize);
	let writers = 4;
	let readers = 4;
	let iterations = 2_000;

	thread::scope(|scope| {
		for _ in 0..writers {
			let sig = signal.clone();
			scope.spawn(move || {
				for i in 0..iterations {
					sig.set(i);
					sig.update(|v| *v = v.wrapping_add(1));
				}
			});
		}
		for _ in 0..readers {
			let sig = signal.clone();
			scope.spawn(move || {
				for _ in 0..iterations {
					let _ = sig.get();
					let _ = sig.with(|v| *v);
				}
			});
		}
	});
}

static OBSERVER_TEST_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

#[test]
fn infinite_effect_loop_is_detected_with_source_locations() {
	let owner = fresh_owner();
	let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
		owner.with(|| {
			let a = RwSignal::new(0_i32);
			let b = RwSignal::new(0_i32);
			let _e1 = Effect::new(move |_| {
				let val = a();
				if val > 0 {
					b.set(val + 1);
				}
			});
			let _e2 = Effect::new(move |_| {
				let val = b();
				if val > 0 {
					a.set(val + 1);
				}
			});
			a.set(1);
		});
	}));
	let err = result.expect_err("infinite reactive loop must panic");
	let msg = err.downcast_ref::<String>().map_or("", String::as_str);
	assert!(msg.contains("infinite reactive effect loop"), "got: {msg}");
	owner.dispose();
}

#[test]
fn flight_recorder_and_site_registry_capture_bounded_trail() {
	flight_recorder::clear();
	let owner = fresh_owner();
	owner.with(|| {
		flight_recorder::breadcrumb(FlightEventKind::RouteChange, "/checkout");
		let total = RwSignal::new(10_u32);
		total.set(25);
		flight_recorder::breadcrumb(FlightEventKind::Action, "submit_order");
	});

	let events = flight_recorder::snapshot();
	assert!(events.iter().any(|e| {
		e.kind == FlightEventKind::RouteChange && e.tag.as_deref() == Some("/checkout")
	}));
	assert!(
		events
			.iter()
			.any(|e| e.kind == FlightEventKind::Action && e.tag.as_deref() == Some("submit_order"))
	);

	let formatted = flight_recorder::format_for_panic(10);
	assert!(formatted.contains("/checkout"));
	assert!(formatted.contains("submit_order"));

	let site_id = events
		.iter()
		.find_map(|e| e.site_id)
		.expect("site id registered");
	let entry = flight_recorder::lookup_site(site_id).expect("site lookup succeeds");
	assert!(entry.line > 0);
	owner.dispose();
}

#[test]
fn panic_trail_formats_the_newest_events_oldest_first_after_the_ring_wraps() {
	flight_recorder::clear();
	for _ in 0..flight_recorder::CAPACITY {
		flight_recorder::breadcrumb(FlightEventKind::Operation, "filler");
	}
	for tag in ["first", "second", "third"] {
		flight_recorder::breadcrumb(FlightEventKind::Action, tag);
	}

	let trail = flight_recorder::format_for_panic(2);
	let lines: Vec<&str> = trail.lines().collect();
	assert_eq!(lines.len(), 3, "{trail}");
	assert_eq!(lines[0], "recent causal trail:");
	assert!(lines[1].contains(" action (second) @ "), "{trail}");
	assert!(lines[2].contains(" action (third) @ "), "{trail}");

	// The same text the snapshot's owned events describe.
	let events = flight_recorder::snapshot();
	let mut expected = String::from("recent causal trail:\n");
	for event in &events[events.len() - 2..] {
		let location = event
			.location
			.as_ref()
			.expect("a breadcrumb has a location");
		let tag = event.tag.as_deref().expect("a breadcrumb has a tag");
		writeln!(
			expected,
			"  [{}] {} {} ({tag}) @ {location}",
			event.seq,
			event.tx,
			event.kind.as_str()
		)
		.expect("writing to a String");
	}
	assert_eq!(trail, expected);

	flight_recorder::clear();
	assert_eq!(flight_recorder::format_for_panic(16), "");
}

#[test]
fn store_subfields_isolate_siblings_and_patch_only_changed_fields() {
	#[derive(Clone, Debug, Default, PartialEq)]
	struct Panel {
		left: u32,
		right: u32,
	}

	impl PatchField for Panel {
		fn patch_field(&mut self, new: Self, path: &mut StorePath, changed: &mut Vec<StorePath>) {
			path.push(0);
			self.left.patch_field(new.left, path, changed);
			path.pop();
			path.push(1);
			self.right.patch_field(new.right, path, changed);
			path.pop();
		}
	}

	let owner = fresh_owner();
	owner.with(|| {
		let store = ArcStore::new(Panel { left: 1, right: 2 });
		let left = store.clone().subfield(0, |p| &p.left, |p| &mut p.left);
		let right = store.clone().subfield(1, |p| &p.right, |p| &mut p.right);

		let left_runs = Arc::new(AtomicUsize::new(0));
		let right_runs = Arc::new(AtomicUsize::new(0));

		let lr = Arc::clone(&left_runs);
		let l_handle = left.clone();
		let _e1 = Effect::new(move |_| {
			let _ = l_handle.get();
			lr.fetch_add(1, Ordering::SeqCst);
		});

		let rr = Arc::clone(&right_runs);
		let r_handle = right.clone();
		let _e2 = Effect::new(move |_| {
			let _ = r_handle.get();
			rr.fetch_add(1, Ordering::SeqCst);
		});

		assert_eq!(left_runs.load(Ordering::SeqCst), 1);
		assert_eq!(right_runs.load(Ordering::SeqCst), 1);

		right.set(20);
		assert_eq!(left_runs.load(Ordering::SeqCst), 1, "sibling stays quiet");
		assert_eq!(right_runs.load(Ordering::SeqCst), 2);

		// Patch changing only `left` must leave `right` quiet.
		store.patch(Panel {
			left: 10,
			right: 20,
		});
		assert_eq!(left_runs.load(Ordering::SeqCst), 2);
		assert_eq!(right_runs.load(Ordering::SeqCst), 2);
	});
	owner.dispose();
}

#[test]
fn shared_context_roundtrips_ssr_payloads_to_hydration() {
	let ssr = MemorySharedContext::new_ssr();
	let ssr_owner = Owner::new_root(Some(Arc::clone(&ssr) as Arc<dyn crate::SharedContext>));
	ssr_owner.with(|| {
		let ctx = Owner::current_shared_context().expect("ssr shared context");
		assert!(!ctx.is_browser());
		let slot = ctx.next_id();
		ctx.write_data(slot, r#"{"user":"ada"}"#.to_owned());
	});

	let payloads = ssr.take_all_data();
	let hydrate = MemorySharedContext::new_hydrate(payloads);
	let hydrate_owner =
		Owner::new_root(Some(Arc::clone(&hydrate) as Arc<dyn crate::SharedContext>));
	hydrate_owner.with(|| {
		let ctx = Owner::current_shared_context().expect("hydrate shared context");
		assert!(ctx.is_browser());
		assert!(ctx.is_hydrating());
		let slot = ctx.next_id();
		assert_eq!(ctx.read_data(slot).as_deref(), Some(r#"{"user":"ada"}"#));
	});
}

#[tokio::test]
async fn scoped_future_preserves_owner_across_await() {
	let owner = fresh_owner();
	let result = owner.with(|| {
		provide_context("hello-async".to_owned());
		ScopedFuture::new(async {
			crate::tick().await;
			use_context::<String>()
		})
	});
	assert_eq!(result.await.as_deref(), Some("hello-async"));
	owner.dispose();
}

#[test]
fn local_stored_value_holds_non_send_types_and_cleans_up() {
	let owner = fresh_owner();
	let handle = owner.with(|| {
		let rc = std::rc::Rc::new(7_u32);
		LocalStoredValue::new(rc)
	});
	assert_eq!(handle.try_with_value(|rc| **rc), Some(7));
	owner.cleanup();
	assert_eq!(handle.try_with_value(|rc| **rc), None);
}

#[test]
fn memo_cycle_is_detected_with_source_locations() {
	let _lock = OBSERVER_TEST_LOCK.lock();
	let recorder = GraphRecorder::new();
	let _prev = observer::set_observer(Arc::clone(&recorder) as Arc<dyn Observer>);
	let owner = fresh_owner();
	let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
		owner.with(|| {
			let gate = RwSignal::new(false);
			let b_slot = StoredValue::new(None::<Memo<i32>>);
			let a = Memo::new(move |_| {
				if gate() {
					b_slot.get_value().map_or(0, |b| b() + 1)
				} else {
					0
				}
			});
			let b = Memo::new(move |_| if gate() { a() + 1 } else { 0 });
			b_slot.set_value(Some(b));
			gate.set(true);
			let _ = a();
		});
	}));
	let err = result.expect_err("memo evaluation cycle must panic");
	let msg = err.downcast_ref::<String>().map_or("", String::as_str);
	assert!(msg.contains("reactive dependency cycle"), "got: {msg}");
	assert!(msg.contains("tests.rs:"), "got: {msg}");
	let snap = recorder.snapshot();
	assert!(!snap.cycles.is_empty(), "observer must record cycle chain");
	assert!(snap.cycles[0].len() >= 3);
	owner.dispose();
	observer::clear_observer();
}

#[test]
fn memo_pulled_before_downstream_memo_still_propagates_change() {
	let owner = fresh_owner();
	owner.with(|| {
		let src = RwSignal::new(1_i32);
		let mid = Memo::new(move |_| src.get() / 2);
		let leaf_a = Memo::new(move |_| mid.get() == 1);
		let leaf_b = Memo::new(move |_| mid.get() == 2);

		let effect_runs = Arc::new(AtomicUsize::new(0));
		let runs_c = Arc::clone(&effect_runs);
		let _eff = Effect::new(move |_| {
			runs_c.fetch_add(1, Ordering::SeqCst);
			mid.get()
		});

		assert_eq!(mid.get(), 0);
		assert!(!leaf_a.get());
		assert!(!leaf_b.get());
		assert_eq!(effect_runs.load(Ordering::SeqCst), 1);

		// Change src so mid changes 0 -> 1; pull mid BEFORE reading leaf_a/leaf_b.
		src.set(2);
		assert_eq!(mid.get(), 1);
		assert!(leaf_a.get(), "leaf_a must see mid's updated value");
		assert!(!leaf_b.get());
		assert_eq!(effect_runs.load(Ordering::SeqCst), 2);

		// Change src without changing mid (2 -> 3, both / 2 == 1); effect must not re-run.
		src.set(3);
		assert_eq!(mid.get(), 1);
		assert!(leaf_a.get());
		assert_eq!(effect_runs.load(Ordering::SeqCst), 2);

		// Change src so mid changes 1 -> 2; pull leaf_a BEFORE leaf_b.
		src.set(4);
		assert!(!leaf_a.get());
		assert!(leaf_b.get(), "sibling leaf_b must see mid's updated value");
		assert_eq!(effect_runs.load(Ordering::SeqCst), 3);
	});
	owner.dispose();
}

#[test]
fn try_init_local_custom_executor_preserves_existing_executor() {
	struct CountingExecutor(Arc<AtomicUsize>);

	impl crate::LocalCustomExecutor for CountingExecutor {
		fn spawn_local(&self, _fut: crate::PinnedLocalFuture<()>) {
			self.0.fetch_add(1, Ordering::SeqCst);
		}
	}

	// Run on a dedicated thread so thread-local executor state stays isolated
	// from any other test in the process.
	thread::spawn(|| {
		let primary = Arc::new(AtomicUsize::new(0));
		let fallback = Arc::new(AtomicUsize::new(0));

		assert!(crate::Executor::try_init_local_custom_executor(
			CountingExecutor(Arc::clone(&primary)),
		));
		assert!(!crate::Executor::try_init_local_custom_executor(
			CountingExecutor(Arc::clone(&fallback)),
		));

		crate::Executor::spawn_local(async {});
		assert_eq!(primary.load(Ordering::SeqCst), 1);
		assert_eq!(fallback.load(Ordering::SeqCst), 0);

		crate::Executor::clear_local_executor();
		assert!(crate::Executor::try_init_local_custom_executor(
			CountingExecutor(Arc::clone(&fallback)),
		));

		crate::Executor::spawn_local(async {});
		assert_eq!(primary.load(Ordering::SeqCst), 1);
		assert_eq!(fallback.load(Ordering::SeqCst), 1);
	})
	.join()
	.expect("executor test thread finished cleanly");
}
