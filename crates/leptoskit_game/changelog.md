# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_game` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `leptoskit_game` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_game` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Add GPU text engine with glyph atlas and GPU-native Rive

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1392](https://github.com/leptoskit/leptoskit/pull/1392)

- Added a pure-Rust TrueType/OpenType (`SFNT`) font parser (`leptoskit_canvas::font`) supporting `cmap` Format 4/12, `hmtx`, `kern` Format 0 kerning pairs, and simple + recursive composite `glyf` outlines, plus a proportional geometric vector fallback font.
- Added text shaping, kerning, word-boundary wrapping, and alignment (`leptoskit_canvas::text`), `Command::DrawText` / `Scene::draw_text` / `TextStyle` / `FontId`, additive `LK2D` binary wire tag `16`, a 4-row supersampled analytic glyph rasterizer, and a shelf-packed `1024×1024` `R8Unorm` GPU glyph atlas rendered in a single instanced GPU draw call (`vs_glyph`/`fs_glyph`) across Metal, Vulkan, DX12, and WebGL2.
- Upgraded `leptoskit_game` HUD text to render directly on the GPU via `Command::DrawText` and the shared `GpuHub` device, removing post-readback CPU bitmap stamping on the GPU path.
- Added GPU-native Rive vector playback (`leptoskit_rive` `gpu` and `gpu-renderer` features: `Player::render_scene` and `Player::render_to_gpu`) recording Rive commands directly into `leptoskit_canvas::Scene` with all 17 blend modes and zero-copy GPU rendering.

#### Unify 3D game renderer, parallel ECS, physics, audio & IK

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1402](https://github.com/leptoskit/leptoskit/pull/1402)

- Execute conflict-free ECS schedule waves concurrently across CPU cores via `rayon::scope` using zero-`unsafe` disjoint column extraction (`SystemConfig::{parallel_read, parallel_write_1, parallel_write_2}`, `EcsReadView`, `Schedule::waves_info`).
- Add full 3D TRS transforms and cycle-safe parent–child hierarchy propagation (`Transform3d`, `GlobalTransform`, `Parent`, `Children`, `set_parent`, `detach_parent`, `TransformHierarchyPlugin`).
- Add a pure-Rust 3D rigid-body physics engine (`RigidBody`, `Collider`, `PhysicsPlugin`, spatial-hash broadphase, SAT/sphere/capsule/plane narrowphase, sequential impulse solver with Coulomb friction, `physics_raycast`, `physics_sphere_cast`, and kinematic `CharacterController` with step-up & slope limits).
- Add a pure-Rust 3D spatial audio mixer (`AudioMixer`, `AudioClip`, `AudioListener`, `SpatialAudioSource`, `AudioPlugin` with inverse-distance rolloff, ITD/ILD pseudo-HRTF stereo panning, and Doppler pitch shift).
- Add 1D/2D animation blend spaces (`BlendSpace1D`, `BlendSpace2D`), additive pose layers (`SkeletonPose::apply_additive`), analytical 2-bone limb IK (`solve_two_bone_ik`), and iterative FABRIK multi-joint IK (`FabrikSolver`).
- Unify `leptoskit_game` with `leptoskit_3d` and `leptoskit_canvas` on one shared `GpuHub` device (`GameRenderer3d`, interactive `GameSession`), plus `Asset::textured_quad` and raycastable world-space VR/AR leptoskit UI panels (`WorldUiQuad`, `WorldUiStore`, `raycast_world_ui`).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Add Archetype ECS, scheduler, events, and signals

_Owner:_ Ifiok Jr. · _Introduced in:_ [0102748](https://github.com/leptoskit/leptoskit/commit/0102748f262439d41a5c7012381d41a64fb35566) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Replace the linear entity list in `leptoskit_game` with a safe-Rust Archetype SoA ECS featuring generational `Entity` handles, cached O(1) archetype transition edges, inline 256-bit component signature masks, column-level change-detection skipping (`Changed<T>`, `Added<T>`, `Mut<T>`), bulk `spawn_batch`, SIMD-friendly chunk iteration, and native multi-core parallel chunk execution via `rayon`.
- Add `GameApp`, `GamePlugin`, `Schedule` with DAG ordering and conflict-free wave planning, fixed-timestep `Time` accumulation with render interpolation `alpha`, finite `State<S>` / `NextState<S>` transitions, deferred `Commands`, double-buffered `Events<E>`, and Godot-style unique names, groups, and synchronous signal observers while keeping full compatibility with `Game`, `Sim`, `World::cube`, and `leptoskit game run`.

### Fixes

- **Keep Android builds warning-free: omit the unused stderr fallback on Logcat, simplify pointer decisions, and account for Clippy's Android TLS false positive while retaining const initialization.** _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Release the game host with the SDK.** The optional `leptoskit_game` crate joins the SDK's coordinated release group, so published apps using the `game` feature can resolve its matching version. _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
