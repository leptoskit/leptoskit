---
"leptoskit_3d": minor
"leptoskit_game": minor
---

# A game can say that the picture cuts

The engine finds most cuts by itself, when the camera jumps two metres or turns by 20° within a 60th of a second. It can't see a shorter one, or a place that changes around the camera, and then a dark room opened up slowly after the cut. Insert `CameraCut` into the world in the frame that makes one, and the first picture is right already:

```rust
use leptoskit_game::CameraCut;

world.insert(CameraCut);
```

A host that draws a `leptoskit_3d` scene itself has `World::cut` for the same.
