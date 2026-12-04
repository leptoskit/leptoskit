---
"leptoskit_native": patch
---

# Cache the web renderer's repeated strings

The web renderer sends the browser the same few strings for every element: attribute names such as `data-lk-style` and `class`, tag names, and the style scope and class string that elements which look alike share. Each one was copied out of wasm memory and decoded again. leptoskit now turns on `wasm-bindgen`'s string cache and adds those strings to it, so they cross as one cached JavaScript string.

Creating 1,000 cards in the screens benchmark decodes 2,000 strings instead of 16,000, and its script time is 6–16% lower in headless Chromium. The cache keeps at most 2,048 style strings and starts over past that, so styles that change every frame cannot grow it without bound. The wasm grows by about 3 KB gzipped.
