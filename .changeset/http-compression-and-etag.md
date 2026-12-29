---
"leptoskit_axum": minor
"leptoskit_plugin_http": minor
"leptoskit_rpc": minor
---

# Dynamic HTTP compression, bounded native decompression, and cacheable GET RPC queries with ETags

Low-bandwidth HTTP responses are now compressed and conditionally cached by default across server, browser, and native clients:

- **`leptoskit_axum`**: Added `compression_layer()` and `compression_layer_with(CompressionOptions)` (Brotli quality 4 and Gzip with `Vary: accept-encoding`), wired into `dev_router()`. Automatically skips already-encoded precompressed assets, small payloads below 256 bytes, `text/event-stream`, `application/grpc`, `application/vnd.leptoskit.wire.v1`, and already-compressed media (`image/*` except `image/svg+xml`, `audio/*`, `video/*`, `font/woff*`, archives).
- **`leptoskit_plugin_http`**: Native HTTP requests now advertise `Accept-Encoding: br, gzip` when the caller omits it and stream-decompress `br`, `gzip`, and `deflate` responses incrementally within `max_body_bytes` (plus a compressed wire-byte cap) to reject zip bombs mid-stream with `Error::TooLarge` and truncated streams with `Error::Transport`.
- **`leptoskit_rpc`**: Read-only `#[rpc::query]` routes now accept `GET` (`?input=<json>` or `?w=<base64url-lkw>`), emit weak content-derived `ETag`s with `Cache-Control: private, no-cache` and `Vary: accept, authorization, cookie`, and return `304 Not Modified` on `If-None-Match` hits while keeping mutations and actions `POST`-only. Remote RPC clients issue conditional `GET` requests backed by a bounded per-client `ETag` cache (invalidated on `reauthenticate()`), falling back transparently to `POST` on oversized URLs or `405` from older servers.
