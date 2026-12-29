---
"leptoskit": minor
"leptoskit_game": minor
---

# A crowd of recorded faces no longer fills the frame

A face recorded from an actor has a little of nearly every shape, and the GPU works each one out for every vertex of the face, whether it can be seen or not. A `Character` now leaves out what nobody can see:

- A shape that weighs less than 0.005 is not drawn. Change that for a model with `BodyNames::faintest_shape`.
- From about three metres away, a face shows its twelve strongest shapes. One too small to make out shows none, as before.

Shapes come and go softly, also in a game that is paused. `Character::face` still gives the weight a shape has, not the one it is drawn with.
