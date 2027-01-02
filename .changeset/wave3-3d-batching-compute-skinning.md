---
"leptoskit_3d": major
---

# Batch skinned crowds, compute bloom, keep inked scenes

`Renderer` now retains static geometry across frames in inked and soft-shadow scenes as well as shadowed PBR scenes, merges static and posed draw lists linearly without re-culling or re-sorting static props when only animated characters move, and uploads only coalesced dirty instance and shadow-caster spans.

Skinned and morphed meshes now batch into single instanced draw calls across main, depth-first, shadow-cascade, outline, and TAA motion passes, reducing 50-character shadowed crowds from 51 main draws and 88 shadow draws to 2 main draws and 6 shadow draws. All vertex skinning shaders use skip-zero 3x4 affine row blending without 4x4 transposes, and `Renderer` wires live batched GPU compute skinning (`FrameSkinner`) for 8-bone meshes and cached still frames on compute-capable devices with automatic vertex-skinning fallback on WebGL2.

`HdrPostProcessor`, `OverTime`, `ModernLightingState`, and `ContactShade` cache steady-state GPU bind groups and execute Dual-Kawase bloom in a single compute pass instead of nine render passes, cutting steady-state frame allocations by 2.5x-3.3x and accelerating 2,000-object soft-shadow CPU prep by 11x on Apple M4 Metal.
