# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### A compressed offline cache and a sturdier outbox

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1884](https://github.com/leptoskit/leptoskit/pull/1884)

Adds compressed offline read caching, durable vs. evictable filesystem roots, WAL-mode SQLite, multi-observer native network hints, and hardened offline RPC outbox replay:

- **`leptoskit_query`**: Adds `QueryClient::persist_with`, `CacheStorage` / `MemoryCacheStorage`, `PersistOptions`, `PersistHandle`, `encode_snapshot` / `decode_snapshot` (LKW v1 + Auto-LZ4), `dehydrate_persistable`, `hydrate_with_gc_time`, and `OnlineManager::{set_metered, is_metered}` with 1 s settle debouncing, startup echo suppression, blur flush, and oldest-first LRU byte eviction.
- **`leptoskit_plugin_filesystem`**: Adds `StorageRoot::{Data, Cache}` and root-aware bridge methods (`MethodId(7..=13)`) with independent quotas and OPFS cache isolation while keeping legacy `MethodId(0..=6)` on `Data`.
- **`leptoskit_plugin_sqlite`**: Enables SQLite `WAL` journal mode with `synchronous=NORMAL` and a 4 MiB `journal_size_limit` while preserving page quotas and symlink-escape checks.
- **`leptoskit_plugin_network`**: Adds `Snapshot::{is_online_hint, is_metered}`, Windows runtime metadata, shared guest single-flight fan-out (`SharedSource`) preventing Apple/Android `Error::Busy` collisions, and `observe_changes` / `guest::subscribe_default` with desktop polling fallback.
- **`leptoskit_rpc`**: Fixes expired-token `AuthStatus { refused: true }` wiping queued mutations before `Credentials::refused()` can renew them, replaces `DefaultHasher` identity stamps with deterministic 64-bit FNV-1a, migrates the native guest outbox to compressed LKW v1 under `StorageRoot::Data` (`rpc/offline_queue.lkw`), adds bounded eviction (`MAX_OFFLINE_QUEUE_CALLS` / `MAX_OFFLINE_QUEUE_BYTES`), causal `seen_state` / `OfflinePrecondition` checks, `flush_offline_queue()`, and bridges native `leptoskit_plugin_network` updates into `OnlineManager`.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_network` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_network` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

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

#### Every transport a connection uses

_Owner:_ Ifiok Jr. · _Introduced in:_ [321cb35](https://github.com/leptoskit/leptoskit/commit/321cb35d85f533cd2ba488d0f70787fb070bdacf) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A network reading now lists every transport the active connection uses, as Flutter's `connectivity_plus` does, instead of naming only one. `Snapshot::transports` is a `Transports` set of `Transport` values — Wi-Fi, cellular, ethernet, Bluetooth, VPN, satellite, and other — so an Android app on a VPN over Wi-Fi sees both, and an app on satellite data sees satellite alongside cellular. `Snapshot::connection` still names the primary one, and the set always contains it.

Android reports every transport `NetworkCapabilities` lists, including Wi-Fi Aware as Wi-Fi and satellite on Android 15 and later. iOS and macOS report Wi-Fi, cellular, ethernet, and other from `NWPath`, plus satellite when the path is ultra-constrained (iOS and macOS 26 and later); they have no VPN or Bluetooth interface type, so a VPN tunnel shows as other. The browser maps `NetworkInformation.type`, and desktop Rust still infers no transport.

The wire snapshot grows from 32 to 36 bytes, and every side refuses transport bits it does not define. Rebuild the native app together with the guest; a guest built with this release can't read an older shell's snapshots, and the reverse.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_plugin_network: network state

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_plugin_network` is the leptoskit plugin for network state and demand-driven change observation.

Add `leptoskit_plugin_network` as a direct dependency and select the `network` plugin in `native.plugins`; the generated host discovers it from Cargo metadata, so registration is automatic. Guests enable the `guest` feature and reuse `guest::Network` rather than resolving the plugin on every call. Apple uses `NWPathMonitor`, Android uses `ConnectivityManager`, desktop reports interface state, and the browser uses `navigator.onLine` plus `NetworkInformation`; an active connection never claims a server is reachable.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
