---
"leptoskit_native": patch
---

# Skip dropping stand-ins that own nothing

When a memoized row is kept, the guest tree no longer runs the drop code for the stand-in element the row was given if that element owns no heap memory. In the native benchmark's screen guest, dragging a list costs 0.6% to 1.8% fewer host instructions and flinging one 0.4% to 1.1% fewer, with other scenarios unchanged.
