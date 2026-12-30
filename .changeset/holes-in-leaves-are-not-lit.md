---
"leptoskit_3d": patch
---

# Light no holes in leaves

With `PostProcessConfig::contact_shadows`, the holes in foliage and other cut-out materials are no longer lit and then thrown away, and water's planar reflections no longer light what others hide. A frame full of leaves takes 0.25 ms less on an M4 at 2560×1440, or 0.6 to 0.8 ms less with water. The picture stays the same.
