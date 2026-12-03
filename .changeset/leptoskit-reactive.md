---
"leptoskit_reactive": minor
---

# Internalize the reactive graph and causal observability in `leptoskit_reactive`

Adds the new `leptoskit_reactive` crate as the foundation for decoupling `leptoskit` from upstream `reactive_graph`, `reactive_stores`, `hydration_context`, and `any_spawner`:

- Push-pull glitch-free reactive primitives (`RwSignal`, `ReadSignal`, `WriteSignal`, `ArcRwSignal`, `ArcTrigger`, `Trigger`, `Signal`, `Memo`, `ArcMemo`, `Effect`, `ImmediateEffect`, `RenderEffect`, `StoredValue`, `LocalStoredValue`) backed by `parking_lot::RwLock` so multi-threaded SSR contention never triggers false disposal panics.
- Stable-Rust callable syntax (`signal()`) with zero nightly compiler requirement.
- Field-level reactive stores (`ArcStore`, `Store`, `Subfield`, `PatchField`).
- Target-neutral async `Executor` and `ScopedFuture`, plus `SharedContext` / `MemorySharedContext` for SSR hydration.
- First-class causal observability: zero-cost-when-off `Observer` hooks and `GraphRecorder` (`why_ran` causal chains), automatic cycle and infinite-effect-loop detection, exact `file:line:col` use-after-dispose tombstones, and a bounded zero-PII production `FlightRecorder` with compact `SiteId` symbol maps.
- Zero `web-sys`, `js-sys`, or `wasm-bindgen` dependencies by default on `wasm32-unknown-unknown`.
