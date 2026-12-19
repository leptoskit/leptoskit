# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-19)

### Changed

- **No package-specific changes were recorded; `leptoskit_router` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Features

#### Cut Wasm bundle size and runtime overhead across crates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1466](https://github.com/leptoskit/leptoskit/pull/1466)

Reduces Wasm binary size and runtime overhead across the LeptosKit stack:

- Removes `url` (`idna` / ICU tables) from `leptoskit_router` and `leptoskit_plugin_http` on `wasm32`, and removes `parking_lot` from `leptoskit_reactive` and `leptoskit_web` on `wasm32`.
- Gates `#[track_caller]`, `flight_recorder`, and arena tombstones in `leptoskit_reactive` behind the opt-in `diagnostics` feature, switches `SourceSite::file` to `Cow<'static, str>`, and avoids `Vec` allocations on `Store` field hits.
- Fixes `leptoskit_web` hydration SSR style duplication, latches `lift_splash_after_render`, gates `MemoryDom` out of `wasm32`, fixes `props_changed` / `bindings.text` / allocation-free hydration child walking, and outlines `Pattern::href` and high-fanout `Element` builders.
- Adds a release guest `Tailwind::from_guest_raw` fast path, drops workspace-wide `serde_json/float_roundtrip`, caches `leptoskit_skribble` rough drawings, inlines simple `leptoskit_l10n` plural rules, gates `leptoskit_agent_ui` prompt docs behind `reference`, and tightens `leptoskit_cli` release/guest profiles and `.ttf`/`.otf` precompression.

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Breaking changes

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

### Features

#### Port reactive runtime and wire causal observability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1173](https://github.com/leptoskit/leptoskit/pull/1173)

Core UI, routing, hooks, plugin, and app crates now run on `leptoskit_reactive` instead of `reactive_graph`, `reactive_stores`, and `any_spawner`, removing `wasm-bindgen` imports completely from native Wasm guests (verified on `hooks_guest_probe`, `agent_ui_guest_probe`, `soundboard_example`, and `leptoskit` with `guest,devtools`).

Causal reactive graph snapshots and zero-PII flight-recorder breadcrumbs are now wired end to end:

- `leptoskit_log` panic reports include recent reactive flight-recorder breadcrumbs with exact `file:line:col` call sites and zero signal values.
- `leptoskit_apm` snapshots carry zero-PII `ReactiveEvidence` breadcrumbs.
- `leptoskit_devtools_protocol`, `leptoskit_plugin_devtools`, and `leptoskit_devtools` expose live reactive graph nodes, edges, causal execution triggers, dependency cycles, disposal records, use-after-dispose violations, and flight-recorder trails.
- `leptoskit mcp` adds `inspect_reactive_graph`, `why_rendered`, and `flight_recorder` tools and surfaces reactive cycles and use-after-dispose faults in `runtime_errors`.
- `leptoskit_reactive` adds `ArcField<T>`, `From<T>` / `From<&str>` conversions on `Signal<T>`, callable write syntax on `WriteSignal` / `ArcWriteSignal`, and a transitional `leptos-bridge` feature (enabled only for web/query builds, never for native guests).

#### Support #[lazy] and async pages in file routes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1322](https://github.com/leptoskit/leptoskit/pull/1322) · _Closed issues:_ [#771](https://github.com/leptoskit/leptoskit/issues/771)

- Add `leptoskit_router::__private::render_lazy` with instant noop-poll for already-loaded chunks, reactive completion updates, and stale-navigation cancellation.
- Recognise `#[lazy]`, `#[leptos::lazy]`, `#[wasm_split]`, and `async fn` on route `page`/`Page` exports in `leptoskit_router_codegen`, wiring optional `loading`/`Loading` fallbacks in `Render::render` and emitting `Route::is_lazy` and `Route::render_async` for SSR `wasm-split` chunk preloading.
- Report a clear diagnostic when a lazy/async page takes `route` or `navigation` by reference instead of by value.

### Fixes

- **Stack sheets and modals keep readable text in dark.** The stack navigator's sheet and modal layers set their text colour with their background (`text-slate-900`, `dark:text-slate-100`), so a screen they present no longer inherits the platform's default dark text on the dark layer. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1446](https://github.com/leptoskit/leptoskit/pull/1446)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### File-route navigators, deep links, and system Back

_Owner:_ Ifiok Jr. · _Introduced in:_ [bbc358b](https://github.com/leptoskit/leptoskit/commit/bbc358babf47a0c482e74527c7011408f620dfe8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Layouts can export `navigator()` returning a typed `Stack`, `Tabs`, or `Drawer`. Folder groups like `(tabs)/` stay URL-less; the navigator return value chooses the chrome. Tab and drawer roots are `impl Into<Route>`, not string names. Stacks can present matched routes as a sheet or modal above the previous screen, and optionally offer an edge hit target for Back.

`Navigation::open_url` / `open_url_with` turn incoming URLs into typed routes (custom schemes and `http(s)`). `apply_activations` drains a host deep-link queue into the router. `bind_system_back` and `leptoskit_system_back` let Android system Back pop router history when the host offers it. Generated Android activities call into that path before finishing.

[`examples/file_routes`](https://github.com/leptoskit/leptoskit/tree/main/examples/file_routes) shows Stack + Tabs + Drawer, deep links, and Back. True UIKit interactive-pop and AppKit history swipe still need host presentation; the guide names those gaps.

- **Your own tab bar and sheet surface.** `Tabs::bar` draws the tab bar with your own components instead of the built-in row of titles. It receives a `TabBar` with each tab and whether it is selected, and `TabBar::link` wraps whatever you draw in a link that switches tabs the same way the built-in bar does. `Stack::surface` draws the layer a modal or sheet route sits on, so it can use your app's paper and corners instead of plain white. Both keep the built-in test ids. `Tabs`, `Navigator`, and `IntoNavigator` now require `'static` route types, as `Router` already did. _Owner:_ Ifiok Jr. · _Introduced in:_ [f2e45e3](https://github.com/leptoskit/leptoskit/commit/f2e45e355aedd42747a69086a8925e37380fdb9c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Set the browser tab's title.** `leptoskit_router::set_title("Plans · Admin")` names what the person is looking at. On the web it sets the document's title, so the tab and the history entry follow the screen as the person moves around without a page load. A server-rendered page still writes its first title in its own `<title>`. Native windows keep the title they were opened with for now, and on a phone it does nothing. _Owner:_ Ifiok Jr. · _Introduced in:_ [edcb32f](https://github.com/leptoskit/leptoskit/commit/edcb32f5b4424abc33d17a784c8afb896ea06a14) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

### Fixes

- **Keep the file router's SSR module and Axum dependencies on native targets, so enabling all features in browser and Wasm guest builds does not pull in native networking.** _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **SSR apps now register every file route with `leptos_axum`, and the server render reads the request URL instead of always opening on Home.** _Owner:_ Ifiok Jr. · _Introduced in:_ [363c36e](https://github.com/leptoskit/leptoskit/commit/363c36ed87c461f093d2a4c53a090ef8606f9228) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_router: typed file routes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_router` is the runtime behind leptoskit file routes: each file in `src/routes/` becomes a variant of one generated `Route` enum, so URLs are parsed into typed values and links are written from them, and the two cannot drift apart.

`leptoskit dev`, `leptoskit build`, and `leptoskit routes` generate the enum; the app then holds a `Router` to read the current route, `navigate`, `replace`, go `back`, and build links that render as real `<a href>` links on the web. Each page renders inside the layouts of the folders above it. Natively the history lives in memory; the `web` feature keeps the browser's address bar and back button in step. Routes match from most to least specific, and parameter structs use `#[derive(Route)]`.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
