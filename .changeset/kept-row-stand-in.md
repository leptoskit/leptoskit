---
"leptoskit_native": patch
---

# Reuse a kept item's stand-in for the row around it

When `Element::memo_around` keeps a row whose memoized item was kept too, the item's stand-in now becomes the row's, instead of being dropped for a new stand-in built from scratch. Each kept row of a scrolled virtual list builds and drops one placeholder element fewer, which cost about 1,800 host instructions inside the native guest's interpreter. In the native benchmark's screen guest, drag scrolling costs 4.9% fewer host CPU instructions and fling scrolling 2.8%; other scenarios are unchanged.
