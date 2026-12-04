---
"leptoskit_gtk": patch
---

# Make each view one GTK widget

A view was a frame that drew its background and border around a second frame that held its children, so every view cost GTK two widgets to create, style, lay out, give an accessible, and drop. The view's frame now holds its children itself, between its background and its border as before, and carries the view's accessible role and labels.

With 1,000 cards in the arena under callgrind, mounting, updating, and clearing them five times went from 7.4 to 6.7 billion instructions. The gallery draws the same pixels, and GTK's grid layout parity check finds no mismatches.
