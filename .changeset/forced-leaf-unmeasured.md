---
"leptoskit_yoga": patch
---

# Lay out text with a decided size without measuring it

A text leaf whose width and height are both decided by its style or its parent (a fixed-size badge, a stretched label in a sized row) now takes that size without calling the text measurer, since the measured size could not change it. The cards scenario measures about 0.4% fewer host instructions on the compiled engine.
