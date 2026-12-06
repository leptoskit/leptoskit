# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-05)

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
