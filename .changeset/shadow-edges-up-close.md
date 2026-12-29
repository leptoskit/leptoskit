---
"leptoskit_3d": minor
---

# Sun shadows have smooth edges up close

A shadow close to the camera had stairs along its edge, because the camera saw the single squares of the shadow map. Now the edge is drawn over three squares, and the map is turned so that level and upright edges no longer run along its rows. On ground half a metre from the camera, an edge that was 6.4 mm off a straight line is 3.5 mm off, and soft. This holds on water too, and a frame takes no longer to draw. Shadows of thin upright things, such as a post, are a little softer than before.

For close-ups there is `ShadowConfig::with_first_map_to`. It tells the finest shadow map how far to reach, in metres, so that all of its detail goes to a face and not to the ten metres behind it:

```rust
let shadows = shadows.with_first_map_to(1.6, camera.near);
```
