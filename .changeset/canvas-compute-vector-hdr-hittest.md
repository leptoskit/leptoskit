---
leptoskit_canvas: minor
---

# Compute vectors, HDR/P3, BVH hit-test, and springs

- Add `ComputeVectorRenderer` and `compute.wgsl` for Tier-1 `RenderTier::Modern` GPU compute vector path rasterization (16×16 tile binning + 256-level analytic area coverage with `NonZero`/`EvenOdd`, zero CPU tessellation).
- Add wide-gamut Display P3 and extended-range HDR support via `HdrColor`, `Paint::HdrSolid` (additive `LK2D` paint tag `7`), `display_p3_to_linear_srgb` / `linear_srgb_to_display_p3`, and `Renderer::render_to_rgba16f` (`Rgba16Float` scRGB pipeline).
- Add flat 2D BVH `SceneHitIndex` (transform/clip/SDF/path hit-testing and rect queries) and `DamageTracker` (frame dirty-rect tracking and idle-frame skipping).
- Add analytical O(1) `SpringTrack` motion curves and pressure-sensitive, velocity-predicted `InkStrokeBuilder`.
