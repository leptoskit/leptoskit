---
"leptoskit_wasm": patch
---

# Plan patches without climbing to the root for each node

Before patching a committed tree, the host checks that each changed node still hangs from the root and that no node above it was rebuilt. It used to climb from every changed node to the root, twice; now one climb answers both, and every node it passes keeps the answer for the rest of the plan, so a changed row's siblings and cousins stop at the first ancestor already climbed. A jump through the native benchmark's feed, which patches every row it shows again, costs 1.1% fewer host instructions on the compiled engine and 0.6% fewer interpreted.
