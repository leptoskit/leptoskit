---
"leptoskit": minor
"leptoskit_game": minor
---

# A character can carry something while it walks

To have someone walk with a bowl in front of them, you needed a second walk, a second stop, and a second turn with that arm in them. Now a clip of the arm alone lies over whatever plays:

```rust
boy.play("walk");
boy.set_layer("carry_right", 1.0, 0.3); // all of it, in 0.3 seconds
boy.set_layer("carry_right", 0.0, 0.3); // and gone again
```

A layer turns only the bones that its clip turns. It is always as far through as the motion under it, so an arm sways with the steps and is nearly still over someone who stands. It comes and goes without a jump, also while the motion under it changes.

Several can be on at once, such as an arm that carries and the fingers of the other hand around a stick. A hand that reaches for something, and fingers around what they hold, go before any layer. `boy.layer("carry_right")` says how much of it there is. Characters without layers cost what they did.
