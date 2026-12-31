---
"leptoskit_3d": minor
---

# Ground takes its mask with it

The mask of an `extras.ground` lay in the world, so a model with ground in it had to stay at the scene's origin. Turned or moved, it showed the wrong earth: silt on the path, and puddles on the bank. Now the mask lies on the model. Move, turn, or scale it, or show it in several places at once.

`LightProbes::bake` does the same, so the light that ground sends up has the colour that is seen there. Bake probes again if their ground isn't at the origin.

A model at the origin looks exactly as before. For one that isn't, `origin_xz` is now in the model's own space.
