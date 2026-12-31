---
"leptoskit": minor
"leptoskit_3d": minor
"leptoskit_game": minor
---

# People take fewer triangles from further away

A person of 80,000 triangles was drawn with all of them at any distance. Another model in `Mesh3d` would have started the animation over. Now a `Body` can have levels of detail, each with the share of the picture's height below which it is drawn:

```rust
let body = Body::new(&finest)?
	.with_level(&fine, 1.0)?
	.with_level(&coarse, 1.0 / 3.0)?
	.with_level(&coarsest, 0.1)?;
```

Everything that goes on goes on through a change: steps, blends, layers, looks, hands that reach, things that are held, faces, and the shapes of clothes. The character is worked out on the finest model all along, so the same steps give the same poses wherever the camera is. A level whose skeleton does not match is refused, with the name of the bone.

Twenty people 10 to 30 metres away took 7.6 ms of each frame at 1920×1080 on a Mac mini, and take 1.3 ms with four levels.

For models without a character, `leptoskit_3d::World` has `swap_model`, `prepare_model`, `model`, and `share_of_model`.
