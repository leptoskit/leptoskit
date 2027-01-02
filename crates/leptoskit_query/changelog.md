# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Live connections that survive flaky networks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1879](https://github.com/leptoskit/leptoskit/pull/1879)

Live clients now survive flaky networks, sleep/wake transitions, and rolling server restarts without hot reconnect loops or stale caches:

- Reconnects use equal-jitter exponential backoff (`250 ms` to `30 s`) guarded by a 30-second connection stability window, honor server `reconnect.after_ms` drain hints without penalizing backoff, pause cleanly when `OnlineManager` reports offline, and wake immediately when network or window focus returns.
- Half-open and silent sockets are detected via idle-only client `ping` heartbeats (zero pings while traffic flows), proactive unanswered-request probes after 1 second, and wake/resume replacement racing (`LiveClient::probe()`, focus return, or online recovery) that races a fresh socket beside a silent one after 150 ms while keeping healthy sockets intact.
- `ServerFrame::Welcome` and `Resume` now carry a server `epoch` (`Live::log_epoch`), forcing a full resync whenever the server restarts or swaps to a restored database with a different change log.
- Multiple `use_live` hooks watching the same query and arguments now share one server subscription and one in-place patched shadow value, avoid redundant HTTP fetches on cold opens when the live socket is open, and surface subscription errors onto the query handle via `QueryClient::set_query_error`.
- Browser SSE fallback now batches outbound client frames into bounded JSON array requests on `POST /live/frames`.

#### A compressed offline cache and a sturdier outbox

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1884](https://github.com/leptoskit/leptoskit/pull/1884)

Adds compressed offline read caching, durable vs. evictable filesystem roots, WAL-mode SQLite, multi-observer native network hints, and hardened offline RPC outbox replay:

- **`leptoskit_query`**: Adds `QueryClient::persist_with`, `CacheStorage` / `MemoryCacheStorage`, `PersistOptions`, `PersistHandle`, `encode_snapshot` / `decode_snapshot` (LKW v1 + Auto-LZ4), `dehydrate_persistable`, `hydrate_with_gc_time`, and `OnlineManager::{set_metered, is_metered}` with 1 s settle debouncing, startup echo suppression, blur flush, and oldest-first LRU byte eviction.
- **`leptoskit_plugin_filesystem`**: Adds `StorageRoot::{Data, Cache}` and root-aware bridge methods (`MethodId(7..=13)`) with independent quotas and OPFS cache isolation while keeping legacy `MethodId(0..=6)` on `Data`.
- **`leptoskit_plugin_sqlite`**: Enables SQLite `WAL` journal mode with `synchronous=NORMAL` and a 4 MiB `journal_size_limit` while preserving page quotas and symlink-escape checks.
- **`leptoskit_plugin_network`**: Adds `Snapshot::{is_online_hint, is_metered}`, Windows runtime metadata, shared guest single-flight fan-out (`SharedSource`) preventing Apple/Android `Error::Busy` collisions, and `observe_changes` / `guest::subscribe_default` with desktop polling fallback.
- **`leptoskit_rpc`**: Fixes expired-token `AuthStatus { refused: true }` wiping queued mutations before `Credentials::refused()` can renew them, replaces `DefaultHasher` identity stamps with deterministic 64-bit FNV-1a, migrates the native guest outbox to compressed LKW v1 under `StorageRoot::Data` (`rpc/offline_queue.lkw`), adds bounded eviction (`MAX_OFFLINE_QUEUE_CALLS` / `MAX_OFFLINE_QUEUE_BYTES`), causal `seen_state` / `OfflinePrecondition` checks, `flush_offline_queue()`, and bridges native `leptoskit_plugin_network` updates into `OnlineManager`.

### Fixes

- **Ask once when invalidated data can't be read again.** A screen that shows a query's data or error is built again by each answer. When its data had been invalidated and the refetch failed, for example because the server was down or refused it, every rebuild fetched again, and the screen kept asking for as long as it stayed open. The two seconds in which a new mount reuses the last fetch now count from a failed refetch, too, if it began after the invalidation and asked for all of the data. Invalidating the query again still fetches at once. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1780](https://github.com/leptoskit/leptoskit/pull/1780)
- **Add fast PR performance benchmarks and regression reports.** Add deterministic `verify_bench` (`leptoskit_axum`) and `reactive_query_bench` (`leptoskit_query`) benchmark runners to lock in verification audit/crypto/receipt latency, reactive graph speed, and wire/cache byte budgets on every pull request. Optimize `.github/workflows/performance.yml` with zero-checkout PR classification, shallow base worktrees, shared single-compile Cargo target directories, `main` cache warming, and two-phase progressive sticky PR reporting that surfaces advisory performance and bandwidth regressions unmistakably while preserving mergeability. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1899](https://github.com/leptoskit/leptoskit/pull/1899)

#### Zero-clone query predicates and glitch-free reactive fan-out

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1895](https://github.com/leptoskit/leptoskit/pull/1895)

Eliminates deep payload clones during query status checks, fixes mid-fan-out reactive glitches, reuses steady-state effect edges, and removes quadratic cache and hydration scans:

- **`leptoskit_reactive`**: Brackets subscriber fan-out in RAII `BatchGuard` with `mark_dirty_from_memo` so diamond `RenderEffect`s run once without stale-memo glitches, reuses unchanged upstream edges in `EffectInner` with unwind-safe cleanup, batches `Owner::cleanup_at` arena disposal under a single write lock, and promotes `TriggerBatch` dedup past 16 entries from linear scan to indexed `HashSet`.
- **`leptoskit_query`**: Eliminates `T`/`E` clones in `Observer::{status, is_pending, is_loading, is_success, is_error, is_placeholder_data}` and `QueryHandle::{select, select_memo}`, reads `Observer::current` once in `get()`, batches signal transitions in `begin_fetch`/`write_data`/`set_error`/`reset`, honors `data_eq` in `write_data`, adds `O(1)` bucket lookups in `CacheInner::find_all`, replaces `O(M^2)` hydration eviction with a `BTreeSet` expiry index + bulk `hydrate_many`, and avoids deep cloning and redundant disk writes in `persist`.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

#### Show a refused query's answer at once

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1565](https://github.com/leptoskit/leptoskit/pull/1565)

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
