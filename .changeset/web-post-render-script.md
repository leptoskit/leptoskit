---
"leptoskit_web": patch
---

# Smaller browser code for scroll, reveal and focus

Scroll offsets, reveal requests and focus requests are now applied after a render by a small inline script instead of `web_sys` calls, which takes about 1.5 KiB (brotli) off every browser app's initial download. What they do is unchanged.
