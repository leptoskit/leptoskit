---
leptoskit_plugin_http: patch
leptoskit_plugin_websocket: patch
leptoskit_plugin_filesystem: patch
leptoskit_plugin_sqlite: patch
leptoskit_bridge_ffi: patch
leptoskit_wasm: patch
---

# HTTP/2, AsyncHost deadlock fix, and native host hot paths

Eliminates native HTTP/1.1 connection stalls, AsyncHost reply-semaphore deadlocks behind idle WebSockets, quadratic filesystem writes, SQLite transaction overhead, and redundant host/bridge allocations:

- **`leptoskit_plugin_http`**: Enables `reqwest` `http2` multiplexing, advertises `Accept-Encoding: br, gzip, deflate`, caps and preallocates body buffers from `Content-Length`, preallocates bridge frame encoders, and yields cooperatively during large compressed chunk decoding.
- **`leptoskit_plugin_websocket`**: Shares a single `OnceLock<Arc<rustls::ClientConfig>>` across TLS connections, replaces `.write_buffer_size(0)` with a bounded 64 KiB write buffer, removes double-copying in `protocol::send`, preallocates frame encoders, and avoids per-tick `CancellationToken` allocations.
- **`leptoskit_plugin_filesystem`**: Caches per-root usage `(bytes, entries)` so writes and `mkdir` avoid `O(N)` full-directory walks unless a quota check triggers a rescan, skips `fsync` on evictable `StorageRoot::Cache`, removes double-stating in `read_in`, and fixes `encode_guest_write` buffer preallocation.
- **`leptoskit_plugin_sqlite`**: Raises `STEPS_PER_CHECK` from `100` to `1_000` (preserving the 1M-step limit), expands `prepare_cached` capacity to `128`, runs standalone `execute()` directly without unprepared `BEGIN IMMEDIATE`/`COMMIT` while preserving `ON CONFLICT FAIL` rollback semantics, and preallocates query/transaction encoders.
- **`leptoskit_bridge_ffi` and `leptoskit_wasm`**: Replaces pessimistic `2 * reply_limit` upfront semaphore reservations in `AsyncHost` with 1-byte headroom + exact completed-reply accounting (preventing idle WebSockets from deadlocking HTTP), batches consecutive `Complete`/`CompleteWorker` wakeups in `guest.rs`, eliminates full `NativeProps` deep-cloning in `binary::encode_rest`, and skips full-tree `resync_map()` walks on `Hover`.
