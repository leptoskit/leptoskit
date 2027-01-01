---
"leptoskit": major
"leptoskit_game": major
"leptoskit_3d": major
---

# A 3D scene can use Blender's tone curve

`ToneMapper::AgXMediumHighContrast` shows light as Blender does with the view `AgX` and the look `Medium High Contrast`, so you can put a scene beside its Blender render and compare the two. Greys match to within 1 in 255, and most colours to within 4. The purest blues and reds are up to 40 away.

```rust
let settings = world.get_or_insert_default::<Render3dSettings>();
settings.post_process.tonemap = ToneMapper::AgXMediumHighContrast;
```

In a scene without the game engine, send it with `Op::SetPostProcess`. It draws wherever the HDR pipeline does: not with WebGL2, and not in stereo, where scenes keep Khronos PBR Neutral.

The existing tone curves keep their behavior, including `ToneMapper::AgX`.

**Breaking Rust API change.** Add an arm for `ToneMapper::AgXMediumHighContrast` or a wildcard to exhaustive matches on `ToneMapper`. This includes the re-exports in `leptoskit_game::leptoskit_3d` and `leptoskit::scene3d`. Upgrade the native host before sending it the new curve.
