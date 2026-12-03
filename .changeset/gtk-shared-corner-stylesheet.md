---
"leptoskit_gtk": patch
---

# Round GTK frames from one shared stylesheet

A frame with rounded corners gave GTK its corner radius through a stylesheet of its own, so GTK kept a style cascade for each rounded frame. Dropping a cascade searches the signal handlers of every other one, which made removing many rounded cards take time quadratic in their number. Frames now take a class, one for each radius, from a single stylesheet on the display.

With 1,000 rounded cards in the arena, mounting them took 10% fewer instructions.
