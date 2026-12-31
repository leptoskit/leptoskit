---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# A game looks the same at the same step

A game that was loaded and one that was played up to the same step did not look alike. People blinked, breathed, and shifted their weight by how long ago each of them was made, and clips and waves moved with every picture that was drawn instead of with every step. Now all of it goes by the game's own clock, `Time::fixed_ticks`, however the game got there and whatever was drawn on the way.

A game that starts in the middle says so:

```rust
let mut app = GameApp::new().starting_at(saved.step);
```

A loop on the spot can go by that clock too, instead of by when it was asked for:

```rust
person.play(Cue::new("stand").from(0.3).by_clock());
```

What changes in games that are there already:

- An `Animation3d` plays on while nothing is drawn, and begins in the step in which it is set.
- `GameRenderer3d::render_frame` moves clips and water by how far the clock has come since its last picture, and no longer by `Time::delta`. Drawing the same moment twice gives the same picture. A program that moves `Time` by hand has to count `fixed_ticks` as well.
- People with the same seed blink at the same moment, also when they were made at different times.

In `leptoskit_3d`, `World::catch_up` and `Renderer::catch_up` move a scene on by any length of time, where `advance` stops at a quarter of a second. `World::backdate` says that a clip began before the scene heard of it.
