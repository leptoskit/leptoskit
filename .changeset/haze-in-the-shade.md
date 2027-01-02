---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Haze stays dark under a roof

In a scene with light probes, the haze now takes its light from them. Before, the air in a dark room or under a shelter glowed as if the whole sky were above it, and a hazy day washed out what stood in the shade.

There is nothing to set: every scene with a `Sky` that has haze and with `LightProbes3d` looks like this. The haze over open ground stays as it was, and so does every scene without probes. WebGL2 can't do it and keeps the haze as it was, too.

Keep `Sky::haze_light` low where trees or hills shade the air and the probes don't know them.
