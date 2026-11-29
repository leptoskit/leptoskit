---
"leptoskit_bridge_ffi": patch
---

# A `Vector` commits after it paints

An Apple `Vector` now commits its implicit-animation transaction after its shape layers are updated, rather than from inside the state mutation. Committing can flush a pending layout, which asks the view to paint again; that second paint used to overlap the first paint's exclusive access to the shape layers and trap with "Simultaneous accesses to …, but modification requires exclusive access" on iOS. The layers, their geometry cache, paint order, accessibility, and macOS drawing are unchanged.
