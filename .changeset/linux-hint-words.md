---
"leptoskit_gtk": patch
---

# Read a hint out on Linux when it opens

A `Tooltip` that opened on Linux was silent for a person with a screen reader: nothing in a hint takes focus, so Orca never came to its words. Orca now says them when the hint opens, as the screen readers on iOS, Android and Windows do.
