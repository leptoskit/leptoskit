# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### HTTP compression and cacheable GET queries

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1881](https://github.com/leptoskit/leptoskit/pull/1881)

Low-bandwidth HTTP responses are now compressed and conditionally cached by default across server, browser, and native clients:

- **`leptoskit_axum`**: Added `compression_layer()` and `compression_layer_with(CompressionOptions)` (Brotli quality 4 and Gzip with `Vary: accept-encoding`), wired into `dev_router()`. Automatically skips already-encoded precompressed assets, small payloads below 256 bytes, `text/event-stream`, `application/grpc`, `application/vnd.leptoskit.wire.v1`, and already-compressed media (`image/*` except `image/svg+xml`, `audio/*`, `video/*`, `font/woff*`, archives).
- **`leptoskit_plugin_http`**: Native HTTP requests now advertise `Accept-Encoding: br, gzip` when the caller omits it and stream-decompress `br`, `gzip`, and `deflate` responses incrementally within `max_body_bytes` (plus a compressed wire-byte cap) to reject zip bombs mid-stream with `Error::TooLarge` and truncated streams with `Error::Transport`.
- **`leptoskit_rpc`**: Read-only `#[rpc::query]` routes now accept `GET` (`?input=<json>` or `?w=<base64url-lkw>`), emit weak content-derived `ETag`s with `Cache-Control: private, no-cache` and `Vary: accept, authorization, cookie`, and return `304 Not Modified` on `If-None-Match` hits while keeping mutations and actions `POST`-only. Remote RPC clients issue conditional `GET` requests backed by a bounded per-client `ETag` cache (invalidated on `reauthenticate()`), falling back transparently to `POST` on oversized URLs or `405` from older servers.

### Fixes

- **The HTTP plugin always applies its own limits.** The plugin decodes compressed responses itself, within `max_body_bytes` and a limit on the compressed bytes. In an app where another crate turned on `reqwest`'s own decoding, such as one with `leptoskit_rpc`'s service client, that decoding came first: the limit on the compressed bytes was skipped, and a response to a request with its own `Accept-Encoding` came back decoded. The plugin now turns `reqwest`'s decoding off. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1903](https://github.com/leptoskit/leptoskit/pull/1903)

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

- **No package-specific changes were recorded; `leptoskit_plugin_http` was updated to 0.5.2 as part of group `release`.**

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

### Changed

#### No package-specific changes were recorded; `leptoskit_plugin_http` was updated to 0.5.0 as part of group `release`.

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

#### leptoskit_plugin_http: bounded HTTP

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_plugin_http` is the leptoskit plugin for scoped asynchronous HTTP clients with bounded request and response bodies, a total timeout, and cancellation by dropping the request.

Add `leptoskit_plugin_http` as a direct dependency, select the `http` plugin in `native.plugins`, and list the origins the app may reach under `[native.plugin-options.http]`; there is no wildcard, and the guest can't widen the list. Guests use `default-features = false, features = ["guest"]` and send requests through `guest::HttpClient`. Native requests use reqwest with rustls on the host's async runtime; browser apps keep the default `browser` feature and use fetch with incremental body reading. Redirects are not followed: native callers get the 3xx response, and the browser rejects it.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
