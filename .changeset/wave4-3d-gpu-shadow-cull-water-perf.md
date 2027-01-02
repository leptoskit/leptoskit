---
"leptoskit_3d": major
---

# Accelerate GPU shading, CSM shadows, and water reflections

Split opaque and blended mesh pipelines onto discard-free fragment entry points (`fs_mesh_solid*`) so tile-based GPUs keep hardware HSR and Early-Z active, and introduced compact `CompactVaryings`, `CompactNormalVaryings`, and `SlimVaryings` layouts (down from 188 bytes) with per-primitive plain-colour detection.

Added a lazy static-vs-dynamic CSM cascade cache, closed-mesh back-face culling for solid shadow casters, packed 12-byte position-only vertex streams for solid shadow and depth-first passes, and sub-texel outer-cascade caster culling.

Accelerated planar water reflections by eliminating the redundant reflection depth prepass, marking reflection depth transient on native targets, promoting plain normal-mapped reflection draws to `CompactVaryings` with 1-tap hardware PCF shadows, separating per-view batches, and culling sub-pixel distant reflection geometry; extended screen-space water reflection ray reach with binary refinement and per-hit atmospheric undo.
