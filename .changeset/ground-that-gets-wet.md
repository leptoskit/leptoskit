---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Ground in 3D scenes blends, gets wet, and floods

Ground can be made of up to three layers of earth, such as dry clay, damp clay, and silt. A mask over the whole place says where each one shows, where it's wet, and where water stands. Wet earth is darker and shines, puddles fill the hollows and footprints first, and nothing seems to repeat from afar. Describe it in `extras.ground` on a glTF material. The [3D guide](https://leptoskit.dev/docs/3d-scenes#ground) says how.

Anything can get wet:

```rust
scene.set_wetness(boat, Some("hull"), 0.8);
```

This adds `Op::SetWetness`, with wire tag 35. An app that sends it needs a host with this version.

Scenes that use neither draw exactly as before.
