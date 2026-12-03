---
"leptoskit_gtk": patch
---

# Measure Linux text on Pango's shared font map

`GtkTextMeasurer` measured every label on a font map of its own, which loaded the system fonts again each time: about 1.3 ms per label with Pango 1.52, so a list that showed 100 new labels spent over 100 ms measuring them. It now measures on the calling thread's default font map, the one GTK draws labels with, at about 45 µs per label. The sizes are the same: both maps read the same fontconfig setup.
