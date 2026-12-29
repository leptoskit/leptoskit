---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Feet stay where they are put

The feet of a `Character` no longer slide, float, or sink. A foot that stands is held to the ground until it lifts, on level ground, slopes, and steps, and the leg, the heel, and the hips make up for it. On a captured walk that slid 49 mm at worst, it is 3.3 mm.

It needs to know when each foot is down. A tool finds that out once and stores it in the model:

```rust
let labels = body.find_contacts("Take 12")?;
std::fs::write("rider.glb", Asset::label_clip(&file, "Take 12", &labels)?)?;
```

- The ground is every solid `Collider`. `Character::stand_on` limits it to some layers, and `Character::hold_feet(false)` turns all of this off.
- Someone who is pushed or turned while they stand steps back under themselves.
- `Character::feet` says whether each foot is held and how far it slid, for tests and for a figure on the screen.
- Twist bones in the arms and legs share the roll of a wrist or a shoulder, so skin does not wring. `BodyNames::twists` names them.
- Clips without labels play as before.

In `leptoskit_3d`, `Asset::clip_labels` and `Asset::label_clip` read and write named stretches of a clip, and `Asset::part_points` gives the skin a bone carries.
