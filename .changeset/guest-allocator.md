---
"leptoskit_native": minor
"leptoskit": minor
---

# A size-class allocator for native Wasm guests

A native guest that rebuilds its screen after an event allocates thousands of blocks of a handful of sizes, and frees most of them in the next frame. The allocator Rust gives `wasm32-unknown-unknown`, dlmalloc, is charged about 1,750 units of fuel to place each element list, between a seventh and a fifth of such a frame's fuel. The new `allocator` feature of `leptoskit_native` installs an allocator that keeps a free list per size class, so taking or returning one of those blocks costs a few dozen instructions; larger and over-aligned requests still go to dlmalloc. `leptoskit/guest` turns it on. A guest that sets its own `#[global_allocator]` now gets a conflict: depend on `leptoskit_native` with `guest` alone to keep yours.

In the native screen benchmark, the host's CPU instructions fall 5% for a ticker frame, 2–4% for creating or updating 1,000 cards, 3% for mounting the 10,000-item feed, and 4–8% for a scroll step through it. The guest's fuel, which the performance check tracks, falls 17%, 20%, 18%, and 12–28%. Memory a class frees stays with that class, so a guest's heap holds the most each class held at once.
