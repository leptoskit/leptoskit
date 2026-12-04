---
"leptoskit_gtk": patch
"leptoskit_native": patch
---

# GTK leaves out views that only arrange children

A `View` with no background, border, corners, opacity, transform, clipping, accessibility or id draws nothing, yet on Linux each one was a GTK widget: created, styled, laid out and drawn. Android and iOS already leave such views out and place their children in the nearest view that draws, as React Native's view flattening does; GTK now does the same. Hit testing and events run on the surface's own tree, so they are unchanged, and the gallery renders pixel for pixel as before.

With 1,000 cards in the arena, mounting, updating and clearing them five times takes 23% fewer instructions, and creating them 30% less time under Xvfb.

`Flattener::presenting_overlays` makes a flattener for a backend that presents `Modal` and `Popover` itself: their frames are in viewport coordinates, so the containers flattened above them no longer move them.
