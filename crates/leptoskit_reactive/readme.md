# `leptoskit_reactive`

Fine-grained push-pull reactive primitives, field-level stores, scoped async execution, and causal observability for `leptoskit`.

## Highlights

- **Zero browser coupling:** compiles to pure WebAssembly on `wasm32-unknown-unknown` with zero `web-sys`, `js-sys`, or `wasm-bindgen` imports by default, so native `wasmi` guests need no browser shims.
- **Thread-safe by construction:** backed by `parking_lot::RwLock` with recursive reads and drop-outside-lock semantics, eliminating lock-contention false disposal panics during multi-threaded SSR.
- **Causal observability & self-healing:** built-in `Observer` hooks (`NodeId`, `OwnerId`, `TxId`, `#[track_caller]` locations, live dependency edges, "why did this run?" traces), automatic infinite-loop/cycle detection, exact use-after-dispose forensics, and a bounded zero-PII production `FlightRecorder` with compact `SiteId` symbol maps.
- **Stable Rust callable syntax:** signals and memos can be read as functions (`count()`) on stable Rust with no nightly compiler features.
