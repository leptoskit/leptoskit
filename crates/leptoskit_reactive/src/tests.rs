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
		let seen = Arc::new(crate::sync::Mutex::new(Vec::new()));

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
	let log = Arc::new(crate::sync::Mutex::new(Vec::<&'static str>::new()));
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

static OBSERVER_TEST_LOCK: crate::sync::Mutex<()> = crate::sync::Mutex::new(());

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

#[test]
fn effect_reruns_reuse_child_owner_without_leaking_zombies() {
	let parent = fresh_owner();
	let cleanups = Arc::new(AtomicUsize::new(0));
	let stale_context_seen = Arc::new(AtomicUsize::new(0));

	let (source, effect) = parent.with(|| {
		let source = RwSignal::new(0_usize);
		let cleanups_c = Arc::clone(&cleanups);
		let stale_c = Arc::clone(&stale_context_seen);
		let effect = Effect::new(move |_| {
			let value = source.get();
			// Context provided on run 0 must not leak into subsequent runs.
			if value > 0 && use_context::<u64>().is_some() {
				stale_c.fetch_add(1, Ordering::SeqCst);
			}
			if value == 0 {
				provide_context(99_u64);
			}

			let cc = Arc::clone(&cleanups_c);
			on_cleanup(move || {
				cc.fetch_add(1, Ordering::SeqCst);
			});
		});
		(source, effect)
	});

	assert_eq!(parent.child_count(), 1);

	for step in 1..=250 {
		source.set(step);
	}

	assert_eq!(
		parent.child_count(),
		1,
		"re-running an effect must reuse its single child owner"
	);
	assert_eq!(cleanups.load(Ordering::SeqCst), 250);
	assert_eq!(stale_context_seen.load(Ordering::SeqCst), 0);

	effect.dispose();
	assert_eq!(cleanups.load(Ordering::SeqCst), 251);
	assert_eq!(
		parent.child_count(),
		0,
		"disposing an effect must detach its child owner from its parent"
	);
	parent.dispose();
}

#[test]
fn a_disposed_owner_leaves_its_parent() {
	let parent = Owner::new_root(None);
	parent.child().dispose();
	let kept = parent.child();
	assert_eq!(parent.child_count(), 1);
	parent.cleanup();
	kept.dispose();
	assert_eq!(parent.child_count(), 0);
}

#[test]
fn an_owner_keeps_the_contexts_it_inherits() {
	let app = Owner::new_root(None);
	app.with(|| provide_context(1_u8));
	let screen = app.child();
	let build = app.child();
	build.with(|| {
		provide_context("build");
		provide_context(1_u16);
	});
	let part = build.child();
	part.with(|| provide_context(2_u16));
	let value = screen.child();
	value.with(|| provide_context(3_u32));
	part.with(|| provide_context(4_u32));

	value.inherit_contexts(&part);
	build.dispose();
	value.with(|| {
		assert_eq!(use_context::<&'static str>(), Some("build"));
		assert_eq!(use_context::<u16>(), Some(2), "the nearer one wins");
		assert_eq!(use_context::<u32>(), Some(3), "its own one stays");
		// Still the app's, not a copy.
		app.with(|| provide_context(5_u8));
		assert_eq!(use_context::<u8>(), Some(5));
	});
}

#[test]
fn batch_flushes_more_than_100_distinct_effects_without_false_cycle_panic() {
	let owner = fresh_owner();
	let runs = Arc::new(AtomicUsize::new(0));
	owner.with(|| {
		let source = RwSignal::new(0_usize);
		let mut effects = Vec::with_capacity(200);
		for _ in 0..200 {
			let runs_c = Arc::clone(&runs);
			effects.push(Effect::new(move |_| {
				let _ = source.get();
				runs_c.fetch_add(1, Ordering::SeqCst);
			}));
		}

		assert_eq!(runs.load(Ordering::SeqCst), 200);

		batch(|| {
			source.set(1);
		});
		assert_eq!(runs.load(Ordering::SeqCst), 400);
		drop(effects);
	});
	owner.dispose();
}

#[test]
fn small_list_spills_past_inline_capacity_for_many_subscribers_and_sources() {
	let owner = fresh_owner();
	owner.with(|| {
		let signals: Vec<_> = (0_i32..8).map(RwSignal::new).collect();
		let signals_for_memo = signals.clone();
		let sum = Memo::new(move |_| signals_for_memo.iter().map(Get::get).sum::<i32>());

		let hits = Arc::new(AtomicUsize::new(0));
		let mut effects = Vec::with_capacity(10);
		for _ in 0..10 {
			let hits_c = Arc::clone(&hits);
			effects.push(Effect::new(move |_| {
				let _ = sum.get();
				hits_c.fetch_add(1, Ordering::SeqCst);
			}));
		}

		assert_eq!(sum.get(), 28);
		assert_eq!(hits.load(Ordering::SeqCst), 10);

		signals[7].set(17);
		assert_eq!(sum.get(), 38);
		assert_eq!(hits.load(Ordering::SeqCst), 20);

		// Dispose half the effects and confirm remaining subscribers still fire.
		for effect in effects.drain(..5) {
			effect.dispose();
		}

		signals[0].set(10);
		assert_eq!(sum.get(), 48);
		assert_eq!(hits.load(Ordering::SeqCst), 25);
	});
	owner.dispose();
}

#[test]
fn store_nested_subfields_notify_ancestors_and_descendants_via_trie() {
	#[derive(Clone, Default, PartialEq)]
	struct Leaf {
		a: u32,
		b: u32,
	}

	#[derive(Clone, Default, PartialEq)]
	struct Branch {
		leaf: Leaf,
		sibling: u32,
	}

	impl PatchField for Leaf {
		fn patch_field(&mut self, new: Self, path: &mut StorePath, changed: &mut Vec<StorePath>) {
			path.push(0);
			self.a.patch_field(new.a, path, changed);
			path.pop();
			path.push(1);
			self.b.patch_field(new.b, path, changed);
			path.pop();
		}
	}

	impl PatchField for Branch {
		fn patch_field(&mut self, new: Self, path: &mut StorePath, changed: &mut Vec<StorePath>) {
			path.push(0);
			self.leaf.patch_field(new.leaf, path, changed);
			path.pop();
			path.push(1);
			self.sibling.patch_field(new.sibling, path, changed);
			path.pop();
		}
	}

	let owner = fresh_owner();
	owner.with(|| {
		let store = Store::new(Branch::default());
		let leaf = store.subfield(0, |b| &b.leaf, |b| &mut b.leaf);
		let leaf_a = leaf.clone().subfield(0, |l| &l.a, |l| &mut l.a);
		let leaf_b = leaf.clone().subfield(1, |l| &l.b, |l| &mut l.b);
		let sibling = store.subfield(1, |b| &b.sibling, |b| &mut b.sibling);

		let root_hits = Arc::new(AtomicUsize::new(0));
		let leaf_hits = Arc::new(AtomicUsize::new(0));
		let a_hits = Arc::new(AtomicUsize::new(0));
		let b_hits = Arc::new(AtomicUsize::new(0));
		let sibling_hits = Arc::new(AtomicUsize::new(0));

		let rc = Arc::clone(&root_hits);
		let _e_root = Effect::new(move |_| {
			let _ = store.with(|b| b.sibling);
			rc.fetch_add(1, Ordering::SeqCst);
		});
		let lc = Arc::clone(&leaf_hits);
		let leaf_sub = leaf.clone();
		let _e_leaf = Effect::new(move |_| {
			let _ = leaf_sub.with(|l| l.a);
			lc.fetch_add(1, Ordering::SeqCst);
		});
		let ac = Arc::clone(&a_hits);
		let a_sub = leaf_a.clone();
		let _e_a = Effect::new(move |_| {
			let _ = a_sub.get();
			ac.fetch_add(1, Ordering::SeqCst);
		});
		let bc = Arc::clone(&b_hits);
		let b_sub = leaf_b.clone();
		let _e_b = Effect::new(move |_| {
			let _ = b_sub.get();
			bc.fetch_add(1, Ordering::SeqCst);
		});
		let sc = Arc::clone(&sibling_hits);
		let sib_sub = sibling.clone();
		let _e_sib = Effect::new(move |_| {
			let _ = sib_sub.get();
			sc.fetch_add(1, Ordering::SeqCst);
		});

		// Updating leaf.a must notify root, leaf, and leaf.a — never leaf.b or sibling.
		leaf_a.update(|v| *v = 5);
		assert_eq!(root_hits.load(Ordering::SeqCst), 2);
		assert_eq!(leaf_hits.load(Ordering::SeqCst), 2);
		assert_eq!(a_hits.load(Ordering::SeqCst), 2);
		assert_eq!(b_hits.load(Ordering::SeqCst), 1);
		assert_eq!(sibling_hits.load(Ordering::SeqCst), 1);

		// Patching leaf with only b changed must notify root, leaf, and leaf.b — never leaf.a or sibling.
		leaf.patch(Leaf { a: 5, b: 9 });
		assert_eq!(root_hits.load(Ordering::SeqCst), 3);
		assert_eq!(leaf_hits.load(Ordering::SeqCst), 3);
		assert_eq!(a_hits.load(Ordering::SeqCst), 2);
		assert_eq!(b_hits.load(Ordering::SeqCst), 2);
		assert_eq!(sibling_hits.load(Ordering::SeqCst), 1);

		// Writing whole leaf must notify descendant leaf.a and leaf.b as well.
		leaf.set(Leaf { a: 10, b: 11 });
		assert_eq!(a_hits.load(Ordering::SeqCst), 3);
		assert_eq!(b_hits.load(Ordering::SeqCst), 3);
		assert_eq!(sibling_hits.load(Ordering::SeqCst), 1);
	});
	owner.dispose();
}

#[test]
fn memo_detaches_dropped_dynamic_branch_dependency() {
	let owner = fresh_owner();
	let computes = Arc::new(AtomicUsize::new(0));
	owner.with(|| {
		let use_a = RwSignal::new(true);
		let a = RwSignal::new(10_i32);
		let b = RwSignal::new(20_i32);
		let c = Arc::clone(&computes);
		let selected = Memo::new(move |_| {
			c.fetch_add(1, Ordering::SeqCst);
			if use_a.get() { a.get() } else { b.get() }
		});
		assert_eq!(selected.get(), 10);
		assert_eq!(computes.load(Ordering::SeqCst), 1);

		// Switch branch from `a` to `b`.
		use_a.set(false);
		assert_eq!(selected.get(), 20);
		assert_eq!(computes.load(Ordering::SeqCst), 2);

		// `a` was detached; updating `a` must not recompute `selected`.
		a.set(999);
		assert_eq!(selected.get(), 20);
		assert_eq!(computes.load(Ordering::SeqCst), 2);

		// `b` is active; updating `b` must recompute `selected`.
		b.set(42);
		assert_eq!(selected.get(), 42);
		assert_eq!(computes.load(Ordering::SeqCst), 3);
	});
	owner.dispose();
}

#[test]
fn diamond_render_effect_runs_once_without_stale_memo_glitch() {
	let owner = fresh_owner();
	owner.with(|| {
		// Case 1: Memo created before RenderEffect (`source` -> `doubled`,
		// `RenderEffect` reads both `source` and `doubled`).
		let source = RwSignal::new(1_i32);
		let doubled = Memo::new(move |_| source.get() * 10);
		let seen = Arc::new(crate::sync::Mutex::new(Vec::new()));
		let seen_c = Arc::clone(&seen);
		let _eff = RenderEffect::new(move |_| {
			seen_c.lock().push((source.get(), doubled.get()));
		});

		assert_eq!(*seen.lock(), vec![(1, 10)]);

		source.set(2);
		assert_eq!(
			*seen.lock(),
			vec![(1, 10), (2, 20)],
			"RenderEffect must run once with consistent (new_signal, new_memo)"
		);

		// Case 2: RenderEffect subscribes to `sig` BEFORE `derived` subscribes
		// to `sig`, so `sig`'s subscriber list visits `RenderEffect` first.
		let sig = RwSignal::new(1_i32);
		let enable = RwSignal::new(false);
		let derived = Memo::new(move |_| if enable.get() { sig.get() * 10 } else { 0 });
		let mid_fanout_log = Arc::new(crate::sync::Mutex::new(Vec::new()));
		let mid_fanout_writer = Arc::clone(&mid_fanout_log);
		let _eff2 = RenderEffect::new(move |_| {
			mid_fanout_writer.lock().push((sig.get(), derived.get()));
		});

		assert_eq!(*mid_fanout_log.lock(), vec![(1, 0)]);

		// Now `derived` subscribes to `sig` after `_eff2` is already registered.
		enable.set(true);
		assert_eq!(*mid_fanout_log.lock(), vec![(1, 0), (1, 10)]);

		sig.set(5);
		assert_eq!(
			*mid_fanout_log.lock(),
			vec![(1, 0), (1, 10), (5, 50)],
			"mid-fan-out flush must not expose stale memo or double-run RenderEffect"
		);

		// Case 3: Memo -> Memo diamond where RenderEffect subscribes to `m1`
		// before `m2` subscribes to `m1`.
		let root = RwSignal::new(2_i32);
		let m1 = Memo::new(move |_| root.get() * 3);
		let gate = RwSignal::new(false);
		let m2 = Memo::new(move |_| if gate.get() { m1.get() + 1 } else { 0 });
		let memo_diamond_log = Arc::new(crate::sync::Mutex::new(Vec::new()));
		let memo_diamond_writer = Arc::clone(&memo_diamond_log);
		let _eff3 = RenderEffect::new(move |_| {
			memo_diamond_writer.lock().push((m1.get(), m2.get()));
		});

		assert_eq!(*memo_diamond_log.lock(), vec![(6, 0)]);

		gate.set(true);
		assert_eq!(*memo_diamond_log.lock(), vec![(6, 0), (6, 7)]);

		root.set(4);
		assert_eq!(
			*memo_diamond_log.lock(),
			vec![(6, 0), (6, 7), (12, 13)],
			"Memo fan-out must mark sibling memos before flushing RenderEffect"
		);
	});
	owner.dispose();
}

#[test]
fn effect_reuses_steady_state_sources_and_detaches_dynamic_branch() {
	struct UnsubscribeLog {
		edges: crate::sync::Mutex<Vec<(crate::NodeId, crate::NodeId)>>,
	}

	impl Observer for UnsubscribeLog {
		fn unsubscribed(&self, source: crate::NodeId, subscriber: crate::NodeId) {
			self.edges.lock().push((source, subscriber));
		}
	}

	struct ClearObserverGuard;

	impl Drop for ClearObserverGuard {
		fn drop(&mut self) {
			observer::clear_observer();
		}
	}

	let _lock = OBSERVER_TEST_LOCK.lock();
	let log = Arc::new(UnsubscribeLog {
		edges: crate::sync::Mutex::new(Vec::new()),
	});
	let _prev = observer::set_observer(Arc::clone(&log) as Arc<dyn Observer>);
	let _clear_observer = ClearObserverGuard;

	let count_unsub = |src: crate::NodeId, sub: crate::NodeId| {
		log.edges
			.lock()
			.iter()
			.filter(|&&(s, e)| s == src && e == sub)
			.count()
	};

	let owner = fresh_owner();
	owner.with(|| {
		let flag = RwSignal::new(true);
		let a = RwSignal::new(10_i32);
		let b = RwSignal::new(20_i32);
		let seen = Arc::new(crate::sync::Mutex::new(Vec::new()));
		let seen_c = Arc::clone(&seen);

		let eff = Effect::new(move |_| {
			let value = if flag.get() { a.get() } else { b.get() };
			seen_c.lock().push(value);
		});
		let eff_id = eff.id();

		assert_eq!(*seen.lock(), vec![10]);

		// Steady-state re-runs keep unchanged edges subscribed without
		// detaching and re-attaching upstream subscriber sets.
		a.set(11);
		a.set(12);
		assert_eq!(*seen.lock(), vec![10, 11, 12]);
		assert_eq!(count_unsub(flag.id(), eff_id), 0);
		assert_eq!(count_unsub(a.id(), eff_id), 0);

		// Switching branch from `a` to `b` must detach `a` while retaining
		// `flag`.
		flag.set(false);
		assert_eq!(*seen.lock(), vec![10, 11, 12, 20]);
		assert_eq!(count_unsub(flag.id(), eff_id), 0);
		assert_eq!(count_unsub(a.id(), eff_id), 1);

		// Future updates to detached `a` must not re-run the effect.
		a.set(999);
		assert_eq!(*seen.lock(), vec![10, 11, 12, 20]);

		// Active branch `b` still triggers re-runs without detaching.
		b.set(42);
		assert_eq!(*seen.lock(), vec![10, 11, 12, 20, 42]);
		assert_eq!(count_unsub(flag.id(), eff_id), 0);
		assert_eq!(count_unsub(b.id(), eff_id), 0);

		// Disposing the effect stops future runs on both `flag` and `b`.
		eff.dispose();
		assert!(eff.is_disposed());
		flag.set(true);
		b.set(100);
		assert_eq!(*seen.lock(), vec![10, 11, 12, 20, 42]);
	});
	owner.dispose();
}

#[test]
fn effect_panic_detaches_unread_prev_sources() {
	let owner = fresh_owner();
	owner.with(|| {
		let should_panic = RwSignal::new(false);
		let a = RwSignal::new(1_i32);
		let b = RwSignal::new(2_i32);
		let runs = Arc::new(AtomicUsize::new(0));
		let runs_c = Arc::clone(&runs);

		let _eff = Effect::new(move |_| {
			runs_c.fetch_add(1, Ordering::SeqCst);
			assert!(!should_panic.get(), "intentional effect panic");
			let _ = (a.get(), b.get());
		});

		assert_eq!(runs.load(Ordering::SeqCst), 1);

		// Panicking after reading `should_panic` (before `a` and `b`) must
		// still detach stale `a` and `b` via the RAII run guard.
		let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
			should_panic.set(true);
		}));
		assert!(panic_result.is_err());
		assert_eq!(runs.load(Ordering::SeqCst), 2);

		// `a` and `b` were not read before the panic, so updating them must not
		// re-run the effect.
		a.set(10);
		b.set(20);
		assert_eq!(runs.load(Ordering::SeqCst), 2);

		// `should_panic` was read before the panic, so flipping it back
		// recovers and re-subscribes to `a` and `b`.
		should_panic.set(false);
		assert_eq!(runs.load(Ordering::SeqCst), 3);

		a.set(11);
		assert_eq!(runs.load(Ordering::SeqCst), 4);
	});
	owner.dispose();
}

#[test]
fn owner_cleanup_batches_disposal_and_drops_values_outside_arena_lock() {
	struct ReentrantDrop {
		label: &'static str,
		order: Arc<crate::sync::Mutex<Vec<&'static str>>>,
		other_signal: RwSignal<i32>,
		reentered_ok: Arc<AtomicUsize>,
	}

	impl Drop for ReentrantDrop {
		fn drop(&mut self) {
			self.order.lock().push(self.label);
			// Re-entering `ARENA` (both read and write) inside a `Drop` impl
			// during `Owner::cleanup` must not deadlock.
			let _ = self.other_signal.is_disposed();
			let temp = RwSignal::new(7_i32);
			assert_eq!(temp.get_untracked(), 7);
			temp.dispose();
			self.reentered_ok.fetch_add(1, Ordering::SeqCst);
		}
	}

	let owner = fresh_owner();
	let order = Arc::new(crate::sync::Mutex::new(Vec::new()));
	let reentered_ok = Arc::new(AtomicUsize::new(0));

	let (s1, s2, s3) = owner.with(|| {
		let s1 = RwSignal::new(1_i32);
		let _v1 = StoredValue::new(ReentrantDrop {
			label: "first",
			order: Arc::clone(&order),
			other_signal: s1,
			reentered_ok: Arc::clone(&reentered_ok),
		});
		let s2 = RwSignal::new(2_i32);
		let _v2 = StoredValue::new(ReentrantDrop {
			label: "second",
			order: Arc::clone(&order),
			other_signal: s2,
			reentered_ok: Arc::clone(&reentered_ok),
		});
		let s3 = RwSignal::new(3_i32);
		(s1, s2, s3)
	});

	assert!(!s1.is_disposed());
	assert!(!s2.is_disposed());
	assert!(!s3.is_disposed());

	owner.cleanup();

	assert!(s1.is_disposed());
	assert!(s2.is_disposed());
	assert!(s3.is_disposed());
	assert_eq!(*order.lock(), vec!["second", "first"]);
	assert_eq!(reentered_ok.load(Ordering::SeqCst), 2);
}

#[test]
fn store_large_patch_deduplicates_triggers_past_linear_threshold() {
	#[derive(Clone, PartialEq)]
	struct ManyFields(Vec<u32>);

	impl PatchField for ManyFields {
		fn patch_field(&mut self, new: Self, path: &mut StorePath, changed: &mut Vec<StorePath>) {
			for (idx, (curr, next)) in self.0.iter_mut().zip(new.0).enumerate() {
				path.push(idx);
				curr.patch_field(next, path, changed);
				path.pop();
			}
		}
	}

	let owner = fresh_owner();
	owner.with(|| {
		let total = 40_usize;
		let changed_count = 32_usize;
		let store = Store::new(ManyFields(vec![0; total]));

		let root_hits = Arc::new(AtomicUsize::new(0));
		let rc = Arc::clone(&root_hits);
		let _e_root = Effect::new(move |_| {
			let _ = store.with(|m| m.0.len());
			rc.fetch_add(1, Ordering::SeqCst);
		});

		let mut field_hits = Vec::with_capacity(total);
		let mut field_effects = Vec::with_capacity(total);

		for idx in 0..total {
			let subfield = store.subfield(idx, move |m| &m.0[idx], move |m| &mut m.0[idx]);
			let hits = Arc::new(AtomicUsize::new(0));
			let hits_c = Arc::clone(&hits);
			let eff = Effect::new(move |_| {
				let _ = subfield.get();
				hits_c.fetch_add(1, Ordering::SeqCst);
			});
			field_hits.push(hits);
			field_effects.push(eff);
		}

		assert_eq!(root_hits.load(Ordering::SeqCst), 1);

		// Patch 32 fields (past `LINEAR_DEDUP_LIMIT = 16`): every path revisits
		// the shared root trigger, which must be deduplicated cleanly.
		let mut next = vec![0; total];
		for slot in next.iter_mut().take(changed_count) {
			*slot = 1;
		}
		store.patch(ManyFields(next));

		assert_eq!(root_hits.load(Ordering::SeqCst), 2);
		for (idx, hits) in field_hits.iter().enumerate() {
			let expected = if idx < changed_count { 2 } else { 1 };
			assert_eq!(
				hits.load(Ordering::SeqCst),
				expected,
				"field {idx} run count mismatch"
			);
		}
		drop(field_effects);
	});
	owner.dispose();
}
