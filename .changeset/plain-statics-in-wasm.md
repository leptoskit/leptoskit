---
"leptoskit_native": patch
---

# Keep memo and class state in plain statics on wasm

A wasm module built without the `atomics` feature keeps the render's memoized elements and the parsed class strings in plain statics instead of `thread_local!`, which reached them through an indirect call on every access. In the native benchmark's screen guest, drag scrolling costs 6.2% fewer host instructions, fling scrolling 4.0%, jumps 2.1%, and the first showing of a screen 2.2%.
