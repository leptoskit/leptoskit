//! Deterministic reactive graph and query cache benchmark runner consumed by
//! `benchmarks/scripts/reactive_query_bench.ts` in CI.
//!
//! Locks in reactive fan-out, glitch-free diamond propagation, effect edge
//! reuse, O(1) query cache lookup/invalidation, and LKW v1 + LZ4 persistent
//! cache latency and byte budgets.
//!
//! Run with:
//! `cargo run --quiet --release -p leptoskit_query --example reactive_query_bench`

#[cfg(not(target_arch = "wasm32"))]
#[path = "reactive_query_bench/native.rs"]
mod native;

#[cfg(not(target_arch = "wasm32"))]
#[tokio::main(flavor = "current_thread")]
async fn main() {
	native::run();
}

#[cfg(target_arch = "wasm32")]
fn main() {
	panic!("reactive_query_bench runs on a native host, not on wasm32");
}
