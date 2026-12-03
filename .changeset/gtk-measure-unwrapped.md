---
"leptoskit_gtk": patch
---

# Shape short text once when measuring it on GTK

Pango shapes every run of a wrapping layout twice: once to find where lines break and again to place the run on its line. A label short enough for one line now gets measured without wrapping first, so Pango shapes it once, and it wraps only when it turns out wider than the space it has. Its lines and position are the same either way.

With 1,000 cards in the arena, measuring their text took 30% fewer instructions, and mounting them 5% fewer.
