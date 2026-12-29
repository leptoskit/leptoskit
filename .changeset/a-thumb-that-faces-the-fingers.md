---
"leptoskit": minor
"leptoskit_game": minor
---

# The thumb faces the fingers around what a hand holds

With `Touch::grip`, the thumb bent beside the fingers, so its tip stood 2 cm off a mango and a hand seemed to balance it. Now the thumb comes round to the other side and closes against the fingers:

```rust
// The mango is 5 cm high.
dad.reach_for(Hand::Right, Touch::at(mango).facing(Vec3::Y).grip(0.025));
```

There is nothing to set. How far a thumb gets is worked out from the skin of the model: around about 6 cm for an adult, and 4 cm for a small child. Around a thin handle it lies on the fingers. On something thicker, such as a shoulder, it stays beside them as before. `.flat()` and `.relaxed()` don't change.
