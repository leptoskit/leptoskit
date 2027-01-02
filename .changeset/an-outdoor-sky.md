---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# A 3D scene can stand under a real sky

A `Sky` lights a 3D scene from outdoors: a sun, a sky with clouds, and the haze between you and the hills. The shade and the reflections come from the same sky you see, and the sun glows and has its real size.

```rust
let settings = world.get_or_insert_default::<Render3dSettings>();
settings.sky = Some(Sky {
	toward_sun: [0.3, 0.4, -0.8],
	visibility: 5_000.0,
	..Sky::default()
});
settings.backdrop = Backdrop::Sky;
```

- Light is in lux, lamps are in candelas, and `ev100` is a camera's exposure value, so numbers from a light meter work. A sky takes the place of the scene's directional light and of `exposure`.
- `zenith`, `horizon`, and `cloud` are the sky's colours. `zenith_height`, `blend`, and `glow` shape how they meet, and [the guide](https://leptoskit.dev/docs/game-engine#light-a-place-outdoors) says what each does to the picture.
- With the same colours, the sky matches the one Blender renders to within 2%.
- It draws in a window and in browsers, with WebGPU and WebGL2, and wherever a `Scene3d` draws. In a scene without the game engine, send `Op::SetSky`.

A scene without a sky draws exactly as it did, and pays nothing for this. A `match` on `Backdrop` or `Op` that names every case needs an arm for the new one. A native app needs a host built with this version before its interface sends a sky.
