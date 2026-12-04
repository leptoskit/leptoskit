---
"leptoskit_gtk": patch
---

# Make fewer GTK objects for each node

Every node made a frame for children and a stylesheet, whether it used them or not. Only views, pressables, and scroll views show a children frame, and only controls that set a font or theme chrome need a stylesheet, so the rest now make neither until something asks for it.

A view also no longer gets a stylesheet for its text color. The surface already copies a view's color and font to every element inside it, so the stylesheet repeated what each child already had, and each one cost a style cascade that GTK searched again whenever another was dropped. A view that a plugin fills keeps its stylesheet, since the plugin's own GTK widgets inherit color only through CSS.

With 1,000 cards in the arena under callgrind, mounting, updating, and clearing them five times went from 10.1 to 8.9 billion instructions.
