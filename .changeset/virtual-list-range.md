---
"leptoskit_virtual": minor
---

# Add `Virtualizer::range` to compare scroll windows

`Virtualizer::range` returns the indexes `items` would return, without building them. Compare it across a scroll to skip rebuilding a screen whose window kept every row: in the native benchmark's feed, where a slow drag keeps its window on two of every three steps, a slow drag costs about 20% less. The benchmark screen and the arena's feed now skip those scrolls.
