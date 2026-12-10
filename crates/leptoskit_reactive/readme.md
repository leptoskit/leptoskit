# `leptoskit_reactive`

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_reactive"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_reactive"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_reactive.svg"></a>
  <a href="https://docs.rs/leptoskit_reactive"><img alt="docs.rs" src="https://docs.rs/leptoskit_reactive/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=reactiveSummary} -->

Fine-grained push-pull reactive graph, field-level `Store`s, scoped async executor, causal `Observer` graph hooks, automatic cycle and use-after-dispose forensics, and a bounded zero-PII production `FlightRecorder`. Compiles to pure WebAssembly with zero `web-sys`, `js-sys`, or `wasm-bindgen` imports by default and supports callable signal reads on stable Rust.

<!-- {/reactiveSummary} -->

## Highlights

- **Zero browser coupling:** compiles to pure WebAssembly on `wasm32-unknown-unknown` with zero `web-sys`, `js-sys`, or `wasm-bindgen` imports by default, so native `wasmi` guests need no browser shims.
- **Thread-safe by construction:** backed by `parking_lot::RwLock` with recursive reads and drop-outside-lock semantics, eliminating lock-contention false disposal panics during multi-threaded SSR.
- **Causal observability & self-healing:** built-in `Observer` hooks (`NodeId`, `OwnerId`, `TxId`, `#[track_caller]` locations, live dependency edges, "why did this run?" traces), automatic infinite-loop/cycle detection, exact use-after-dispose forensics, and a bounded zero-PII production `FlightRecorder` with compact `SiteId` symbol maps.
- **Stable Rust callable syntax:** signals and memos can be read as functions (`count()`) on stable Rust with no nightly compiler features.
