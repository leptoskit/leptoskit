---
"leptoskit_3d": minor
"leptoskit_gpu": patch
---

# Everything around the camera casts a shadow

With shadow maps on (`Op::SetShadows`), a 3D scene is now shaded by what stands behind the camera and beside it, not only by what is in view. A post behind the player lays its shadow across the ground ahead, and shadows no longer appear and vanish as the camera turns. Models and skinned characters out of view cast the pose they are in.

- **Leaves and lace cast their holes.** A model whose material cuts it out (`MASK` alpha mode) used to cast its whole card.
- **Shadows start at the foot of what casts them,** and level ground no longer needs a bias to stay clean, at any height of the sun. `ShadowConfig::depth_bias` and `normal_bias` are now extra offsets in metres and both default to 0. Take out values you set to hide speckles.
- **Shadow edges hold still** while the camera moves. They used to crawl.
- **A model can leave its shadow out:** `Op::SetShadow` now also covers shadow maps.
- **`ShadowConfig::resolution` keeps the size you give,** rounded up to a multiple of 256. 1536 used to become 2048.
- **Shadows cost less.** On an Apple M4, a scene of 1.5 million triangles at 1920×1080 pays less than half of what it did. A scene that is lit by lamps and has no shadows no longer pays for them at all.

- **Turning shadows on holds no frame up.** Their shaders compile on another thread, and a scene that is on screen goes on as it was until they are done: about a second the first time an app runs, and a few frames after that. `World::needs_frame` stays true meanwhile. A scene's first frame, and `Renderer::render_to_rgba`, wait for them. In a browser they are made in the frame that first needs them.

`FrameStats` has `shadow_draws` and `shadow_triangles`, and `CsmCascades` has `texels` and `to_light`. Code that writes either struct out in full needs the new fields.
