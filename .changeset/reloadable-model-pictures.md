---
"leptoskit": minor
"leptoskit_3d": minor
"leptoskit_game": minor
---

# Give back the memory of pictures after upload

Use `Asset::from_slice_with_reloadable_images` when a model's pictures live beside it and you can read them again. The model lets go of their bytes after upload and asks for them again if the GPU is replaced. Existing loaders keep their pictures as before.

`Renderer::texture_stats()` and the game's `TextureStats` resource report image bytes in ordinary memory and texture bytes on the GPU.
