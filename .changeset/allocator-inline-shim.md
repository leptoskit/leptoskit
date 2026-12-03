---
"leptoskit_native": patch
---

# Take and return guest blocks inside the allocator's shim

The guest allocator's `alloc` and `dealloc` are always inlined into the global allocator's shim, so taking or returning a small block no longer makes a second call. In the native benchmark's screen guest, every scenario costs 0.3% to 1.0% fewer host instructions, and the first showing of a screen 2.5% fewer with one codegen unit.
