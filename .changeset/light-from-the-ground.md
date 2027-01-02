---
"leptoskit": minor
"leptoskit_3d": minor
"leptoskit_game": minor
---

# Ground in the sun lights the roof above it

Under a roof, only what came from the sky lit anything. Now the light that the ground, walls, and leaves send on is there too, in their colours: thatch over clay in the sun is warm from below, and a wall in the shade isn't as cold and dark.

It comes from the same light probes, `World::set_light_probes` or `LightProbes3d`. The files say more now, so **bake your places again**: a file from before gives `ProbesError::Version`. `ProbeSettings` has two new fields:

- `suns`: where the sun stands in your game. The light under a roof is then right for each of these places, and between them.
- `water`: how high a river or the sea stands. What lies below it sends no light back.

- It follows the sun and the weather. Move the sun, and the light under a roof follows within a second.
- People get it too, from wherever they stand.
- Probes cost 0.85 ms a frame with it at 2560×1440 on an M2 Max, instead of 0.5. Without probes, scenes draw as before.
