---
leptoskit_wire: minor
leptoskit_rpc: minor
---

# Session-cached wire frames, LIS deltas, and pooled services

Eliminates repeated schema overhead on live WebSocket streams, fixes post-reconnect delta invalidation, adds reorder and wrapper-object diffing, batches WebSocket writes, and wires HTTP caching and compression for server-to-service calls:

- **`leptoskit_wire`**: Adds `SchemaCache::{encode_json_value, decode_json_value}` with direct `extract_json_row`, caches `SchemaTableRef` conversion in `OnceCell`, avoids double-hashing via `Schema::from_fingerprint`, and skips the `O(F^2)` field pre-scan in `push_json_object`.
- **`leptoskit_rpc` live & wire**: Wires per-connection `SchemaCache` into `leptoskit.live.v1.wire` sockets and in-memory pipes, batches outbound WebSocket flushes (`sink.feed` + `try_recv` drain), fixes `Session::resume` so unchanged subscriptions retain their patch base, narrows `full_next` backpressure recovery to dirty subscriptions, adds LIS row-reorder diffing and generalized wrapper-object diffing (including `Inbox`), switches live/stream size checks to zero-alloc `json_encoded_len`, replaces `inventory::iter` lookups with `LazyLock` indexes, and shares decoded `use_live` / `use_live_paginated` updates via `SharedValue`.
- **`leptoskit_rpc` HTTP & multi-route**: Adds single-flight `GET` deduplication and `405` POST-only caching on `Remote`, persists `Remote` caches with `GET`/`ETag`/`wire`/`gzip`/`brotli` support on `FromEnvironment`, syncs active multi-route failover origins to HTTP RPC calls, triggers `notify_network_change()` on native network interface/metered switches, exposes `LiveClient::wire_stats()`, and omits empty `Resume` on initial `Hello`.
