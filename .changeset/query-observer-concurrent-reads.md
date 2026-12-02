---
"leptoskit_query": patch
---

# Wait on concurrent query writes during SSR

Reading a query, mutation, or manager state on one worker thread while another thread writes to it no longer panics with a misleading "already been disposed" error. `reactive_graph`'s `ArcRwSignal` acquires its inner `RwLock` with a non-blocking `try_read` that maps `WouldBlock` to `None`, causing `.get()` and `.with()` to fail when an SSR render overlapped a spawned fetch settling on another Tokio worker.

`leptoskit_query` now stores its internal reactive fields behind a `parking_lot::RwLock` paired with an `ArcTrigger`, so reads wait briefly for concurrent writes, replaced values are dropped outside the lock, and fine-grained Leptos tracking is preserved.
