---
"leptoskit_native": patch
---

# Validate rarely set props only where they are set

The element checks every guest frame runs now look at media, scroll offsets, and overlays only when an element sets one of its rarely set props, which most elements never do. In the native benchmark's screen guest, a ticker frame and a jump to an unrelated scroll offset cost 0.8% fewer host instructions, and drag scrolling 0.4%.
