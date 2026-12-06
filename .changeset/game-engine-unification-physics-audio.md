---
leptoskit_game: minor
leptoskit_3d: minor
---

# Unify 3D game renderer, parallel ECS, physics, audio & IK

- Execute conflict-free ECS schedule waves concurrently across CPU cores via `rayon::scope` using zero-`unsafe` disjoint column extraction (`SystemConfig::{parallel_read, parallel_write_1, parallel_write_2}`, `EcsReadView`, `Schedule::waves_info`).
- Add full 3D TRS transforms and cycle-safe parent–child hierarchy propagation (`Transform3d`, `GlobalTransform`, `Parent`, `Children`, `set_parent`, `detach_parent`, `TransformHierarchyPlugin`).
- Add a pure-Rust 3D rigid-body physics engine (`RigidBody`, `Collider`, `PhysicsPlugin`, spatial-hash broadphase, SAT/sphere/capsule/plane narrowphase, sequential impulse solver with Coulomb friction, `physics_raycast`, `physics_sphere_cast`, and kinematic `CharacterController` with step-up & slope limits).
- Add a pure-Rust 3D spatial audio mixer (`AudioMixer`, `AudioClip`, `AudioListener`, `SpatialAudioSource`, `AudioPlugin` with inverse-distance rolloff, ITD/ILD pseudo-HRTF stereo panning, and Doppler pitch shift).
- Add 1D/2D animation blend spaces (`BlendSpace1D`, `BlendSpace2D`), additive pose layers (`SkeletonPose::apply_additive`), analytical 2-bone limb IK (`solve_two_bone_ik`), and iterative FABRIK multi-joint IK (`FabrikSolver`).
- Unify `leptoskit_game` with `leptoskit_3d` and `leptoskit_canvas` on one shared `GpuHub` device (`GameRenderer3d`, interactive `GameSession`), plus `Asset::textured_quad` and raycastable world-space VR/AR leptoskit UI panels (`WorldUiQuad`, `WorldUiStore`, `raycast_world_ui`).
