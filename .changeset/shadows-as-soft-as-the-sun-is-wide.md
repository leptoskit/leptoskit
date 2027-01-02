---
"leptoskit_3d": minor
---

# Shadows are as soft as the sun is wide

With shadow maps on, a post's shadow is now sharp where the post meets the ground and soft at its far end, as it is outdoors. Small gaps between leaves throw round spots of light, 9 cm wide for each 10 m of height, and no longer their own shape. A tree 100 m away shades the ground without a hard edge.

- **`ShadowConfig::sun_width` replaces `pcss_light_size`.** It is how wide the sun looks, in degrees, and defaults to the real sun's 0.53. With 0, every edge is as soft as `pcf_radius` says, as before. A scene with a `Sky` uses its `sun_radius` instead. `pcf_radius` still sets how soft the shadows of spot lights are.
- **Shadows fade out** over the last tenth of `max_distance`. They used to end in a line.
- **Small things have shadows again.** Leaves and stones on the ground used to lose theirs.
- **Gathering what casts a shadow allocates nothing** once a scene runs.

Code that writes `ShadowConfig` out in full, or sets `pcss_light_size`, needs the new name. A shader of your own that calls `sun_visibility` needs no change.
