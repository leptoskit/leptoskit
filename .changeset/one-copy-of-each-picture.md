---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Models in 3D scenes share the textures they have in common

A picture that several models use is now decoded once and kept in memory once, on the GPU too. It used to be there once for each model. This helps most when a model has near and far versions, or when many props are cut from the same few materials. Nothing changes in how they look, and your files can stay as they are: it doesn't matter if the models refer to one file or each have a copy inside.

The memory is freed when the last model that uses the picture goes. `Gpu::uploaded_textures` says how many textures there are.
