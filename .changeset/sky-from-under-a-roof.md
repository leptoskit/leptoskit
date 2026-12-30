---
"leptoskit": minor
"leptoskit_3d": minor
"leptoskit_game": minor
---

# A roof keeps the sky's light out

Under a `Sky`, the floor of a hut was as bright as the yard, and the underside of its roof was blue. Light probes know how much of the sky each part of a place can see. Bake them once from its models, in a small program of your own:

```rust
let things = [Standing { asset: &village, place: Mat4::IDENTITY, moving: &doors }];
std::fs::write("village.probes", LightProbes::bake(&things, &settings))?;
```

Then give the file to the game:

```rust
let probes = LightProbes::from_bytes(include_bytes!("../village.probes"))?;
world.spawn((LightProbes3d(Arc::new(probes)),));
```

- One file serves every hour and all weather. The same models always give the same bytes.
- People and things that move are lit by the probes around them. Name what can move in `Standing::moving`, and it leaves no shade behind.
- It costs 0.5 ms a frame at 2560×1440 on an M2 Max, and works with WebGPU and with WebGL2. Without probes, scenes draw as before and pay nothing.
- Light that the ground throws back up is not counted yet, so it's darker in a house than it should be.

Without the game engine, call `World::set_light_probes`.
