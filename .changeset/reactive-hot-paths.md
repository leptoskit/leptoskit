---
"leptoskit_reactive": patch
"leptoskit_native": patch
---

# Optimize reactive hot paths and fix effect owner leak

Eliminates redundant dependency clones on clean memo reads and dirty effect runs, reuses effect child owners in place to fix zombie owner accumulation, replaces per-write subscriber and store-trigger heap allocations with inline storage and a prefix trie, fixes false cycle panics when flushing more than 100 distinct effects, and switches guest slots to `leptoskit_reactive::sync::Mutex`.
