//! The reactive layer: signal reads and writes, clean memo reads, diamond memo
//! propagation, effect re-runs, and fine-grained store subfield updates.
//!
//! These workloads measure the push-pull graph directly on the host or device
//! CPU so hot-path allocations, lock overhead, and owner leaks show up in the
//! pull-request comparison before they reach an app's frame time.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use leptoskit_reactive::Effect;
use leptoskit_reactive::Get;
use leptoskit_reactive::Memo;
use leptoskit_reactive::Owner;
use leptoskit_reactive::PatchField;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::Store;
use leptoskit_reactive::StorePath;
use leptoskit_reactive::Update;
use leptoskit_reactive::batch;

use crate::report::Config;
use crate::report::Report;
use crate::report::sample;

const SIGNAL_OPS: usize = 20_000;
const CLEAN_MEMO_READS: usize = 50_000;
const DIAMOND_UPDATES: usize = 4_000;
const EFFECT_RERUNS: usize = 4_000;
const STORE_OPS: usize = 4_000;
const STORE_PATCHES: usize = 1_000;

#[derive(Clone, Default, PartialEq)]
struct RowRecord {
	fields: [u64; 16],
}

impl PatchField for RowRecord {
	fn patch_field(&mut self, new: Self, path: &mut StorePath, changed: &mut Vec<StorePath>) {
		for index in 0..self.fields.len() {
			path.push(index);
			self.fields[index].patch_field(new.fields[index], path, changed);
			path.pop();
		}
	}
}

struct OwnedScope(Option<Owner>);

impl OwnedScope {
	fn new() -> Self {
		Self(Some(Owner::new_root(None)))
	}

	fn with<T>(&self, fun: impl FnOnce() -> T) -> T {
		self.0.as_ref().expect("scope alive until drop").with(fun)
	}
}

impl Drop for OwnedScope {
	fn drop(&mut self) {
		if let Some(owner) = self.0.take() {
			owner.dispose();
		}
	}
}

/// Runs every reactive-layer scenario into `report`.
pub fn run(report: &mut Report, config: Config) -> Result<(), String> {
	run_signals(report, config)?;
	run_memos(report, config)?;
	run_effects(report, config)?;
	run_store(report, config)?;
	Ok(())
}

fn run_signals(report: &mut Report, config: Config) -> Result<(), String> {
	let durations = sample(
		config,
		|| {
			let scope = OwnedScope::new();
			let signal = scope.with(|| RwSignal::new(0_u64));
			(scope, signal)
		},
		|(_, signal)| {
			let mut acc = 0_u64;
			for step in 1..=SIGNAL_OPS as u64 {
				signal.set(step);
				acc = acc.wrapping_add(signal.get());
			}

			std::hint::black_box(acc);
		},
	);

	// Verify outside the timed loop.
	let scope = OwnedScope::new();
	let signal = scope.with(|| RwSignal::new(0_u64));
	signal.set(42);
	let observed = signal.get();
	drop(scope);

	if observed != 42 {
		return Err(format!("reactive signal read {observed}, expected 42"));
	}

	report.duration(
		"reactive.signal-rw",
		"reactive: 20,000 signal write + read pairs",
		durations.clone(),
	);
	report.throughput(
		"reactive.signal-rw-throughput",
		"reactive: signal write + read pairs per second",
		SIGNAL_OPS as f64,
		&durations,
	);
	Ok(())
}

fn run_memos(report: &mut Report, config: Config) -> Result<(), String> {
	let clean_reads = sample(
		config,
		|| {
			let scope = OwnedScope::new();
			let memo = scope.with(|| {
				let a = RwSignal::new(3_u64);
				let b = RwSignal::new(5_u64);
				let c = RwSignal::new(7_u64);
				let d = RwSignal::new(11_u64);
				Memo::new(move |_| a.get() + b.get() + c.get() + d.get())
			});
			// Prime the memo once so all timed reads hit the clean path.
			std::hint::black_box(memo.get());
			(scope, memo)
		},
		|(_, memo)| {
			let mut acc = 0_u64;
			for _ in 0..CLEAN_MEMO_READS {
				acc = acc.wrapping_add(memo.get());
			}

			std::hint::black_box(acc);
		},
	);
	report.duration(
		"reactive.memo-clean-read",
		"reactive: 50,000 clean reads of a 4-source memo",
		clean_reads,
	);

	let diamond = sample(
		config,
		|| {
			let scope = OwnedScope::new();
			let (root, sink) = scope.with(|| {
				let root = RwSignal::new(1_u64);
				let left = Memo::new(move |_| root.get().wrapping_mul(3));
				let right = Memo::new(move |_| root.get().wrapping_add(7));
				let join = Memo::new(move |_| left.get().wrapping_add(right.get()));
				let sink = Memo::new(move |_| join.get().wrapping_mul(2));
				std::hint::black_box(sink.get());
				(root, sink)
			});
			(scope, root, sink)
		},
		|(_, root, sink)| {
			let mut acc = 0_u64;
			for step in 1..=DIAMOND_UPDATES as u64 {
				root.set(step);
				acc = acc.wrapping_add(sink.get());
			}

			std::hint::black_box(acc);
		},
	);

	// Verify diamond math: 2 * (3*x + (x + 7)) = 8*x + 14.
	let scope = OwnedScope::new();
	let actual = scope.with(|| {
		let root = RwSignal::new(1_u64);
		let left = Memo::new(move |_| root.get() * 3);
		let right = Memo::new(move |_| root.get() + 7);
		let join = Memo::new(move |_| left.get() + right.get());
		let sink = Memo::new(move |_| join.get() * 2);
		root.set(10);
		sink.get()
	});
	drop(scope);

	if actual != 94 {
		return Err(format!(
			"reactive diamond memo produced {actual}, expected 94"
		));
	}

	report.duration(
		"reactive.memo-diamond",
		"reactive: 4,000 updates across a 4-memo diamond",
		diamond,
	);
	Ok(())
}

fn run_effects(report: &mut Report, config: Config) -> Result<(), String> {
	let reruns = sample(
		config,
		|| {
			let scope = OwnedScope::new();
			let hits = Arc::new(AtomicU64::new(0));
			let (source, effect) = scope.with(|| {
				let source = RwSignal::new(0_u64);
				let hits_clone = Arc::clone(&hits);
				let effect = Effect::new(move |_| {
					let value = source.get();
					hits_clone.fetch_add(value & 1, Ordering::Relaxed);
				});
				(source, effect)
			});
			(scope, source, hits, effect)
		},
		|(_, source, hits, _)| {
			for step in 1..=EFFECT_RERUNS as u64 {
				source.set(step);
			}

			std::hint::black_box(hits.load(Ordering::Relaxed));
		},
	);

	let scope = OwnedScope::new();
	let hits = Arc::new(AtomicU64::new(0));
	scope.with(|| {
		let a = RwSignal::new(0_u64);
		let b = RwSignal::new(0_u64);
		let hits_clone = Arc::clone(&hits);
		let _effect = Effect::new(move |_| {
			let _ = a.get() + b.get();
			hits_clone.fetch_add(1, Ordering::Relaxed);
		});
		batch(|| {
			a.set(1);
			b.set(2);
		});
	});
	drop(scope);

	if hits.load(Ordering::Relaxed) != 2 {
		return Err(format!(
			"reactive batch effect ran {} times, expected 2",
			hits.load(Ordering::Relaxed)
		));
	}

	report.duration(
		"reactive.effect-rerun",
		"reactive: 4,000 signal updates triggering a subscribed effect",
		reruns,
	);
	Ok(())
}

fn run_store(report: &mut Report, config: Config) -> Result<(), String> {
	let subfield_rw = sample(
		config,
		|| {
			let scope = OwnedScope::new();
			let (store, effects) = scope.with(|| {
				let store = Store::new(RowRecord::default());
				let mut effects = Vec::with_capacity(8);
				for index in 0..8 {
					let field = store.subfield(
						index,
						move |row| &row.fields[index],
						move |row| &mut row.fields[index],
					);
					effects.push(Effect::new(move |_| {
						std::hint::black_box(field.get());
					}));
				}

				(store, effects)
			});
			(scope, store, effects)
		},
		|(_, store, _)| {
			let target = store.subfield(3, |row| &row.fields[3], |row| &mut row.fields[3]);
			let mut acc = 0_u64;
			for step in 1..=STORE_OPS as u64 {
				target.update(|value| *value = step);
				acc = acc.wrapping_add(target.get());
			}

			std::hint::black_box(acc);
		},
	);
	report.duration(
		"reactive.store-subfield-rw",
		"reactive: 4,000 store subfield update + read pairs with 8 subscribed fields",
		subfield_rw,
	);

	let patch = sample(
		config,
		|| {
			let scope = OwnedScope::new();
			let (store, effects) = scope.with(|| {
				let store = Store::new(RowRecord::default());
				let mut effects = Vec::with_capacity(16);
				for index in 0..16 {
					let field = store.subfield(
						index,
						move |row| &row.fields[index],
						move |row| &mut row.fields[index],
					);
					effects.push(Effect::new(move |_| {
						std::hint::black_box(field.get());
					}));
				}

				(store, effects)
			});
			(scope, store, effects)
		},
		|(_, store, _)| {
			let mut next = RowRecord::default();
			for step in 1..=STORE_PATCHES as u64 {
				next.fields[2] = step;
				next.fields[11] = step.wrapping_mul(3);
				store.patch(next.clone());
			}
		},
	);
	let scope = OwnedScope::new();
	let (left_val, right_val) = scope.with(|| {
		let store = Store::new(RowRecord::default());
		let left = store.subfield(0, |row| &row.fields[0], |row| &mut row.fields[0]);
		let right = store.subfield(1, |row| &row.fields[1], |row| &mut row.fields[1]);
		let mut updated = RowRecord::default();
		updated.fields[0] = 7;
		updated.fields[1] = 19;
		store.patch(updated);
		(left.get(), right.get())
	});
	drop(scope);

	if (left_val, right_val) != (7, 19) {
		return Err(format!(
			"reactive store patch produced ({left_val}, {right_val}), expected (7, 19)"
		));
	}

	report.duration(
		"reactive.store-patch",
		"reactive: 1,000 store patches updating 2 of 16 subscribed fields",
		patch,
	);

	Ok(())
}
