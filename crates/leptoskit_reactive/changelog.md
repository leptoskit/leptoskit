# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Fixes

#### Zero-clone query predicates and glitch-free reactive fan-out

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1895](https://github.com/leptoskit/leptoskit/pull/1895)

Eliminates deep payload clones during query status checks, fixes mid-fan-out reactive glitches, reuses steady-state effect edges, and removes quadratic cache and hydration scans:

- **`leptoskit_reactive`**: Brackets subscriber fan-out in RAII `BatchGuard` with `mark_dirty_from_memo` so diamond `RenderEffect`s run once without stale-memo glitches, reuses unchanged upstream edges in `EffectInner` with unwind-safe cleanup, batches `Owner::cleanup_at` arena disposal under a single write lock, and promotes `TriggerBatch` dedup past 16 entries from linear scan to indexed `HashSet`.
- **`leptoskit_query`**: Eliminates `T`/`E` clones in `Observer::{status, is_pending, is_loading, is_success, is_error, is_placeholder_data}` and `QueryHandle::{select, select_memo}`, reads `Observer::current` once in `get()`, batches signal transitions in `begin_fetch`/`write_data`/`set_error`/`reset`, honors `data_eq` in `write_data`, adds `O(1)` bucket lookups in `CacheInner::find_all`, replaces `O(M^2)` hydration eviction with a `BTreeSet` expiry index + bulk `hydrate_many`, and avoids deep cloning and redundant disk writes in `persist`.

- **Keep what a remembered value is made from.** A `Memo`, a signal or an effect created inside the closure of `remember` or `remember_keyed` now lives exactly as long as the remembered value. In the browser it was disposed the next time the screen was built, so an app that kept the handle stopped with a use-after-dispose error. In a native app it was never disposed, and an effect kept running after its screen was gone. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1830](https://github.com/leptoskit/leptoskit/pull/1830)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Fixes

#### Keep screens with hundreds of lists fast

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1579](https://github.com/leptoskit/leptoskit/pull/1579)

When many lists, conditions, or labels follow one signal, updating them now takes time in proportion to how many there are. Each of them used to look through all the others, so a press that changed a dashboard of 256 widgets took over a second, and then stopped the app because it ran out of its instruction budget. The same press now takes a sixth of the time, and one on 1,024 widgets a seventeenth.

`leptoskit_reactive::graph::SourceSet` keeps the sources of a custom subscriber, each once.

- **Optimize reactive hot paths and fix effect owner leak.** Eliminates redundant dependency clones on clean memo reads and dirty effect runs, reuses effect child owners in place to fix zombie owner accumulation, replaces per-write subscriber and store-trigger heap allocations with inline storage and a prefix trie, fixes false cycle panics when flushing more than 100 distinct effects, and switches guest slots to `leptoskit_reactive::sync::Mutex`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1478](https://github.com/leptoskit/leptoskit/pull/1478)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Features

#### Cut Wasm bundle size and runtime overhead across crates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1466](https://github.com/leptoskit/leptoskit/pull/1466)

Reduces Wasm binary size and runtime overhead across the LeptosKit stack:

- Removes `url` (`idna` / ICU tables) from `leptoskit_router` and `leptoskit_plugin_http` on `wasm32`, and removes `parking_lot` from `leptoskit_reactive` and `leptoskit_web` on `wasm32`.
- Gates `#[track_caller]`, `flight_recorder`, and arena tombstones in `leptoskit_reactive` behind the opt-in `diagnostics` feature, switches `SourceSite::file` to `Cow<'static, str>`, and avoids `Vec` allocations on `Store` field hits.
- Fixes `leptoskit_web` hydration SSR style duplication, latches `lift_splash_after_render`, gates `MemoryDom` out of `wasm32`, fixes `props_changed` / `bindings.text` / allocation-free hydration child walking, and outlines `Pattern::href` and high-fanout `Element` builders.
- Adds a release guest `Tailwind::from_guest_raw` fast path, drops workspace-wide `serde_json/float_roundtrip`, caches `leptoskit_skribble` rough drawings, inlines simple `leptoskit_l10n` plural rules, gates `leptoskit_agent_ui` prompt docs behind `reference`, and tightens `leptoskit_cli` release/guest profiles and `.ttf`/`.otf` precompression.

### Fixes

#### Opt-in host features and wasm32 parking_lot removal

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1465](https://github.com/leptoskit/leptoskit/pull/1465)

- **`leptoskit_bridge_ffi`**: Split the `app` feature into `app-core` plus opt-in `updates`, `codepush-http`, `dev-reload`, `rive`, `detailed-errors`, and `wat` features. Existing callers enabling `features = ["app"]` keep identical behavior, while slim native hosts can enable `app-core` (and combine it with `async-host` or `compiled`) without pulling in `leptoskit_codepush`, `ureq`/`rustls`, the native C++ Rive runtime, `wasmi/wat`, or `serde_path_to_error`. Disabled `lk_updates_*`, `lk_bundle_entry`, and `lk_dev_*` C ABI functions still export stubs returning clear diagnostics so Swift and Kotlin hosts link unchanged.
- **`leptoskit_wasm`**: Gate `serde_path_to_error` (`detailed-errors`) and `wasmi/wat` (`wat`) behind default features so callers using `default-features = false` can omit both in release hosts that only load binary `.wasm` guests.
- **`leptoskit_reactive` and `leptoskit_web`**: Scope `parking_lot` to non-single-threaded-`wasm32` targets and use a lightweight `std::sync::Mutex` wrapper on single-threaded `wasm32`, removing `parking_lot` and its transitive crates from single-threaded Wasm guest and browser builds.

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

- **Preserve custom local executors when mounting native guests.** `leptoskit_native::guest::mount` now installs the runtime's built-in local pool only when the guest has not already installed a custom thread-local executor, using the new `leptoskit_reactive::Executor::try_init_local_custom_executor`. Guests that install and poll their own local executor before mounting — such as the database and auth scaffolds' `tasks` pool — no longer lose query refetches, mutations, or sign-in tasks into the unpolled runtime pool. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1247](https://github.com/leptoskit/leptoskit/pull/1247)

#### Add `leptoskit_reactive` core and causal observability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1159](https://github.com/leptoskit/leptoskit/pull/1159)

Adds the new `leptoskit_reactive` crate as the foundation for decoupling `leptoskit` from upstream `reactive_graph`, `reactive_stores`, `hydration_context`, and `any_spawner`:

- Push-pull glitch-free reactive primitives (`RwSignal`, `ReadSignal`, `WriteSignal`, `ArcRwSignal`, `ArcTrigger`, `Trigger`, `Signal`, `Memo`, `ArcMemo`, `Effect`, `ImmediateEffect`, `RenderEffect`, `StoredValue`, `LocalStoredValue`) backed by `parking_lot::RwLock` so multi-threaded SSR contention never triggers false disposal panics.
- Stable-Rust callable syntax (`signal()`) with zero nightly compiler requirement.
- Field-level reactive stores (`ArcStore`, `Store`, `Subfield`, `PatchField`).
- Target-neutral async `Executor` and `ScopedFuture`, plus `SharedContext` / `MemorySharedContext` for SSR hydration.
- First-class causal observability: zero-cost-when-off `Observer` hooks and `GraphRecorder` (`why_ran` causal chains), automatic cycle and infinite-effect-loop detection, exact `file:line:col` use-after-dispose tombstones, and a bounded zero-PII production `FlightRecorder` with compact `SiteId` symbol maps.
- Zero `web-sys`, `js-sys`, or `wasm-bindgen` dependencies by default on `wasm32-unknown-unknown`.

#### Port reactive runtime and wire causal observability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1173](https://github.com/leptoskit/leptoskit/pull/1173)

Core UI, routing, hooks, plugin, and app crates now run on `leptoskit_reactive` instead of `reactive_graph`, `reactive_stores`, and `any_spawner`, removing `wasm-bindgen` imports completely from native Wasm guests (verified on `hooks_guest_probe`, `agent_ui_guest_probe`, `soundboard_example`, and `leptoskit` with `guest,devtools`).

Causal reactive graph snapshots and zero-PII flight-recorder breadcrumbs are now wired end to end:

- `leptoskit_log` panic reports include recent reactive flight-recorder breadcrumbs with exact `file:line:col` call sites and zero signal values.
- `leptoskit_apm` snapshots carry zero-PII `ReactiveEvidence` breadcrumbs.
- `leptoskit_devtools_protocol`, `leptoskit_plugin_devtools`, and `leptoskit_devtools` expose live reactive graph nodes, edges, causal execution triggers, dependency cycles, disposal records, use-after-dispose violations, and flight-recorder trails.
- `leptoskit mcp` adds `inspect_reactive_graph`, `why_rendered`, and `flight_recorder` tools and surfaces reactive cycles and use-after-dispose faults in `runtime_errors`.
- `leptoskit_reactive` adds `ArcField<T>`, `From<T>` / `From<&str>` conversions on `Signal<T>`, callable write syntax on `WriteSignal` / `ArcWriteSignal`, and a transitional `leptos-bridge` feature (enabled only for web/query builds, never for native guests).

#### Auto-init browser wasm executor in RPC client configure

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1318](https://github.com/leptoskit/leptoskit/pull/1318) · _Closed issues:_ [#666](https://github.com/leptoskit/leptoskit/issues/666)

- Add `Executor::try_init_wasm_bindgen()` in `leptoskit_reactive` so framework entrypoints can install the browser wasm executor without overwriting a caller's custom executor.
- Enable `leptoskit_reactive/wasm-bindgen` from `leptoskit_rpc`'s `web` feature and call `Executor::try_init_wasm_bindgen()` inside `LiveClient::new` / `live::install` so calling `leptoskit_rpc::client::configure` before `hydrate_body` or `hydrate_lazy` never panics in the browser.

### Fixes

#### Add `leptoskit_web` zero-Tachys DOM, SSR, and Axum runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1176](https://github.com/leptoskit/leptoskit/pull/1176)

Introduces `leptoskit_web` as the owned web runtime for `leptoskit`, with zero dependency on `leptos`, `tachys`, `leptos_meta`, `leptos_axum`, `reactive_graph`, `hydration_context`, or `any_spawner`:

- **DOM & Reconciliation (`dom`, `vdom`, `semantics`, `styles`):** Compiles `leptoskit_native::Element` directly to semantic HTML, ARIA attributes, `<label for>`, inline SVG drawings, and deterministic scoped Tailwind CSS with a keyed LIS reconciler, `Element::memo` subtree short-circuiting, controlled input restoration, and both a browser `web_sys` backend (`csr`/`hydrate`) and a host-testable `MemoryDom` driver.
- **Async SSR & Hydration (`ssr`, `suspense`, `html`):** Provides XSS-safe HTML/attribute/JSON script escaping, `ShellOptions` with CSP nonces, `MetaContext`, `SuspenseContext` + `ErrorBoundary`, `MemorySharedContext::wait_idle()` settling, and single-pass hydration with `FlightRecorder` mismatch breadcrumbs.
- **Islands & Code Splitting (`islands`, `split`):** Global island registry, `<lk-island>` SSR serialization, eager and lazy hydration, and fallible `SplitLoaderError` helpers.
- **Axum 0.8 Integration (`axum`):** Direct `ResponseOptions`, `RequestParts`, `redirect`, `render_app_async`, and `LeptoskitRoutes` without `leptos_axum`.

- **Shrink the reactive graph in browser clients.** Single-threaded Wasm builds keep the graph's state behind the standard library's locks instead of `parking_lot`'s, so a browser client no longer carries the parking machinery that only threads need. `format_for_panic` formats the ring buffer directly, without registering a site for each event, and the Leptos bridge keeps its subscribers in a sorted list instead of a hash map. Tracking a read and storing a new node no longer compile once per value type. Native builds still use `parking_lot`, and the panic trail's text is unchanged. On the public website, the initial load falls from 184.3 KiB to 179.7 KiB brotli-compressed, back under its 180 KiB budget. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1209](https://github.com/leptoskit/leptoskit/pull/1209)
