---
"leptoskit_wire": minor
"leptoskit_plugin_websocket": minor
"leptoskit_rpc": minor
"leptoskit_rpc_codegen": minor
---

# Smaller and faster live updates over WebSockets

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
