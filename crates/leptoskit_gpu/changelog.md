# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Fixes

#### Everything around the camera casts a shadow

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

With shadow maps on (`Op::SetShadows`), a 3D scene is now shaded by what stands behind the camera and beside it, not only by what is in view. A post behind the player lays its shadow across the ground ahead, and shadows no longer appear and vanish as the camera turns. Models and skinned characters out of view cast the pose they are in.

- **Leaves and lace cast their holes.** A model whose material cuts it out (`MASK` alpha mode) used to cast its whole card.
- **Shadows start at the foot of what casts them,** and level ground no longer needs a bias to stay clean, at any height of the sun. `ShadowConfig::depth_bias` and `normal_bias` are now extra offsets in metres and both default to 0. Take out values you set to hide speckles.
- **Shadow edges hold still** while the camera moves. They used to crawl.
- **A model can leave its shadow out:** `Op::SetShadow` now also covers shadow maps.
- **`ShadowConfig::resolution` keeps the size you give,** rounded up to a multiple of 256. 1536 used to become 2048.
- **Shadows cost less.** On an Apple M4, a scene of 1.5 million triangles at 1920×1080 pays less than half of what it did. A scene that is lit by lamps and has no shadows no longer pays for them at all.

- **Turning shadows on holds no frame up.** Their shaders compile on another thread, and a scene that is on screen goes on as it was until they are done: about a second the first time an app runs, and a few frames after that. `World::needs_frame` stays true meanwhile. A scene's first frame, and `Renderer::render_to_rgba`, wait for them. In a browser they are made in the frame that first needs them.

`FrameStats` has `shadow_draws` and `shadow_triangles`, and `CsmCascades` has `texels` and `to_light`. Code that writes either struct out in full needs the new fields.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_gpu` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_gpu` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Shared leptoskit_gpu substrate & 120 Hz ProMotion surfaces

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1381](https://github.com/leptoskit/leptoskit/pull/1381)

- Added `crates/leptoskit_gpu`: process-wide `GpuHub`/`GpuDevice` singleton, automatic `RenderTier::{Modern, Compat}` capability probing, opportunistic modern feature negotiation (compute, timestamps, HDR `Rgba16Float`, multiview, BC/ASTC/ETC2, indirect draw), runtime MSAA probing, unified surface configuration and frame acquisition, and device-lost generation tracking + automatic recovery.
- Rewired `leptoskit_3d` and `leptoskit_canvas` onto `leptoskit_gpu`, deleting duplicated platform `wgpu` feature tables, device initialization, and surface alpha-mode logic so 2D canvases and 3D scenes share one GPU device and queue per process.
- Upgraded `NativeScene3d.swift` to prefer 120 Hz ProMotion (`CAFrameRateRange(minimum: 30, maximum: 120, preferred: 120)`) with adaptive `presentsWithTransaction` during live resize for tear-free resizing without steady-state stalls.

### Fixes

#### Zero-alloc 3D frames, SAH-BVH raycast, and XR multiview

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1397](https://github.com/leptoskit/leptoskit/pull/1397)

- Eliminate per-frame heap allocations, `ModelState` cloning, and per-frame `globals`/`background` GPU bind-group and uniform buffer creation in `leptoskit_3d::Renderer`, and deduplicate material, morph, vertex, and index buffer bindings across draw calls.
- Add a compact 32-byte flat 8-bin SAH-BVH (`MeshBvh`) built once per primitive at glTF load time for fast local-space rigid raycasting, plus `World::raycast`.
- Add hardware single-pass stereo `TargetColor::Multiview` (using `wgpu::Features::MULTIVIEW` with automatic fallback to two-pass `Layers`), negotiate `max_multiview_view_count` in `leptoskit_gpu`, fix `openxr_vulkan` `MULTIVIEW` device enablement, and submit `XR_KHR_composition_layer_depth` stereo depth swapchains.
- Eliminate per-row depth conversion allocations in `leptoskit_xr::FrameTextures` and expose zero-copy external camera/depth `wgpu::TextureView` adoption hooks.
