# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Fixes

- **Accents stay with their letters in your own fonts.** Many fonts store `ñ` as an `n` and a tilde. Text drawn on a `Canvas` with such a font had the accent far from its letter at most sizes. It is now over the letter at every size. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_canvas` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_canvas` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Compute vectors, HDR/P3, BVH hit-test, and springs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1394](https://github.com/leptoskit/leptoskit/pull/1394)

- Add `ComputeVectorRenderer` and `compute.wgsl` for Tier-1 `RenderTier::Modern` GPU compute vector path rasterization (16×16 tile binning + 256-level analytic area coverage with `NonZero`/`EvenOdd`, zero CPU tessellation).
- Add wide-gamut Display P3 and extended-range HDR support via `HdrColor`, `Paint::HdrSolid` (additive `LK2D` paint tag `7`), `display_p3_to_linear_srgb` / `linear_srgb_to_display_p3`, and `Renderer::render_to_rgba16f` (`Rgba16Float` scRGB pipeline).
- Add flat 2D BVH `SceneHitIndex` (transform/clip/SDF/path hit-testing and rect queries) and `DamageTracker` (frame dirty-rect tracking and idle-frame skipping).
- Add analytical O(1) `SpringTrack` motion curves and pressure-sensitive, velocity-predicted `InkStrokeBuilder`.

#### Add GPU text engine with glyph atlas and GPU-native Rive

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1392](https://github.com/leptoskit/leptoskit/pull/1392)

- Added a pure-Rust TrueType/OpenType (`SFNT`) font parser (`leptoskit_canvas::font`) supporting `cmap` Format 4/12, `hmtx`, `kern` Format 0 kerning pairs, and simple + recursive composite `glyf` outlines, plus a proportional geometric vector fallback font.
- Added text shaping, kerning, word-boundary wrapping, and alignment (`leptoskit_canvas::text`), `Command::DrawText` / `Scene::draw_text` / `TextStyle` / `FontId`, additive `LK2D` binary wire tag `16`, a 4-row supersampled analytic glyph rasterizer, and a shelf-packed `1024×1024` `R8Unorm` GPU glyph atlas rendered in a single instanced GPU draw call (`vs_glyph`/`fs_glyph`) across Metal, Vulkan, DX12, and WebGL2.
- Upgraded `leptoskit_game` HUD text to render directly on the GPU via `Command::DrawText` and the shared `GpuHub` device, removing post-readback CPU bitmap stamping on the GPU path.
- Added GPU-native Rive vector playback (`leptoskit_rive` `gpu` and `gpu-renderer` features: `Player::render_scene` and `Player::render_to_gpu`) recording Rive commands directly into `leptoskit_canvas::Scene` with all 17 blend modes and zero-copy GPU rendering.

#### Add rich canvas paints, images, blends, glass, and shaders

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1386](https://github.com/leptoskit/leptoskit/pull/1386)

- Added two-point focal radial gradients, sweep (conic) gradients, `TileMode::{Clamp, Repeat, Mirror, Decal}`, affine paint transforms, `ColorSpace::{Srgb, LinearSrgb, Oklab, Oklch}` perceptual ramps, Interleaved Gradient Noise dithering, and Coons patch mesh gradients to `leptoskit_canvas`.
- Added path geometry tools (`Path::squircle`, `Path::superellipse`, `length`, `trim`, `dash`, `simplify`, `transform`, `contains`, `offset`, `boolean`), `StrokeAlignment::{Center, Inner, Outer}`, and dashed strokes (`DashPattern`).
- Added GPU image uploads (`Renderer::upload_image`), `DrawImage` (Nearest, Linear, and 16-tap Catmull-Rom Bicubic filtering, rounded-corner SDF clipping, tint, 9-slice scaling), and `Paint::ImagePattern`.
- Added 10 hardware Porter-Duff blend modes and 15 programmable W3C/CSS separable and HSL blend modes, Dual Kawase `LayerEffect::Blur`, frosted glassmorphism (`BackdropEffect::Blur`), and Apple-style SDF Liquid Glass (`BackdropEffect::LiquidGlass`) with refraction, chromatic dispersion, and Fresnel rim highlights.
- Added sandboxed custom WGSL `RuntimeEffect` shaders statically audited by Naga (zero storage buffers, atomics, workgroup memory, extra bindings, or unbounded loops) with full Metal, Vulkan, DX12, and WebGL2 GLSL ES 3.0 portability.

#### Retained Canvas element, LK2D protocol & WebGL2 portability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1383](https://github.com/leptoskit/leptoskit/pull/1383)

- Add `NativeKind::Canvas`, `Element::canvas(CanvasId)`, and the `Canvas(CanvasId)` component builder (rendering `<canvas data-lk-canvas="id">` on web with accessible `role="img"` / `aria-label` or `aria-hidden` semantics), plus the `canvas` and `canvas-renderer` features on `leptoskit`.
- Add the compact binary `LK2D` retained display-list protocol (`CanvasId`, `PathId`, `ImageId`, `PictureId`, `CanvasOp`, `RetainedCanvas`, `encode_ops`/`decode_ops`) and `CanvasHub` sharing `leptoskit_gpu::GpuHub::global()`.
- Replace storage buffers in `leptoskit_canvas/src/shader.wgsl` with a universal `Rgba32Float` 2D paint texture, switch stencil attachments to `Depth24PlusStencil8` with dynamic `1×`/`4×` MSAA probing, and validate shader translation across MSL, SPIR-V, HLSL, and GLSL ES 3.0 (WebGL2) via `naga`.
- Add a reusable `TessellatorPool` with a collision-free bounded LRU path tessellation cache, hardware `set_scissor_rect` fast-path and culling for axis-aligned rectangular clips, clip-bounded layer texture allocation and compositing, final-pass `StoreOp::Discard` for TBDR GPUs, and render-pass state deduplication.

#### Shared leptoskit_gpu substrate & 120 Hz ProMotion surfaces

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1381](https://github.com/leptoskit/leptoskit/pull/1381)

- Added `crates/leptoskit_gpu`: process-wide `GpuHub`/`GpuDevice` singleton, automatic `RenderTier::{Modern, Compat}` capability probing, opportunistic modern feature negotiation (compute, timestamps, HDR `Rgba16Float`, multiview, BC/ASTC/ETC2, indirect draw), runtime MSAA probing, unified surface configuration and frame acquisition, and device-lost generation tracking + automatic recovery.
- Rewired `leptoskit_3d` and `leptoskit_canvas` onto `leptoskit_gpu`, deleting duplicated platform `wgpu` feature tables, device initialization, and surface alpha-mode logic so 2D canvases and 3D scenes share one GPU device and queue per process.
- Upgraded `NativeScene3d.swift` to prefer 120 Hz ProMotion (`CAFrameRateRange(minimum: 30, maximum: 120, preferred: 120)`) with adaptive `presentsWithTransaction` during live resize for tear-free resizing without steady-state stalls.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Changed

#### No package-specific changes were recorded; `leptoskit_canvas` was updated to 0.4.0 as part of group `release`.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Features

#### A GPU canvas for custom drawing

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #545](https://github.com/leptoskit/leptoskit/pull/545)

The new `leptoskit_canvas` crate draws the kind of graphics no native widget offers, such as charts, progress rings, and cards with soft shadows and gradients. You describe the drawing as a `Scene`, an ordered list of commands in the style of React Native Skia, and its renderer draws it on the GPU with wgpu (Metal on Apple platforms, Vulkan on Linux and Android, Direct3D 12 on Windows, and WebGPU in the browser).

A scene can fill rectangles with a radius per corner and an optional border, cast CSS-style box shadows, paint with solid colours or linear and radial gradients, fill vector paths with the non-zero or even-odd rule, stroke them with caps and joins, and nest clips, transforms, and layers drawn at an opacity. Edges stay smooth at any scale. A scene is plain data, so a Wasm guest can build one and send it to its host, and the renderer bounds every value before drawing, so a scene from untrusted code cannot make the host allocate without limit.

The crate is standalone in this release: no component uses it yet. `render_to_rgba` draws a scene offscreen and returns its pixels, which suits tests and generated images.
