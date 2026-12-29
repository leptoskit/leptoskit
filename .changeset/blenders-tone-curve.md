---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# A 3D scene can use Blender's tone curve

`ToneMapper::AgXMediumHighContrast` shows light as Blender does with the view `AgX` and the look `Medium High Contrast`, so you can put a scene beside its Blender render and compare the two. Greys match to within 1 in 255, and most colours to within 4. The purest blues and reds are up to 40 away.

```rust
let settings = world.get_or_insert_default::<Render3dSettings>();
settings.post_process.tonemap = ToneMapper::AgXMediumHighContrast;
```

In a scene without the game engine, send it with `Op::SetPostProcess`. It draws wherever the HDR pipeline does: not with WebGL2, and not in stereo, where scenes keep Khronos PBR Neutral.

The other tone curves have not changed, and `ToneMapper::AgX` is still its own curve. A `match` on `ToneMapper` that names every curve needs an arm for the new one. A native app needs a host built with this version before its interface asks for the curve.
