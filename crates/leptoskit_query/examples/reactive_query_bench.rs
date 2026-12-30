//! Deterministic reactive graph and query cache benchmark runner consumed by
//! `benchmarks/scripts/reactive_query_bench.ts` in CI.
//!
//! Locks in reactive fan-out, glitch-free diamond propagation, effect edge
//! reuse, O(1) query cache lookup/invalidation, and LKW v1 + LZ4 persistent
//! cache latency and byte budgets.
//!
//! Run with:
//! `cargo run --quiet --release -p leptoskit_query --example reactive_query_bench`

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use leptoskit_query::DEFAULT_MAX_PERSIST_BYTES;
use leptoskit_query::GcTime;
use leptoskit_query::NetworkMode;
use leptoskit_query::QueryClient;
use leptoskit_query::QueryDefaults;
use leptoskit_query::QueryFilter;
use leptoskit_query::QueryScope;
use leptoskit_query::RefetchOn;
use leptoskit_query::decode_snapshot;
use leptoskit_query::encode_snapshot;
use leptoskit_reactive::Effect;
use leptoskit_reactive::Executor;
use leptoskit_reactive::Get;
use leptoskit_reactive::Memo;
use leptoskit_reactive::Owner;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::batch;
use serde::Deserialize;
use serde::Serialize;

const FANOUT_SUBSCRIBERS: usize = 512;
const FANOUT_UPDATES: usize = 200;
const DIAMOND_UPDATES: usize = 4_000;
const EFFECT_REUSE_UPDATES: usize = 4_000;
const EDGE_REUSE_INITIAL_TAIL_SUM: u64 = 9;

const QUERY_CACHE_KEYS: u64 = 1_000;
const QUERY_LOOKUP_ROUNDS: usize = 20;
const QUERY_INVALIDATE_ROUNDS: usize = 50;
const SCOPE_A_MULTIPLIER: u64 = 10;
const SCOPE_B_MULTIPLIER: u64 = 20;

const PERSIST_PAGES: u64 = 40;
const PERSIST_ROWS_PER_PAGE: u64 = 40;
const PERSIST_ITERS: usize = 20;
const PAGE_ID_STRIDE: u64 = 100;
const CATEGORY_MODULUS: u64 = 4;
const ACTIVE_SKIP_MODULUS: u64 = 3;
const SCORE_STEP: i64 = 25;
const SCORE_OFFSET: i64 = 1_000;

const BASE_UNIX_MS: u64 = 1_750_000_000_000;
const PAGE_TIMESTAMP_STEP_MS: u64 = 1_000;
const SNAPSHOT_ENCODE_OFFSET_MS: u64 = 10_000;
const SNAPSHOT_DECODE_OFFSET_MS: u64 = 20_000;
const SNAPSHOT_MAX_AGE_HOURS: u64 = 24;
const STALE_TIME_HOURS: u64 = 1;
const MS_PER_SEC: f64 = 1_000.0;

#[derive(Serialize)]
struct MetricEntry {
	unit: &'static str,
	class: &'static str,
	label: &'static str,
	value: f64,
}

#[derive(Serialize)]
struct BenchOutput {
	metrics: BTreeMap<&'static str, MetricEntry>,
}

type MetricsMap = BTreeMap<&'static str, MetricEntry>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct BenchRecord {
	id: u64,
	category: String,
	title: String,
	summary: String,
	score: i64,
	active: bool,
}

fn push_metric(
	metrics: &mut MetricsMap,
	id: &'static str,
	unit: &'static str,
	class: &'static str,
	label: &'static str,
	value: f64,
) {
	metrics.insert(
		id,
		MetricEntry {
			unit,
			class,
			label,
			value,
		},
	);
}

fn elapsed_ms(start: Instant) -> f64 {
	start.elapsed().as_secs_f64() * MS_PER_SEC
}

fn quiet_client() -> QueryClient {
	QueryClient::new().with_defaults(
		QueryDefaults::new()
			.with_refetch_on_window_focus(RefetchOn::Never)
			.with_refetch_on_reconnect(RefetchOn::Never)
			.with_network_mode(NetworkMode::Always),
	)
}

fn measure_fanout() -> (f64, u64) {
	let owner = Owner::new_root(None);
	let runs = Arc::new(AtomicU64::new(0));

	let elapsed = owner.with(|| {
		let source = RwSignal::new(0u64);
		let mut effects = Vec::with_capacity(FANOUT_SUBSCRIBERS);

		for _ in 0..FANOUT_SUBSCRIBERS {
			let runs_ref = Arc::clone(&runs);
			effects.push(Effect::new(move |_| {
				let _ = std::hint::black_box(source.get());
				runs_ref.fetch_add(1, Ordering::Relaxed);
			}));
		}

		runs.store(0, Ordering::Relaxed);
		let start = Instant::now();

		for step in 1..=FANOUT_UPDATES as u64 {
			source.set(step);
		}

		let ms = elapsed_ms(start);
		std::hint::black_box(effects);
		ms
	});
	owner.dispose();

	let expected = (FANOUT_SUBSCRIBERS * FANOUT_UPDATES) as u64;
	let failed = u64::from(runs.load(Ordering::Relaxed) != expected);
	(elapsed, failed)
}

fn measure_diamond() -> (f64, u64) {
	let owner = Owner::new_root(None);
	let glitches = Arc::new(AtomicU64::new(0));
	let evals = Arc::new(AtomicU64::new(0));

	let elapsed = owner.with(|| {
		let source = RwSignal::new(0u64);
		let left = Memo::new(move |_| source.get().wrapping_mul(2));
		let right = Memo::new(move |_| source.get().wrapping_mul(2));
		let glitches_ref = Arc::clone(&glitches);
		let evals_ref = Arc::clone(&evals);

		let _effect = Effect::new(move |_| {
			if left.get() != right.get() {
				glitches_ref.fetch_add(1, Ordering::Relaxed);
			}

			evals_ref.fetch_add(1, Ordering::Relaxed);
		});

		evals.store(0, Ordering::Relaxed);
		let start = Instant::now();

		for step in 1..=DIAMOND_UPDATES as u64 {
			batch(|| source.set(step));
		}

		elapsed_ms(start)
	});
	owner.dispose();

	let ok = glitches.load(Ordering::Relaxed) == 0
		&& evals.load(Ordering::Relaxed) == DIAMOND_UPDATES as u64;
	(elapsed, u64::from(!ok))
}

fn measure_edge_reuse() -> (f64, u64) {
	let owner = Owner::new_root(None);
	let acc = Arc::new(AtomicU64::new(0));

	let elapsed = owner.with(|| {
		let signal_a = RwSignal::new(1u64);
		let signal_b = RwSignal::new(2u64);
		let signal_c = RwSignal::new(3u64);
		let signal_d = RwSignal::new(4u64);
		let acc_ref = Arc::clone(&acc);

		let _effect = Effect::new(move |_| {
			let sum = signal_a.get() + signal_b.get() + signal_c.get() + signal_d.get();
			acc_ref.store(sum, Ordering::Relaxed);
		});

		let start = Instant::now();

		for step in 1..=EFFECT_REUSE_UPDATES as u64 {
			signal_a.set(step);
		}

		elapsed_ms(start)
	});
	owner.dispose();

	let expected = EFFECT_REUSE_UPDATES as u64 + EDGE_REUSE_INITIAL_TAIL_SUM;
	let failed = u64::from(acc.load(Ordering::Relaxed) != expected);
	(elapsed, failed)
}

fn measure_reactive(metrics: &mut MetricsMap) -> u64 {
	let (fanout_ms, fanout_fail) = measure_fanout();
	let (diamond_ms, diamond_fail) = measure_diamond();
	let (edge_reuse_ms, edge_fail) = measure_edge_reuse();

	push_metric(
		metrics,
		"reactive.fanout_512x200.ms",
		"ms",
		"latency",
		"signal fan-out (512 effects x 200 updates)",
		fanout_ms,
	);
	push_metric(
		metrics,
		"reactive.diamond_4000.ms",
		"ms",
		"latency",
		"glitch-free diamond memos (4,000 updates)",
		diamond_ms,
	);
	push_metric(
		metrics,
		"reactive.effect_edge_reuse_4000.ms",
		"ms",
		"latency",
		"effect edge reuse (4,000 updates)",
		edge_reuse_ms,
	);

	fanout_fail + diamond_fail + edge_fail
}

fn measure_lookup_and_invalidate(metrics: &mut MetricsMap) -> u64 {
	let owner = Owner::new_root(None);

	let (lookup_ms, invalidate_ms, failed) = owner.with(|| {
		let client = quiet_client();
		let stale = Duration::from_hours(STALE_TIME_HOURS);
		let scope_a: QueryScope<u64, u64, String> =
			QueryScope::new(|key: u64| async move { Ok(key * SCOPE_A_MULTIPLIER) })
				.with_name("items")
				.with_stale_time(stale)
				.with_ssr();
		let scope_b: QueryScope<u64, u64, String> =
			QueryScope::new(|key: u64| async move { Ok(key * SCOPE_B_MULTIPLIER) })
				.with_name("metrics")
				.with_stale_time(stale)
				.with_ssr();

		for key in 0..QUERY_CACHE_KEYS {
			client.set_query_data_at(&scope_a, key, key * SCOPE_A_MULTIPLIER, BASE_UNIX_MS + key);
			client.set_query_data_at(&scope_b, key, key * SCOPE_B_MULTIPLIER, BASE_UNIX_MS + key);
		}

		let t_lookup = Instant::now();
		let sum = run_lookup_rounds(&client, &scope_a);
		std::hint::black_box(sum);
		let lookup_ms = elapsed_ms(t_lookup);

		let expected_sum = (0..QUERY_CACHE_KEYS)
			.map(|key| key * SCOPE_A_MULTIPLIER)
			.sum::<u64>()
			* (QUERY_LOOKUP_ROUNDS as u64);

		let t_inv = Instant::now();

		for _ in 0..QUERY_INVALIDATE_ROUNDS {
			client.invalidate_queries(QueryFilter::scope(&scope_a));
		}

		let invalidate_ms = elapsed_ms(t_inv);
		(lookup_ms, invalidate_ms, u64::from(sum != expected_sum))
	});
	owner.dispose();

	push_metric(
		metrics,
		"query.cache_lookup_20000.ms",
		"ms",
		"latency",
		"O(1) query cache lookups (20,000 reads)",
		lookup_ms,
	);
	push_metric(
		metrics,
		"query.invalidate_scope_50.ms",
		"ms",
		"latency",
		"query scope invalidation (50x / 2,000 entries)",
		invalidate_ms,
	);

	failed
}

fn run_lookup_rounds(client: &QueryClient, scope: &QueryScope<u64, u64, String>) -> u64 {
	let mut sum = 0u64;

	for _ in 0..QUERY_LOOKUP_ROUNDS {
		for key in 0..QUERY_CACHE_KEYS {
			sum = sum.wrapping_add(client.get_query_data(scope, &key).unwrap_or(0));
		}
	}

	sum
}

fn build_record_page(page: u64) -> Vec<BenchRecord> {
	(0..PERSIST_ROWS_PER_PAGE)
		.map(|idx| BenchRecord {
			id: page * PAGE_ID_STRIDE + idx,
			category: format!("category-{}", idx % CATEGORY_MODULUS),
			title: format!("Quarterly report item #{}", page * PAGE_ID_STRIDE + idx),
			summary: "Structured offline-first record payload repeated across rows for \
			          columnar and LZ4 compression efficiency."
				.to_owned(),
			score: (idx as i64) * SCORE_STEP + SCORE_OFFSET,
			active: idx % ACTIVE_SKIP_MODULUS != 0,
		})
		.collect()
}

fn run_persist_roundtrip(state: &leptoskit_query::DehydratedState) -> (f64, Vec<u8>, u64) {
	let encode_at = BASE_UNIX_MS + SNAPSHOT_ENCODE_OFFSET_MS;
	let decode_at = BASE_UNIX_MS + SNAPSHOT_DECODE_OFFSET_MS;
	let max_age = Duration::from_hours(SNAPSHOT_MAX_AGE_HOURS);

	let mut last_wire = Vec::new();
	let mut failures = 0u64;
	let start = Instant::now();

	for _ in 0..PERSIST_ITERS {
		last_wire = encode_snapshot(state, "bench-v1", encode_at, DEFAULT_MAX_PERSIST_BYTES)
			.expect("encode snapshot");
		let decoded =
			decode_snapshot(&last_wire, "bench-v1", max_age, decode_at).expect("decode snapshot");
		failures += u64::from(decoded.queries.len() != PERSIST_PAGES as usize);
		std::hint::black_box(decoded);
	}

	(elapsed_ms(start), last_wire, failures)
}

fn measure_persist_cache(metrics: &mut MetricsMap) -> u64 {
	let owner = Owner::new_root(None);

	let (persist_ms, wire_bytes, json_bytes, failures) = owner.with(|| {
		let client = quiet_client();
		let rec_scope: QueryScope<u64, Vec<BenchRecord>, String> =
			QueryScope::new(|_key: u64| async move { Ok(Vec::new()) })
				.with_name("records")
				.with_stale_time(Duration::from_hours(STALE_TIME_HOURS))
				.with_ssr();

		for page in 0..PERSIST_PAGES {
			client.set_query_data_at(
				&rec_scope,
				page,
				build_record_page(page),
				BASE_UNIX_MS + page * PAGE_TIMESTAMP_STEP_MS,
			);
		}

		let state = client.dehydrate_persistable(&QueryFilter::all());
		let json_len = serde_json::to_vec(&state).expect("json snapshot").len();
		let (persist_ms, last_wire, mut gate_failures) = run_persist_roundtrip(&state);

		let decode_at = BASE_UNIX_MS + SNAPSHOT_DECODE_OFFSET_MS;
		let max_age = Duration::from_hours(SNAPSHOT_MAX_AGE_HOURS);
		let final_decoded =
			decode_snapshot(&last_wire, "bench-v1", max_age, decode_at).expect("final decode");
		let restored = quiet_client();
		restored.hydrate_with_gc_time(final_decoded, GcTime::Never);

		gate_failures += (0..PERSIST_PAGES)
			.filter(|page| {
				restored.get_query_data(&rec_scope, page) != client.get_query_data(&rec_scope, page)
			})
			.count() as u64;

		(persist_ms, last_wire.len(), json_len, gate_failures)
	});
	owner.dispose();

	push_metric(
		metrics,
		"query.persist_roundtrip_20.ms",
		"ms",
		"duration",
		"LKW v1 + LZ4 persist encode/decode (40 pages x 20x)",
		persist_ms,
	);
	push_metric(
		metrics,
		"query.persist_lkw_lz4.bytes",
		"bytes",
		"bytes",
		"compressed offline cache snapshot (LKW v1 + LZ4)",
		wire_bytes as f64,
	);
	push_metric(
		metrics,
		"query.persist_json_baseline.bytes",
		"bytes",
		"bytes",
		"uncompressed JSON cache snapshot (reference)",
		json_bytes as f64,
	);

	failures
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
	Executor::init_tokio();
	let mut metrics = BTreeMap::new();

	let reactive_failures = measure_reactive(&mut metrics);
	let lookup_failures = measure_lookup_and_invalidate(&mut metrics);
	let persist_failures = measure_persist_cache(&mut metrics);

	push_metric(
		&mut metrics,
		"reactive_query.correctness.gate",
		"count",
		"gate",
		"reactive glitch and query cache gate failures",
		(reactive_failures + lookup_failures + persist_failures) as f64,
	);

	let output = BenchOutput { metrics };
	println!(
		"{}",
		serde_json::to_string_pretty(&output).expect("serialize benchmark JSON")
	);
}
