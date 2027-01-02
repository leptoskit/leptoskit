---
"leptoskit_3d": patch
---

# Bake light probes from pictures that can be read again

`LightProbes::bake` works with models from `Asset::from_slice_with_reloadable_images`. If the GPU has the only copy of a picture, its file is read again for the bake and let go afterwards.
