---
"leptoskit_wasm": patch
---

# The native Wasm host moves each element of a changed subtree fewer times

When the guest changes a subtree, the host assembles its elements before patching the screen. It built every element first and then assembled them, moving each 1,000-byte element through two growing lists. It now builds each element when it reaches the node and hands it to its parent once its own children are in. A drag scroll step of the native benchmark's feed takes 1.6% fewer host instructions, and so does creating 1,000 cards.
