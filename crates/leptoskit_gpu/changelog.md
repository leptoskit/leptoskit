# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_gpu` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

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
