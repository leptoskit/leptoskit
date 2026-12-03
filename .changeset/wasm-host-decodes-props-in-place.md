---
"leptoskit_wasm": patch
---

# Decode a node's props in place

`node_set_props` now decodes each node into a spare node the host keeps and swaps it into the tree, rather than decoding a new node and moving it into place about five times. On the native benchmark's screen this costs about 1% fewer host instructions on the compiled engine for jumping through the feed, dragging, and creating 1,000 cards, and up to 0.6% fewer interpreted.
