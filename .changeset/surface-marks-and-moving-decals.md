---
"leptoskit_3d": major
---

# Surface marks and moving-part decals in leptoskit_3d

Added projected surface marks (`SurfaceMark`, `MarkAnchor`, `MarkKind`, `MarkHandle`, and `SurfaceMarkBudget`) to `leptoskit_3d` for world-space surfaces and moving, rotating, or scaling scene nodes and skeleton parts.

`MarkKind` includes `WetPrint` (darkened porous albedo, pressed rim normals, and grazing-sun water glint), `Crack` (smoothly growing procedural branching fissures with beveled edge normals and zero popping), `BareLattice` (torn ragged plaster lips with ambient occlusion exposing recessed woven wooden/bamboo lattice slats), and `Tint` (general colour/roughness/normal decal projection).

Scenes without marks render exactly as before, at no cost. Otherwise the renderer draws the marks nearest the camera up to a cap of 128 (`SurfaceMarkBudget::desktop`, the default) or 32 (`SurfaceMarkBudget::mobile`), and reuses its buffers between frames. On Metal, Vulkan, DirectX 12, and WebGPU a mark follows the shape of the surface inside its box. WebGL2 draws at most 32 marks, each as a flat patch on the plane of its anchor.

Marks are not drawn into multiview targets.
