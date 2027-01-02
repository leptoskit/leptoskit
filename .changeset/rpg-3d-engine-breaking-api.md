---
"leptoskit_3d": major
"leptoskit_game": major
"leptoskit_cli": patch
---

# Real-time 3D rendering, characters, water, and game hosts

`leptoskit_3d` and `leptoskit_game` add real-time desktop (`GameWindow`) and browser (`GameCanvas`) hosts, animated characters with foot placement, facial morphs, speech, eye gaze, and hand IK, interactive water with wakes and buoyancy, physical sky, environment probes, local exposure, AgX tone mapping, contact shadows, reloadable assets, and GPU/CPU performance optimizations. `leptoskit_cli` updates its bundled game-host skill reference.

**Breaking Rust API changes (`leptoskit_3d`).** `ProceduralMaterial::subsurface` now takes a third `depth: f32` argument, and `Ktx2Format::from_vk_format` is no longer `const`. New variants were added to `gltf::LoadError`, `ktx2::Ktx2Format`, `protocol::Backdrop`, `protocol::Op`, and `protocol::ToneMapper`. Struct literals or exhaustive patterns on `Asset`, `CsmCascades`, `PostProcessConfig`, `ShadowConfig`, `FrameStats`, and `gltf::json` structs (`Animation`, `Image`, `Material`, `MaterialExtensions`, `MaterialSpecular`, `MaterialVolume`) should use `Default::default()` / `..`.

**Breaking Rust API changes (`leptoskit_game`).** Removed `hierarchy::propagate_transforms`, `sim::post`, and `sim::clear_posts` (use `GameApp::sender` / `RunningGame::sender` or `GameSender` instead). New variants/fields were added to `Error`, `ecs::schedule::Stage`, `physics::PhysicsRaycastHit`, and `render3d::Render3dSettings`.
