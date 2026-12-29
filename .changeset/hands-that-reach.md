---
"leptoskit": minor
"leptoskit_game": minor
---

# Hands reach for things and stay on them

A captured motion doesn't know where your table or the other person is, so a hand that should rest on a shoulder floated beside it. Now a `Character` can be told where a hand goes. The arm bends to get it there, the palm lies flat, and it stays there while the thing moves:

```rust
dad.reach_for(Hand::Right, Touch::at(post).facing(Vec3::Z));
dad.reach_for(Hand::Left, Touch::on_bone(boy, "upperarm_r").facing(Vec3::Y).above(0.03));

// Your game moves the basket, and the hands follow in the same step.
dad.reach_for(Hand::Left, Touch::on(basket, "side_l"));

dad.let_go(Hand::Left);
```

It works on top of any motion. `dad.hand(Hand::Left)` says whether the hand is there. An arm that is too short gets help from the chest, and never stretches: `OutOfReach(metres)` says how much nearer the thing has to be. The fingers do what the motion does.

It needs the bones `upperarm_l`, `lowerarm_l`, and `hand_l`, and finds the palm with the first bone of each finger, such as `index_01_l`. Give other names in the new `BodyNames::arms`. If you list every field of `BodyNames` yourself, add this one, or end the list with `..BodyNames::default()`.
