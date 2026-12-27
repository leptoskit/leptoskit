# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_query` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Show a refused query's answer at once

_Owner:_ Ifiok Jr. · _Introduced in:_ [f85d8c8](https://github.com/leptoskit/leptoskit/commit/f85d8c84dd11e754c15f291ab6b51a66a1f4feb7)

A query that your own server answers with an error, such as "not found" or "you may not see this", now shows it straight away, as the guide says. The browser used to ask three more times over seven seconds first, with the page still loading. A lost connection is still tried again, and so is a gateway's error page.

`QueryScope::with_final_errors` does the same for your own scopes: name the errors that asking again won't change. `Retry::decide` still has the last word where you use it.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_query` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Breaking changes

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

### Features

#### Switch toolchain to stable Rust and drop `nightly` features

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1163](https://github.com/leptoskit/leptoskit/pull/1163)

Removes the nightly Rust compiler requirement across the workspace, scaffolds, CI, and formatting:

- Pins `rust-toolchain.toml`, generated app scaffolds, Dockerfiles, and CI workflows to stable Rust `1.98.0` (retaining MSRV `1.95.0` due to `wasm_split_cli_support`'s `if let` match guards and `Atomic*::try_update`).
- Removes unstable-only `rustfmt.toml` options and defaults `[format] rustfmt_toolchain` to `"stable"`.
- Removes the `nightly` Cargo feature from `leptoskit`, `leptoskit_query`, and `leptoskit_rpc`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### A fallible wait for hosts without a timer

_Owner:_ Ifiok Jr. · _Introduced in:_ [1bd0618](https://github.com/leptoskit/leptoskit/commit/1bd0618c284e4dff885524d3d6a23db9cfc668f8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_query::try_sleep` reports `SleepError::Unavailable` or `SleepError::Rejected` instead of pretending a wait elapsed. Generated sign-in screens use it for a rate-limit countdown, so on a host with no usable timer the button becomes a manual retry, the server's "try again in …" message stays visible, and the screen never claims time that did not pass. The server remains the authority on when the window opens.

This is the compatibility surface for the native guest timer work. When that timer lands, its host-backed `try_sleep` implementation replaces the fallback here without changing the screen's behavior.

#### Screen state and queries survive a rebuild

_Owner:_ Ifiok Jr. · _Introduced in:_ [c7a85ef](https://github.com/leptoskit/leptoskit/commit/c7a85ef05c4a1a510f6136b444ad4a0c2ef1af5e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

leptoskit builds a screen again whenever a signal it read changes. Two things broke under that: a `RwSignal::new(..)` inside a screen ran again with every rebuild, so a chosen filter or a typed field reset as soon as the screen redrew, and a `use_query` in a screen refetched in a loop, because the rebuild its data caused mounted the query again while the data already counted as stale.

- `leptoskit_native`: `remember(|| initial)` returns the same `RwSignal` on every build of the screen, told apart by its place in the source and by order. `remember_keyed(&key, || initial)` names the value by a key instead, for rows that move. A value is released once a whole build no longer reaches it, such as after navigating to another route. `guest::mount` keeps the values for native apps. In the browser, `web::screen(move || ..)` replaces `move || web::render(..)` and does the same. `ScreenState` is the store underneath, for hosts of their own. Both functions are in `leptoskit::prelude`, and the module is `leptoskit::remember`.
- `leptoskit_query`: a query mounted within two seconds of this client's last fetch of it takes that fetch's data or error instead of fetching again, like SWR's deduping interval. The window covers `RefetchOn::Always` and `retry_on_mount`, and not invalidation, `refetch()`, focus, reconnect, or intervals. Data from `set_query_data`, initial data, or hydration doesn't count as a fetch. Set it with `with_mount_dedupe` on `QueryDefaults`, `QueryOptions`, or `QueryObserverOptions`; `Duration::ZERO` gives TanStack's behaviour. `QueryOptions`, `QueryDefaults`, and `ResolvedQueryOptions` gain a `mount_dedupe` field, so code that builds them with struct literals needs it too.

An app with its own keyed store and a long stale time to work around this can switch to `remember` and drop both.

#### Server-rendered queries hydrate without a mismatch

_Owner:_ Ifiok Jr. · _Introduced in:_ [c451911](https://github.com/leptoskit/leptoskit/commit/c451911f920e3f81df7154ede1e9cc0bff52ff10) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A page that rendered a query on the server now hydrates as the same page in the browser. Before, only a query's data was carried, so a query that failed on the server started from "loading" in the browser, leptos reported a hydration mismatch, and the page stopped updating.

- `QueryScope::with_ssr_errors` (and `with_error_codec`) streams a server render's error alongside the data, so the browser shows the same error first. RPC queries and paginated queries opt in, and `FnError` is now `Serialize` and `Deserialize`.
- A query seeded from the server doesn't fetch while the page hydrates. Its mount refetch — stale data in the background, or a retry after an error — starts once hydration has finished, so the first render matches the server's HTML.
- On the server, reading a query that is still loading inside `<Suspense>` holds the boundary until it settles, as a leptos resource does, so the server renders the outcome it streams.
- Streamed payloads escape `<`, `>`, `&`, and U+2028/U+2029, so data and errors can't close the `<script>` they're embedded in.

Apps using `render = "ssr"` should read queries inside `<Suspense>`; outside a boundary the server renders whatever the query holds at that moment.

New apps put their web adapter inside that boundary, including the database and sign-in scaffolds. Existing portable apps should wrap the closure that calls `leptoskit::web::render` in the same way.

Generated browser entrypoints configure the RPC and auth clients inside the mount callback, after leptos has set up its executor and owner, so the live socket starts on the first page load. A query observer reads `enabled` without subscribing while it binds or runs its refetch interval, so an `enabled` closure that reads another query no longer logs a reactive-tracking warning on every page.

### Fixes

#### Wait on concurrent query writes during SSR

_Owner:_ Ifiok Jr. · _Introduced in:_ [4283337](https://github.com/leptoskit/leptoskit/commit/4283337ce41df347f34d3d67697c8069b34eb336)

Reading a query, mutation, or manager state on one worker thread while another thread writes to it no longer panics with a misleading "already been disposed" error. `reactive_graph`'s `ArcRwSignal` acquires its inner `RwLock` with a non-blocking `try_read` that maps `WouldBlock` to `None`, causing `.get()` and `.with()` to fail when an SSR render overlapped a spawned fetch settling on another Tokio worker.

`leptoskit_query` now stores its internal reactive fields behind a `parking_lot::RwLock` paired with an `ArcTrigger`, so reads wait briefly for concurrent writes, replaced values are dropped outside the lock, and fine-grained Leptos tracking is preserved.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_query: async state in the TanStack style

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_query` is TanStack Query for leptos: screens that load data get caching, deduplication, retries, background refetching, infinite queries, and optimistic mutations, all exposed as fine-grained signals so a view re-renders only when the value it reads changes.

Declare a `QueryScope` or `MutationScope` and read it with `use_query` or `use_mutation`. Queries refetch on focus and reconnect, pause offline, stay in sync across browser tabs or native windows through `QueryClient::broadcast`, and can be fetched during server rendering with `with_ssr`. The default `browser` feature wires up the browser's timers and events; native guests enable `guest` instead, and the `db` feature refetches the queries a `leptoskit_db` live change touches. `leptoskit_rpc` builds its client calls on it.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
