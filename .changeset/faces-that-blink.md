---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Characters blink, and smile when you say so

A `Character` now has a face, when its model has morph targets for one. Set a shape by its name, from any system, and it eases there:

```rust
character.set_face("mouthSmileLeft", 0.25, 0.5);
```

- It goes on top of what the clip does with the face. Clips that move morph targets now play them on a `Character`, and they fade from one motion to the next.
- People blink without any code when their model has the shapes `eyeBlinkLeft` and `eyeBlinkRight`: irregularly, no two together, and the same way every time for the same start. `Character::seed` fixes the moments, and `Character::set_blinking(false)` stops them.
- Eyes never open so wide that white shows above and below the iris at once, and never open wide with a round open mouth. `BodyNames::caps` holds these rules: add your own `ShapeCap`, or empty it for a cartoon.
- `Character::face` says where a shape is.
- Only shapes that change are sent to the scene, and nothing is for someone too far away for their face to be seen.

In `leptoskit_3d`, `Asset::morph_targets` and `Asset::clip_weights` read a model's morph targets, `World::shape_model` and `World::release_shapes` hold them, and `World::share_of_view` says how large something is in the picture.
