---
"leptoskit": minor
"leptoskit_game": minor
---

# Characters look at things

`Character::look_at` has someone look at a point, at another entity, or into somebody's eyes. The eyes jump there first, the head follows, and the chest helps when it is far to the side. The eyes stay on the target while everything moves, jump about on it a little, and blink on the way to something far off.

```rust
dad.look_at(boy);
dad.look_at(Gaze::at_bone(boy, "hand_r").chest(0.0));
dad.look_freely();
```

It works on top of any motion. A look takes the place of the small glances that people who stand make by themselves.
