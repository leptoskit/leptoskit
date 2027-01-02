# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Smaller and faster live updates over WebSockets

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1883](https://github.com/leptoskit/leptoskit/pull/1883)

Low-latency live queries and streams now minimize wire bytes and reactive churn across browser, native guest, and generated SDK clients:

- **`leptoskit_wire`**: Bounded `SchemaCache` with LRU eviction (`DEFAULT_SCHEMA_CACHE_ENTRIES = 512`, `SchemaCache::with_max_entries`, `clear`) so long-lived dynamic connections cannot grow schema memory unboundedly.
- **`leptoskit_plugin_websocket`**: Added optional `MethodId(4)` (`GuestConnection::protocol`) exposing the negotiated `Sec-WebSocket-Protocol` to native Wasm guests with graceful fallback on older hosts.
- **`leptoskit_rpc`**:
  - Wired `leptoskit.live.v1.wire` (`LKW v1` binary columnar wire + Auto-LZ4) onto `/live` WebSockets ahead of `leptoskit.live.v1.json` in `server/transport/socket.rs`, browser/guest clients, and `testing::LiveClients::new_wire`.
  - Added bounded WebSocket frame chunking (`LKC\x01` binary and `\x1e` text) with `FrameReassembler` emitting synthetic liveness ticks per chunk so large transfers over slow links never trip heartbeat deadlines.
  - Added sparse in-place `RowPatch` (`set`/`unset`) and append-only `TextDelta` (`offset`/`chunk`) to `live::Patch`, dropping streaming text updates from `O(n²)` to `O(n)` wire bytes.
  - Only connections that speak `leptoskit.live.v1.wire` get `RowPatch` and `TextDelta`. Over JSON (`leptoskit.live.v1.json`, server-sent events and the generated SDKs) an edited row still arrives whole, because a 0.5.2 client skips `modify` without an error and would keep showing the old row.
  - Optimized `PendingTransition::frame()` from `O(N²)` to `O(N)` incremental JSON budgeting while preserving the prefix cursor invariant.
  - Added smoothed EWMA RTT tracking (`LiveClient::rtt_ms`) driving BDP-adaptive stream credit windows (`[16, 1024]`) and 16 ms frame-coalesced `use_stream` reactive batching with immediate zero-delay TTFT on the first item.
- **`leptoskit_rpc_codegen`**: Updated the TypeScript, Python, Go, Dart, and Rust live runtime templates to apply sparse `Patch.modify` (`unset`, `set`, and UTF-8 byte-offset `text` deltas).

### Fixes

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

- **No package-specific changes were recorded; `leptoskit_plugin_websocket` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_websocket` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_plugin_websocket` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Fixes

#### Plugin options the app would crash on stop the build instead

_Owner:_ Ifiok Jr. · _Introduced in:_ [da4763e](https://github.com/leptoskit/leptoskit/commit/da4763e983262b2144684984245a2bf27b5a61f5) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

An Android app whose `leptoskit.toml` had an empty `[native.plugin-options.websocket]` built, installed, and then stopped at launch with `NativeApplicationInitializationFailure: register plugin: InvalidArgument`. The WebSocket plugin can't start without `origins`, the build only checked that the table was there, and the error didn't say which plugin had failed.

`leptoskit build` now stops with the plugin and the option it needs:

```
plugin `websocket` needs `origins` in [native.plugin-options.websocket]: without it, the app stops at launch when the plugin starts
```

An async plugin lists the options its factory can't start without in its runtime metadata, and an empty string, list, or table counts as left out:

```toml
[package.metadata.leptoskit.runtime]
name = "websocket"
rust-factory = "from_config"
rust-async = true
required-options = ["origins"]
```

`http` and `websocket` require `origins`, `shell` requires `commands`, and `xr` requires nothing. Each crate's tests hold its factory to its list.

When a plugin still fails to start, the error names it: ``register plugin `websocket`: InvalidArgument``. Generated registrants install every plugin through the new `App::register`, and a host directory that can't be used is reported as `app context: …` rather than as a plugin's failure.

The `shell` plugin is now left out of iOS, Android, and HarmonyOS builds, where it can't start processes and its factory always failed, which also stopped the app at launch.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_plugin_websocket: WebSocket connections

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_plugin_websocket` is the leptoskit plugin for scoped WebSocket connections with bounded messages and explicit lifecycle.

Add `leptoskit_plugin_websocket` as a direct dependency and select the `websocket` plugin in `native.plugins`; the generated host discovers it from Cargo metadata, so registration is automatic. Native connections use tokio-tungstenite with rustls and need a Tokio runtime; browser connections own their socket and event callbacks. Every destination origin is explicit.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
