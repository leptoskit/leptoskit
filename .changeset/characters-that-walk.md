---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Characters walk at the pace you move them

A game can now give a model captured motion that follows its simulation. A `Character` plays motions by name, cut from any clip of a glTF model:

```rust
let body = Arc::new(Body::new(&model)?);
let motions = Arc::new(
	Motions::new()
		.with(&body, &Motion::new("stand"))?
		.with(&body, &Motion::new("walk").clip("Take 12").between(5.05, 6.2))?,
);

app.add_plugin(CharacterPlugin);
app.world_mut().spawn((
	Transform3d::default(),
	Mesh3d::new(Arc::clone(&model)),
	Character::new(&body, &motions).playing("stand"),
));

// Later, in any system:
character.play("walk");
```

- A walk advances by how far you move the character, so half the speed takes half the steps. Your code owns where the character is; a motion never carries it away.
- A change of motion starts from however the body stands and moves at that moment, also in the middle of another change, and nothing jumps.
- One set of motions fits every model with the same bones, whatever its size, so a child can use an adult's walk.
- `Character::stride` moves a character the way the performer moved, for starts, stops, and turns.
- `Stage::FixedPostUpdate` runs after each `Stage::FixedUpdate`, once everything has moved. A `match` on `Stage` needs an arm for it.

`Animation3d` still plays a clip as its file has it, for doors and windmills.

In `leptoskit_3d`, `Asset::parts` and `Asset::clip_pose` read a model's skeleton and clips, and `World::pose_model` holds a model in a pose you worked out. `World::models` lists what is shown and where.

**Breaking:** `leptoskit_game::anim_ik` is gone, with `BlendSpace1D`, `BlendSpace2D`, `FabrikSolver`, `PoseTransform`, `SkeletonPose`, and `solve_two_bone_ik`. Nothing in the engine could use what they worked out. Use `Character` instead.
