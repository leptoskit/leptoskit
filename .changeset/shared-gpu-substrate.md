---
"leptoskit_gpu": minor
"leptoskit_3d": minor
"leptoskit_canvas": minor
"leptoskit_bridge_ffi": minor
---

# Shared leptoskit_gpu substrate & 120 Hz ProMotion surfaces

- Added `crates/leptoskit_gpu`: process-wide `GpuHub`/`GpuDevice` singleton, automatic `RenderTier::{Modern, Compat}` capability probing, opportunistic modern feature negotiation (compute, timestamps, HDR `Rgba16Float`, multiview, BC/ASTC/ETC2, indirect draw), runtime MSAA probing, unified surface configuration and frame acquisition, and device-lost generation tracking + automatic recovery.
- Rewired `leptoskit_3d` and `leptoskit_canvas` onto `leptoskit_gpu`, deleting duplicated platform `wgpu` feature tables, device initialization, and surface alpha-mode logic so 2D canvases and 3D scenes share one GPU device and queue per process.
- Upgraded `NativeScene3d.swift` to prefer 120 Hz ProMotion (`CAFrameRateRange(minimum: 30, maximum: 120, preferred: 120)`) with adaptive `presentsWithTransaction` during live resize for tear-free resizing without steady-state stalls.
