---
leptoskit_3d: minor
---

# 3D render graph, HDR bloom/AgX, CSM, and Clustered Forward+

- Add a declarative `RenderGraph` with topological ordering, dead-pass culling, lifetime interval coloring for transient GPU texture aliasing (`TransientTexturePool`), and hardware `GpuTimestampProfiler` (`TIMESTAMP_QUERY`) support.
- Add an `Rgba16Float` HDR post-processing pipeline (`HdrPostProcessor`) with Dual-Kawase bloom (Karis firefly suppression + soft-knee threshold), 64-bin GPU log-luminance histogram auto-exposure, and filmic tonemapping (`ToneMapper::{PbrNeutral, AgX, AcesFitted, Reinhard}`).
- Add 4-cascade texel-snapped directional Cascaded Shadow Maps (`ShadowConfig`, Practical Split Scheme, 9-tap Vogel-disk PCF/PCSS with cascade blending) and a 16-tile local spotlight shadow atlas.
- Add 3D Clustered Forward+ GPU compute light culling (`16×9×24` frustum clusters, up to 1,024 dynamic `Point`, `Spot`, and `AreaRect` lights) wired cleanly into `RenderTier::Modern` while keeping `RenderTier::Compat` / WebGL2 on the zero-alloc single-pass path.
- Add pure-Rust Radiance `.hdr` (RLE + raw RGBE) and uncompressed OpenEXR v2 loaders (`HdrImage`), GPU compute GGX cubemap prefiltering (`IblBaker`, `BakedEnvironment`), and live spherical-harmonic `EnvironmentProbe` updates over additive `LK3D` protocol ops (`30..=33`).
