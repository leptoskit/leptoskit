---
"leptoskit_game": major
---

# Characters give way and step over obstacles

`Character` now supports layered physical reactions and obstacle-clearing swing trajectories without interrupting the active motion:

- **Layered physical reactions:** `Character::react` (and shorthands `stumble`, `shove`, and `flinch`) layer directional hip, spine, shoulder, head, and arm recoil onto any playing clip using critically-damped springs, controlled through `character::Reaction` (`ReactionKind`, `.intensity`, `.twist`, `.over`, `.in_local_space`). Read-only state is available via `Character::reaction_weight` and `Character::reaction` (`ReactionState`).
- **Obstacle-clearing foot swings:** During a foot's swing phase, `CharacterPlugin` detects low `Collider` and `MeshCollider` obstacles protruding along the stride corridor and lifts the sole smoothly over their top clearance height while keeping zero raycast overhead on clear flat ground, slopes, and stairs.
