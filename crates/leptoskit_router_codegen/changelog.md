# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_router_codegen` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Fixes

#### Each page keeps its own remembered state

_Owner:_ Ifiok Jr. · _Introduced in:_ [48707d0](https://github.com/leptoskit/leptoskit/commit/48707d0bf5b96f1d29ef8eadd37487f33189eb87)

A component that calls `remember` and is used on two pages carried its value from one page to the next: text typed into a search box on one page showed up in the box on another, and an open menu stayed open. Generated routes now keep a value for each page, and a layout keeps its own as before. Run `leptoskit routes` once to update `routes.rs`.

An app that writes its `Render` by hand can wrap each page in the new `remember::within`.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_router_codegen` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Emit html_shell and render_html for top-level +html.rs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1319](https://github.com/leptoskit/leptoskit/pull/1319) · _Closed issues:_ [#764](https://github.com/leptoskit/leptoskit/issues/764)

- Validate `+html.rs` props (`children`, `route`, `navigation`) during route-table construction instead of ignoring the export after validation.
- Emit `html_shell(&Navigation, Element) -> Element` and `render_html(&Navigation) -> Element` in generated `routes.rs` whenever a top-level `+html.rs` is present so SSR entrypoints wrap routed views in the document shell.

#### Support #[lazy] and async pages in file routes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1322](https://github.com/leptoskit/leptoskit/pull/1322) · _Closed issues:_ [#771](https://github.com/leptoskit/leptoskit/issues/771)

- Add `leptoskit_router::__private::render_lazy` with instant noop-poll for already-loaded chunks, reactive completion updates, and stale-navigation cancellation.
- Recognise `#[lazy]`, `#[leptos::lazy]`, `#[wasm_split]`, and `async fn` on route `page`/`Page` exports in `leptoskit_router_codegen`, wiring optional `loading`/`Loading` fallbacks in `Render::render` and emitting `Route::is_lazy` and `Route::render_async` for SSR `wasm-split` chunk preloading.
- Report a clear diagnostic when a lazy/async page takes `route` or `navigation` by reference instead of by value.

### Fixes

- **Long route tables pass clippy's line limit.** The generated `Route::render` has one match arm for each route, so an app with a few dozen routes went past `clippy::too_many_lines` and needed the lint allowed for the whole crate. The generated function now allows it on its own, with the reason. Run `lk routes` again to pick it up. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1330](https://github.com/leptoskit/leptoskit/pull/1330)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### File-route navigators, deep links, and system Back

_Owner:_ Ifiok Jr. · _Introduced in:_ [bbc358b](https://github.com/leptoskit/leptoskit/commit/bbc358babf47a0c482e74527c7011408f620dfe8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Layouts can export `navigator()` returning a typed `Stack`, `Tabs`, or `Drawer`. Folder groups like `(tabs)/` stay URL-less; the navigator return value chooses the chrome. Tab and drawer roots are `impl Into<Route>`, not string names. Stacks can present matched routes as a sheet or modal above the previous screen, and optionally offer an edge hit target for Back.

`Navigation::open_url` / `open_url_with` turn incoming URLs into typed routes (custom schemes and `http(s)`). `apply_activations` drains a host deep-link queue into the router. `bind_system_back` and `leptoskit_system_back` let Android system Back pop router history when the host offers it. Generated Android activities call into that path before finishing.

[`examples/file_routes`](https://github.com/leptoskit/leptoskit/tree/main/examples/file_routes) shows Stack + Tabs + Drawer, deep links, and Back. True UIKit interactive-pop and AppKit history swipe still need host presentation; the guide names those gaps.

### Fixes

- **Generated routes also compile in private client modules.** The generated `axum_route_list()` helper is optional in client-rendered apps. An unused helper inside a private routes module no longer fails a warnings-denied build. Its documentation names the Axum method without requiring the app to depend directly on `leptos_axum`, so client-only documentation builds work too. SSR hosts can still call the same helper. _Owner:_ Ifiok Jr. · _Introduced in:_ [011854e](https://github.com/leptoskit/leptoskit/commit/011854e681643ab8ea28bac74329ef95c0ba5429) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Generate SSR paths without redundant conversions.** Generated `axum_route_list` entries now use the `String` that `Pattern::axum_path` returns directly. The redundant conversion made generated SSR routes fail clippy when warnings were denied. _Owner:_ Ifiok Jr. · _Introduced in:_ [b4efffc](https://github.com/leptoskit/leptoskit/commit/b4efffc4eb47c86b523454bfc2508c0fcd97a1e1) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Native scenes load models on the first launch

_Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Android, iOS and macOS install the scene asset reader before starting the guest. Models queued before the first native scene view exists now load from the app bundle on a cold launch.

Generated Axum route lists also return their owned paths directly, keeping generated apps free of redundant conversion warnings.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_router_codegen: the routes generator

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_router_codegen` reads a leptoskit `src/routes/` directory and writes its typed `routes.rs`.

The `leptoskit routes` command and the CLI's build pipeline use it; apps never depend on it. It reports every problem with its file and line, and never overwrites a file leptoskit did not write.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
