# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_deploy_console` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Fixes

- **Show the minute under way on the Health page.** In the first second of every minute, the admin's Health page and the deployment console left out the minute that had just begun, so an app with no older measurements showed none. `Service::last_hour` gives the hour up to a moment with that minute, and the analytics API's default range now holds it too. A range you ask for yourself still ends before its `to`. _Owner:_ Ifiok Jr. · _Introduced in:_ [f847ae0](https://github.com/leptoskit/leptoskit/commit/f847ae033836d3400cb1b90756805479c4e98da8)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_deploy_console` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

### Fixes

#### Port reactive runtime and wire causal observability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1173](https://github.com/leptoskit/leptoskit/pull/1173)

Core UI, routing, hooks, plugin, and app crates now run on `leptoskit_reactive` instead of `reactive_graph`, `reactive_stores`, and `any_spawner`, removing `wasm-bindgen` imports completely from native Wasm guests (verified on `hooks_guest_probe`, `agent_ui_guest_probe`, `soundboard_example`, and `leptoskit` with `guest,devtools`).

Causal reactive graph snapshots and zero-PII flight-recorder breadcrumbs are now wired end to end:

- `leptoskit_log` panic reports include recent reactive flight-recorder breadcrumbs with exact `file:line:col` call sites and zero signal values.
- `leptoskit_apm` snapshots carry zero-PII `ReactiveEvidence` breadcrumbs.
- `leptoskit_devtools_protocol`, `leptoskit_plugin_devtools`, and `leptoskit_devtools` expose live reactive graph nodes, edges, causal execution triggers, dependency cycles, disposal records, use-after-dispose violations, and flight-recorder trails.
- `leptoskit mcp` adds `inspect_reactive_graph`, `why_rendered`, and `flight_recorder` tools and surfaces reactive cycles and use-after-dispose faults in `runtime_errors`.
- `leptoskit_reactive` adds `ArcField<T>`, `From<T>` / `From<&str>` conversions on `Signal<T>`, callable write syntax on `WriteSignal` / `ArcWriteSignal`, and a transitional `leptos-bridge` feature (enabled only for web/query builds, never for native guests).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### `Store::schema_fingerprint()` and generation integrity

_Owner:_ Ifiok Jr. · _Introduced in:_ [19fc493](https://github.com/leptoskit/leptoskit/commit/19fc493af2a2b28674f7c64e676c96f7080601fe) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_deploy_console::control::Store` now exposes `Store::schema_fingerprint()`: a pure, non-I/O digest of the management migrations this build applies (version and SQL, length-framed), computed from the migration list itself so there is no second list to keep in step. Anyone holding a published state contract can now refuse schema drift _before_ `Store::open` runs — `Store::open` still verifies the journal and auto-applies new migrations, so before this API a caller had no way to detect a new migration ahead of the open that would apply it.

The public demo runtime (an unreleased example) uses it for exactly that: its generation fingerprint now covers the deploy console's migrations alongside the analytics migrations and the linked SQLite schema, a published marker's seed count is treated as a historical receipt rather than a live invariant, corrupt markers fail closed instead of triggering a rebuild, retention keeps recent published generations across formats as rollback state, and publication is preceded by an explicit fsync barrier over the databases, their WALs, and the directory entries up to the volume root.

#### Host the deployment service without `lk`'s library

_Owner:_ Ifiok Jr. · _Introduced in:_ [69fa363](https://github.com/leptoskit/leptoskit/commit/69fa3630f7e712bf92d0bfb4dbbe876ed087a80a)

`leptoskit_deploy_console` has a new `host` feature with what `lk console serve` uses to host the service: `host::CommandRunner`, the worker that carries out each operation by running `lk` in the repository, plus `host::data_directory`, `host::directory_lock` and `host::open_service`. An app that embeds the service, and the admin's own binary, no longer need `leptoskit_cli` as a library to run the same worker:

```toml
leptoskit_deploy_console = { version = "0.4", features = ["host"] }
```

`leptoskit_cli::console::CommandRunner` still re-exports it. The `leptoskit_cli::console::runner` module is gone; use the re-export or the new path.

### Fixes

- **Start a fresh demo generation for the updated schema.** The demo now starts in `gen/<day>.f4` with the linked Cloud invitation and metering tables. A same-day format-3 generation keeps its original marker and databases for rollback. The format-4 demo starts with fresh visitor state. _Owner:_ Ifiok Jr. · _Introduced in:_ [d642408](https://github.com/leptoskit/leptoskit/commit/d6424088b00701637a131e5f0312683a60d3ed47)
- **Gate Unix-only host imports for Windows builds.** Mark `anyhow::ensure` and the Unix-only `directory_lock` test import in `leptoskit_deploy_console::host` with `#[cfg(unix)]` so Windows builds and Clippy runs compile without unused-import warnings. _Owner:_ Ifiok Jr. · _Introduced in:_ [72240a0](https://github.com/leptoskit/leptoskit/commit/72240a01a2c204eca1e4da4d38270f7299afdc4c)

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_deploy_console: self-hosted deployments

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #513](https://github.com/leptoskit/leptoskit/pull/513)

`leptoskit_deploy_console` is the optional service behind `lk console`: one process that hosts the deployment dashboard, a durable operation queue, a scoped API for agents, and analytics history, backed by SQLite.

Run `lk console serve` on a trusted worker with Docker, OpenTofu, Kamal 2, Git, and SSH, then `lk console connect` from the app's checkout, and `lk infra plan`, `lk infra apply`, and `lk deploy` run through it. It reuses the CLI's OpenTofu and release engine, binds each apply to a reviewed plan, and keeps interrupted operations for explicit reconciliation. The `server` feature enables the service; the dashboard is a leptoskit component tree rendered on the server. It serves one owner's repositories and is not a multi-tenant executor.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
