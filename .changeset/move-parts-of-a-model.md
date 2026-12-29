---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": patch
---

# Move, turn, and hide parts of a model in a game

A chest and its lid can be one model, and so can a table and everything on it. `Parts3d`, beside an entity's `Mesh3d`, moves, turns, and hides the parts of such a model by the names they have in its file:

```rust
let chest = world.spawn((
	Transform3d::default(),
	Mesh3d::new(model),
	Parts3d::default().with("key", Part3d::HIDDEN),
));

let parts = world.get_component_mut::<Parts3d>(chest).unwrap();
parts.part("lid").rotation = Quat::from_rotation_x(-1.2);
```

- A move is in metres along the axes of the model as a whole, whichever way the part itself is turned in the file.
- What hangs from a part goes with it, and so do its shadows.
- Only what changed is sent to the scene. A model without `Parts3d` costs nothing.
- A name that the model does not have is an `Error::Part`, from `render_frame` and from a window alike.

In `leptoskit_3d`, `Op::SetPartOffset` and `Op::SetPartVisible` now always take a part that the model has. Before, an instance ignored them after 1024 different names.
