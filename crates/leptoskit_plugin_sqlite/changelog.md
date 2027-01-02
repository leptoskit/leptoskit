# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Fixes

#### A compressed offline cache and a sturdier outbox

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1884](https://github.com/leptoskit/leptoskit/pull/1884)

Adds compressed offline read caching, durable vs. evictable filesystem roots, WAL-mode SQLite, multi-observer native network hints, and hardened offline RPC outbox replay:

- **`leptoskit_query`**: Adds `QueryClient::persist_with`, `CacheStorage` / `MemoryCacheStorage`, `PersistOptions`, `PersistHandle`, `encode_snapshot` / `decode_snapshot` (LKW v1 + Auto-LZ4), `dehydrate_persistable`, `hydrate_with_gc_time`, and `OnlineManager::{set_metered, is_metered}` with 1 s settle debouncing, startup echo suppression, blur flush, and oldest-first LRU byte eviction.
- **`leptoskit_plugin_filesystem`**: Adds `StorageRoot::{Data, Cache}` and root-aware bridge methods (`MethodId(7..=13)`) with independent quotas and OPFS cache isolation while keeping legacy `MethodId(0..=6)` on `Data`.
- **`leptoskit_plugin_sqlite`**: Enables SQLite `WAL` journal mode with `synchronous=NORMAL` and a 4 MiB `journal_size_limit` while preserving page quotas and symlink-escape checks.
- **`leptoskit_plugin_network`**: Adds `Snapshot::{is_online_hint, is_metered}`, Windows runtime metadata, shared guest single-flight fan-out (`SharedSource`) preventing Apple/Android `Error::Busy` collisions, and `observe_changes` / `guest::subscribe_default` with desktop polling fallback.
- **`leptoskit_rpc`**: Fixes expired-token `AuthStatus { refused: true }` wiping queued mutations before `Credentials::refused()` can renew them, replaces `DefaultHasher` identity stamps with deterministic 64-bit FNV-1a, migrates the native guest outbox to compressed LKW v1 under `StorageRoot::Data` (`rpc/offline_queue.lkw`), adds bounded eviction (`MAX_OFFLINE_QUEUE_CALLS` / `MAX_OFFLINE_QUEUE_BYTES`), causal `seen_state` / `OfflinePrecondition` checks, `flush_offline_queue()`, and bridges native `leptoskit_plugin_network` updates into `OnlineManager`.

#### HTTP/2, AsyncHost deadlock fix, and native host hot paths

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1896](https://github.com/leptoskit/leptoskit/pull/1896)

Eliminates native HTTP/1.1 connection stalls, AsyncHost reply-semaphore deadlocks behind idle WebSockets, quadratic filesystem writes, SQLite transaction overhead, and redundant host/bridge allocations:

- **`leptoskit_plugin_http`**: Enables `reqwest` `http2` multiplexing, advertises `Accept-Encoding: br, gzip, deflate`, caps and preallocates body buffers from `Content-Length`, preallocates bridge frame encoders, and yields cooperatively during large compressed chunk decoding.
- **`leptoskit_plugin_websocket`**: Shares a single `OnceLock<Arc<rustls::ClientConfig>>` across TLS connections, replaces `.write_buffer_size(0)` with a bounded 64 KiB write buffer, removes double-copying in `protocol::send`, preallocates frame encoders, and avoids per-tick `CancellationToken` allocations.
- **`leptoskit_plugin_filesystem`**: Caches per-root usage `(bytes, entries)` so writes and `mkdir` avoid `O(N)` full-directory walks unless a quota check triggers a rescan, skips `fsync` on evictable `StorageRoot::Cache`, removes double-stating in `read_in`, and fixes `encode_guest_write` buffer preallocation.
- **`leptoskit_plugin_sqlite`**: Raises `STEPS_PER_CHECK` from `100` to `1_000` (preserving the 1M-step limit), expands `prepare_cached` capacity to `128`, runs standalone `execute()` directly without unprepared `BEGIN IMMEDIATE`/`COMMIT` while preserving `ON CONFLICT FAIL` rollback semantics, and preallocates query/transaction encoders.
- **`leptoskit_bridge_ffi` and `leptoskit_wasm`**: Replaces pessimistic `2 * reply_limit` upfront semaphore reservations in `AsyncHost` with 1-byte headroom + exact completed-reply accounting (preventing idle WebSockets from deadlocking HTTP), batches consecutive `Complete`/`CompleteWorker` wakeups in `guest.rs`, eliminates full `NativeProps` deep-cloning in `binary::encode_rest`, and skips full-tree `resync_map()` walks on `Hover`.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_sqlite` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_sqlite` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_plugin_sqlite` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Changed

#### No package-specific changes were recorded; `leptoskit_plugin_sqlite` was updated to 0.4.0 as part of group `release`.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_plugin_sqlite: private SQLite

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_plugin_sqlite` is the leptoskit plugin for bounded, application-private SQLite databases with typed bindings and the same bundled engine on every native platform.

Add `leptoskit_plugin_sqlite` as a direct dependency and select the `sqlite` plugin in `native.plugins`; the generated host discovers it from Cargo metadata, so registration is automatic. Guests enable the `guest` feature and reuse `guest::Sqlite` for parameterized writes, read-only queries, and atomic transaction batches. The database runs in Rust on the host's worker, so iOS, Android, and macOS behave the same; Windows and Linux hosts that register plugins themselves get the same engine, and the browser has no SQLite backend. Guests cannot choose file paths, attach databases, or run pragmas, and each database is capped at 64 MiB by default, with limits on statement, result, and transaction sizes.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
