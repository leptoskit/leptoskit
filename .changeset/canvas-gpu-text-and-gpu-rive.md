---
"leptoskit_canvas": minor
"leptoskit_game": minor
"leptoskit_rive": minor
---

# Add GPU text engine with glyph atlas and GPU-native Rive

- Added a pure-Rust TrueType/OpenType (`SFNT`) font parser (`leptoskit_canvas::font`) supporting `cmap` Format 4/12, `hmtx`, `kern` Format 0 kerning pairs, and simple + recursive composite `glyf` outlines, plus a proportional geometric vector fallback font.
- Added text shaping, kerning, word-boundary wrapping, and alignment (`leptoskit_canvas::text`), `Command::DrawText` / `Scene::draw_text` / `TextStyle` / `FontId`, additive `LK2D` binary wire tag `16`, a 4-row supersampled analytic glyph rasterizer, and a shelf-packed `1024×1024` `R8Unorm` GPU glyph atlas rendered in a single instanced GPU draw call (`vs_glyph`/`fs_glyph`) across Metal, Vulkan, DX12, and WebGL2.
- Upgraded `leptoskit_game` HUD text to render directly on the GPU via `Command::DrawText` and the shared `GpuHub` device, removing post-readback CPU bitmap stamping on the GPU path.
- Added GPU-native Rive vector playback (`leptoskit_rive` `gpu` and `gpu-renderer` features: `Player::render_scene` and `Player::render_to_gpu`) recording Rive commands directly into `leptoskit_canvas::Scene` with all 17 blend modes and zero-copy GPU rendering.
