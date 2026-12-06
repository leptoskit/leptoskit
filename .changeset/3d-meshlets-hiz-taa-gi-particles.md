---
leptoskit_3d: minor
---

# Add meshlet Hi-Z culling, TAA/GI, particles & world

- Add global vertex/index mega-buffer sub-allocation (`MegaBufferAllocator`, `MegaBufferPool`) and capability-probed bindless material tables (`BindlessMaterialTable`).
- Add Nanite-style 64-vertex/124-triangle meshlet clustering with multi-level DAG LOD hierarchies (`MeshletMesh`) and GPU compute frustum, backface-cone, DAG-LOD, and Hi-Z depth pyramid occlusion culling emitting `DrawIndexedIndirectArgs` (`GpuMeshletCuller`, `cull_hiz.wgsl`).
- Add a 64-bit Visibility Buffer + motion-vector shader (`visbuffer.wgsl`), Halton subpixel jitter (`halton_jitter_ndc`), and GPU compute Temporal Anti-Aliasing (YCoCg variance clipping), Ground-Truth Ambient Occlusion (GTAO), and Hi-Z Screen-Space Reflections (`ScreenSpacePipelines`, `taa_ss.wgsl`).
- Add hybrid DDGI/SDFGI irradiance probe volumes (`IrradianceVolume`, `SdfScene`), physical Rayleigh/Mie atmosphere sky (`PhysicalSky`), froxel volumetric fog (`FroxelFogConfig`), and a GPU compute particle physics simulator (`GpuParticleSystem`, `particles.wgsl`).
- Add CDLOD heightfield terrain (`HeightfieldTerrain`), frustum-culled instanced foliage (`FoliageScatter`), polygon NavMesh A* pathfinding (`NavMesh`), RVO2 crowd steering (`CrowdSimulator`), and structured DevTools/MCP inspection (`Renderer::inspect_snapshot`).
