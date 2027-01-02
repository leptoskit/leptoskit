---
"leptoskit_game": major
---

# Break model parts into rigid bodies and still parts

`leptoskit_game` now supports detaching a model's parts into independent rigid bodies with `break_into_parts`, `FractureGroup`, `PartBody`, `PreviousTransform`, and `PartBodyPlugin`. Breaking a model atomically replaces the intact body with its pieces at their exact world-space rest transforms, tight collision shapes, volume-proportional masses, exact rigid-body velocities (`v + ω × r`), and clean temporal AA history (`PreviousTransform`) so pieces appear with no 1-frame flash, no position jump, and no motion-vector streak.

When pieces come to rest and sleep in physics, `reabsorb_sleeping_parts` automatically promotes them back into still rendered parts at their exact settled transforms (removing dynamic `RigidBody` simulation overhead while optionally retaining static collision and auto-waking on future impacts). Multiple broken copies reuse shared `Arc<Asset>` handles so `leptoskit_3d` batches them into flat instanced draw calls.
