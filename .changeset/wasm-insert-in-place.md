---
"leptoskit_wasm": patch
---

# Leave a child the guest inserts where it already is

When a parent's children change, the guest lists every child again, and in a scrolled list most rows keep their place. The host now leaves a child that is already at the index it is inserted at, rather than detaching and reinserting it. The render budget charges the same.
