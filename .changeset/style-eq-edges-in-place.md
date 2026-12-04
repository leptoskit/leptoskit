---
"leptoskit_yoga": patch
---

# Compare a style's rectangles in place

`Style`'s equality compares the edges of its gap, inset, margin, padding, and border in place instead of calling a comparison for each rectangle. In the native benchmark's screen guest, scrolling costs 0.8% to 2.2% fewer host instructions and a ticker frame 1.9% to 2.7% fewer, while the first showing of a screen, which translates the larger comparison once, costs 0.7% to 1.0% more.
