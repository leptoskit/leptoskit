---
leptoskit_3d: minor
---

# glTF PBR extensions, KTX2, MikkTSpace, and compute skinning

- Add glTF 2.0 extended PBR material loading and BRDF shading for `KHR_materials_clearcoat`, `KHR_materials_ior`, `KHR_materials_specular`, `KHR_materials_sheen`, `KHR_materials_anisotropy`, `KHR_materials_iridescence`, `KHR_materials_transmission`, `KHR_materials_volume`, and subsurface scattering (zero cost for standard metallic-roughness materials).
- Add a pure-Rust, security-bounded KTX2 v2.0 container parser and hardware-compressed GPU texture uploader (`Ktx2Image`, `Ktx2Format`, `KHR_texture_basisu` for BCn, ETC2, ASTC, and uncompressed mip chains).
- Add MikkTSpace-compatible orthogonalized vertex tangents (`Snorm8x4`), dual texture coordinates (`TEXCOORD_1`), 8-bone skinning (`JOINTS_1`/`WEIGHTS_1`), and a `RenderTier::Modern` GPU compute skinning & morph pre-pass (`ComputeSkinner`).
- Add procedural primitive mesh builders (`Asset::{sphere, box_mesh, plane, cylinder, capsule, torus, from_mesh_data}`), Sutherland-Hodgman surface decals (`ProjectedDecal`, `Asset::project_decal_onto`), and a composable WGSL `#import`/`#ifdef` hot-reload shader registry (`ShaderRegistry`).
