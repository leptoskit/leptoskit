---
"leptoskit_cli": patch
---

# wasm-opt optimizes native guests for speed

Release builds of a native app now run `wasm-opt -O3` over the guest instead of `-Oz`, and stop binaryen from inlining a function into its only caller just for having one. The interpreter translates each function the first time it is called, so a large inlined body that the first frames never run still cost the first showing of a screen. On leptoskit's screen benchmark, the first showing of a screen costs 14% fewer host instructions and creating 1,000 cards 6% fewer, scrolling stays within 0.3%, and the module compresses no larger.
