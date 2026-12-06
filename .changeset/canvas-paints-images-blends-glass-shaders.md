---
"leptoskit_canvas": minor
---

# Add rich canvas paints, images, blends, glass, and shaders

- Added two-point focal radial gradients, sweep (conic) gradients, `TileMode::{Clamp, Repeat, Mirror, Decal}`, affine paint transforms, `ColorSpace::{Srgb, LinearSrgb, Oklab, Oklch}` perceptual ramps, Interleaved Gradient Noise dithering, and Coons patch mesh gradients to `leptoskit_canvas`.
- Added path geometry tools (`Path::squircle`, `Path::superellipse`, `length`, `trim`, `dash`, `simplify`, `transform`, `contains`, `offset`, `boolean`), `StrokeAlignment::{Center, Inner, Outer}`, and dashed strokes (`DashPattern`).
- Added GPU image uploads (`Renderer::upload_image`), `DrawImage` (Nearest, Linear, and 16-tap Catmull-Rom Bicubic filtering, rounded-corner SDF clipping, tint, 9-slice scaling), and `Paint::ImagePattern`.
- Added 10 hardware Porter-Duff blend modes and 15 programmable W3C/CSS separable and HSL blend modes, Dual Kawase `LayerEffect::Blur`, frosted glassmorphism (`BackdropEffect::Blur`), and Apple-style SDF Liquid Glass (`BackdropEffect::LiquidGlass`) with refraction, chromatic dispersion, and Fresnel rim highlights.
- Added sandboxed custom WGSL `RuntimeEffect` shaders statically audited by Naga (zero storage buffers, atomics, workgroup memory, extra bindings, or unbounded loops) with full Metal, Vulkan, DX12, and WebGL2 GLSL ES 3.0 portability.
