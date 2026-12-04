---
"leptoskit_native": patch
---

# Building an element's children moves each child once

`Element::children` now writes each child straight into the element's list instead of passing it through a push, so a child is moved once rather than several times. Elements are large, so this cuts the cost of building a tree: 8% fewer instructions to build 1,000 cards natively, 1.5% fewer host instructions to create them in the native Wasm guest, and 3–4% less guest fuel per scroll step through a feed.
