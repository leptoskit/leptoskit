---
"leptoskit": minor
"leptoskit_game": minor
---

# Fingers close around what a hand holds

A hand on something kept the fingers of its motion, so curled fingers went into a flat wall. Now they lie on it, and a `Touch` can say how:

```rust
// Flat, without a word.
dad.reach_for(Hand::Right, Touch::at(post).facing(Vec3::Z));
// On the heel of the hand and the fingertips.
dad.reach_for(Hand::Right, Touch::at(table).facing(Vec3::Y).relaxed());
// Around a handle that is 24 mm thick. The place is the middle of it.
dad.reach_for(Hand::Left, Touch::on(basket, "handle_l").grip(0.012));
```

Each finger bends until it touches, and no further than a finger goes. It is worked out from the skin of the model, so any hand will do. A child's shoulder is a bar too, with a radius of about 4.5 cm.

It uses the three bones of each finger, such as `index_01_l` to `index_03_l`, or their names in `BodyNames::arms`. A finger the model lacks is passed over.

A wrist now bends back by 75° instead of 60°, so a hand lies flat on lower things. The elbow still moves aside first to spare it.
