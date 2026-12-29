---
"leptoskit": minor
"leptoskit_game": minor
---

# Things stay in the hand that holds them

To put a mango in someone's hand, a game had to copy the place of a bone in every step, turn it the right way, and curl the fingers in the clip. Now a `Character` holds it:

```rust
let touch = Touch::at(mango).facing(Vec3::Y).grip(0.025);

// Once the hand is on it, or when a clip has brought the hand down.
dad.hold(Hand::Right, touch);

// Puts it down, or throws it.
dad.let_go(Hand::Right);
```

It is the same `Touch` as for `reach_for`. The thing is in the hand in every step and in the pictures between them, and the fingers stay closed around it while the arm does what the motion does. A hand that is told to reach for something else brings it there.

A thing with a `RigidBody` goes on as fast as the hand when it is let go. While it is held, nothing else moves it and nobody bumps into it. If somebody else takes it, the first hand opens. `dad.held(Hand::Right)` says what is in there.

`let_go` does for a hand that reaches what it did before.
