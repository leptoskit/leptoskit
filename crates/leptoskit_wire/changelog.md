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

#### Session-cached wire frames, LIS deltas, and pooled services

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1894](https://github.com/leptoskit/leptoskit/pull/1894)

Eliminates repeated schema overhead on live WebSocket streams, fixes post-reconnect delta invalidation, adds reorder and wrapper-object diffing, batches WebSocket writes, and wires HTTP caching and compression for server-to-service calls:

- **`leptoskit_wire`**: Adds `SchemaCache::{encode_json_value, decode_json_value}` with direct `extract_json_row`, caches `SchemaTableRef` conversion in `OnceCell`, avoids double-hashing via `Schema::from_fingerprint`, and skips the `O(F^2)` field pre-scan in `push_json_object`.
- **`leptoskit_rpc` live & wire**: Wires per-connection `SchemaCache` into `leptoskit.live.v1.wire` sockets and in-memory pipes, batches outbound WebSocket flushes (`sink.feed` + `try_recv` drain), fixes `Session::resume` so unchanged subscriptions retain their patch base, narrows `full_next` backpressure recovery to dirty subscriptions, adds LIS row-reorder diffing and generalized wrapper-object diffing (including `Inbox`), switches live/stream size checks to zero-alloc `json_encoded_len`, replaces `inventory::iter` lookups with `LazyLock` indexes, and shares decoded `use_live` / `use_live_paginated` updates via `SharedValue`.
- **`leptoskit_rpc` HTTP & multi-route**: Adds single-flight `GET` deduplication and `405` POST-only caching on `Remote`, persists `Remote` caches with `GET`/`ETag`/`wire`/`gzip`/`brotli` support on `FromEnvironment`, syncs active multi-route failover origins to HTTP RPC calls, triggers `notify_network_change()` on native network interface/metered switches, exposes `LiveClient::wire_stats()`, and omits empty `Resume` on initial `Hello`.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_wire` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_wire` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

- **Add `leptoskit_wire` (LKW v1), a `#![no_std]` + `alloc` adaptive columnar binary wire format with schema-driven Struct-of-Arrays encoding, typed leaf codecs (const, RLE, bitpack, delta, delta-bitpack, dictionary, scaled float, XOR float, prefix-coded strings), built-in pure-Rust LZ4 block compression, optional deflate/JSON inspection, `SchemaCache`, bounded DoS limits, and regression benchmarks.** _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1387](https://github.com/leptoskit/leptoskit/pull/1387)

### Fixes

#### Add multi-transport CLI support and register leptoskit_wire

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1405](https://github.com/leptoskit/leptoskit/pull/1405)

- Registered `leptoskit_wire` in `monochange.toml` (lockstep crates.io release group, package declaration, `#![no_std]` Wasm CI matrix, and benchmark lockfile refreshes) and `setup/scripts/clippy.sh`.
- Added `--transport <json|wire|wire+raw|wire+lz4|wire+deflate>` (plus `<PKG>_TRANSPORT` / `LEPTOSKIT_RPC_TRANSPORT` env fallback and the missing `leptoskit_wire` dependency in `Cargo.toml`) to generated `--target cli` crates when binary wire is enabled.
- Added repeatable/comma-delimited `--transport` (e.g. `--transport json,wire`) and `--default-transport` flags to `leptoskit rpc generate`.
- Upgraded `leptoskit_rpc` HTTP `Accept` negotiation to honor RFC 9110 `q=` quality weights and `q=0` exclusions across comma-separated multi-transport headers.

- **Add zero-dependency LKW v1 binary columnar wire codecs (`wire.{ts,py,go,dart}` and `leptoskit_wire` for Rust) to generated RPC SDKs across TypeScript, Python (sync `Client` and `AsyncClient`), Go, Dart, and Rust when `[rpc].transports` includes `"wire"`, honoring `[rpc].default_transport` in generated clients and injecting `LEPTOSKIT_RPC_DEFAULT_TRANSPORT` into CLI builds (`leptoskit dev` / `leptoskit build`).** Also allow wire-isomorphic `Newtype(Tuple) <-> Tuple` and `Newtype(Struct) <-> Struct` enum variant deserialization in `leptoskit_wire` so JSON-Schema-generated Rust SDK enums interoperate seamlessly with native Rust tuple/struct variants. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1396](https://github.com/leptoskit/leptoskit/pull/1396)
