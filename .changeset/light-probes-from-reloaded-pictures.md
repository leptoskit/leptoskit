---
"leptoskit_3d": patch
---

# Light probes can be baked from a model that is on screen

`LightProbes::bake` reads a model's pictures again from their files where the model gave them up after it was drawn, as `Asset::from_slice_with_reloadable_images` allows. It gives them up again afterwards. A picture that can't be read counts as white, and the log says so.
