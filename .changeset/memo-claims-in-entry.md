---
"leptoskit_native": patch
---

# Keep a memo's claim on its entry

A native guest records that a render handed a memoized element a stand-in on that element's entry in the memo map, as the render's number, instead of in a set of its own. A stand-in then takes one probe of the map instead of two, and a render no longer clears the set. In the native benchmark's screen guest, drag scrolling costs 4.9% fewer host instructions and fling scrolling 2.9%.
