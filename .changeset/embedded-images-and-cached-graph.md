---
"leptoskit_3d": minor
---

# Embedded GLB textures leave memory, and frames reuse their render graph

`Asset::from_file_with_reloadable_images` (and `Asset::from_file_with_reloadable_images_and_options`) drops both embedded GLB `bufferView` textures and external URI textures from CPU memory once uploaded to the GPU, seeking directly to the texture's byte range inside the `.glb` if another GPU ever uploads it. `Asset::reloadable` also releases embedded textures alongside meshes and reloads both in a single `load()` call on another device. On a shipped 78,926-triangle RPG character (`dad_L0.glb`), resident image RAM drops from 26.22 MB to 0 B, bringing total CPU heap to 18.16 MB (meshes hot for raycasts) or 11.27 MB (`Asset::reloadable`), down 9.7× from the original 109.32 MB while rendering bit-identical pixels.

`Renderer` now caches its compiled modern `RenderGraph` and transient pool mapping across frames with unchanged pass topology, and `HdrPostProcessor` stages all bloom and composite `PostParams` into a single pre-allocated uniform buffer instead of allocating ten GPU buffers per frame.
