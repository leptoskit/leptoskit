---
leptoskit_reactive: patch
leptoskit_query: patch
---

# Zero-clone query predicates and glitch-free reactive fan-out

Eliminates deep payload clones during query status checks, fixes mid-fan-out reactive glitches, reuses steady-state effect edges, and removes quadratic cache and hydration scans:

- **`leptoskit_reactive`**: Brackets subscriber fan-out in RAII `BatchGuard` with `mark_dirty_from_memo` so diamond `RenderEffect`s run once without stale-memo glitches, reuses unchanged upstream edges in `EffectInner` with unwind-safe cleanup, batches `Owner::cleanup_at` arena disposal under a single write lock, and promotes `TriggerBatch` dedup past 16 entries from linear scan to indexed `HashSet`.
- **`leptoskit_query`**: Eliminates `T`/`E` clones in `Observer::{status, is_pending, is_loading, is_success, is_error, is_placeholder_data}` and `QueryHandle::{select, select_memo}`, reads `Observer::current` once in `get()`, batches signal transitions in `begin_fetch`/`write_data`/`set_error`/`reset`, honors `data_eq` in `write_data`, adds `O(1)` bucket lookups in `CacheInner::find_all`, replaces `O(M^2)` hydration eviction with a `BTreeSet` expiry index + bulk `hydrate_many`, and avoids deep cloning and redundant disk writes in `persist`.
