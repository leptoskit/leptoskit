---
leptoskit_query: minor
leptoskit_rpc: minor
leptoskit_plugin_filesystem: minor
leptoskit_plugin_sqlite: patch
leptoskit_plugin_network: minor
---

# Compressed offline cache, WAL SQLite, and hardened RPC outbox

Adds compressed offline read caching, durable vs. evictable filesystem roots,
WAL-mode SQLite, multi-observer native network hints, and hardened offline RPC
outbox replay:

- **`leptoskit_query`**: Adds `QueryClient::persist_with`, `CacheStorage` /
  `MemoryCacheStorage`, `PersistOptions`, `PersistHandle`, `encode_snapshot` /
  `decode_snapshot` (LKW v1 + Auto-LZ4), `dehydrate_persistable`,
  `hydrate_with_gc_time`, and `OnlineManager::{set_metered, is_metered}` with
  1 s settle debouncing, startup echo suppression, blur flush, and oldest-first
  LRU byte eviction.
- **`leptoskit_plugin_filesystem`**: Adds `StorageRoot::{Data, Cache}` and
  root-aware bridge methods (`MethodId(7..=13)`) with independent quotas and
  OPFS cache isolation while keeping legacy `MethodId(0..=6)` on `Data`.
- **`leptoskit_plugin_sqlite`**: Enables SQLite `WAL` journal mode with
  `synchronous=NORMAL` and a 4 MiB `journal_size_limit` while preserving page
  quotas and symlink-escape checks.
- **`leptoskit_plugin_network`**: Adds `Snapshot::{is_online_hint, is_metered}`,
  Windows runtime metadata, shared guest single-flight fan-out (`SharedSource`)
  preventing Apple/Android `Error::Busy` collisions, and `observe_changes` /
  `guest::subscribe_default` with desktop polling fallback.
- **`leptoskit_rpc`**: Fixes expired-token `AuthStatus { refused: true }`
  wiping queued mutations before `Credentials::refused()` can renew them,
  replaces `DefaultHasher` identity stamps with deterministic 64-bit FNV-1a,
  migrates the native guest outbox to compressed LKW v1 under
  `StorageRoot::Data` (`rpc/offline_queue.lkw`), adds bounded eviction
  (`MAX_OFFLINE_QUEUE_CALLS` / `MAX_OFFLINE_QUEUE_BYTES`), causal `seen_state` /
  `OfflinePrecondition` checks, `flush_offline_queue()`, and bridges native
  `leptoskit_plugin_network` updates into `OnlineManager`.
