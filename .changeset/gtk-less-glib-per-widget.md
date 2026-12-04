---
"leptoskit_gtk": patch
---

# Spare GTK's object system work for each widget

The widget classes the GTK backend defines in Rust got their own property notification hooks from the Rust bindings, and with them the object system emitted a `notify` signal for every property change, even with nothing listening. GTK changes a widget's parent, root and state several times while showing it, so each widget paid for a handful of signals nobody received. The classes now keep GTK's own hooks, and the object system skips those signals.

A frame also tells the backend it was mapped or unmapped from its own `map` and `unmap`, where before the backend connected two signal handlers to every frame and dropped them again when the frame went away.

With 1,000 cards in the arena, mounting them took 8% fewer instructions.
