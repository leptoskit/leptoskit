# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_rive` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Changed

- **No package-specific changes were recorded; `leptoskit_rive` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_rive` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Add GPU text engine with glyph atlas and GPU-native Rive

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1392](https://github.com/leptoskit/leptoskit/pull/1392)

- Added a pure-Rust TrueType/OpenType (`SFNT`) font parser (`leptoskit_canvas::font`) supporting `cmap` Format 4/12, `hmtx`, `kern` Format 0 kerning pairs, and simple + recursive composite `glyf` outlines, plus a proportional geometric vector fallback font.
- Added text shaping, kerning, word-boundary wrapping, and alignment (`leptoskit_canvas::text`), `Command::DrawText` / `Scene::draw_text` / `TextStyle` / `FontId`, additive `LK2D` binary wire tag `16`, a 4-row supersampled analytic glyph rasterizer, and a shelf-packed `1024×1024` `R8Unorm` GPU glyph atlas rendered in a single instanced GPU draw call (`vs_glyph`/`fs_glyph`) across Metal, Vulkan, DX12, and WebGL2.
- Upgraded `leptoskit_game` HUD text to render directly on the GPU via `Command::DrawText` and the shared `GpuHub` device, removing post-readback CPU bitmap stamping on the GPU path.
- Added GPU-native Rive vector playback (`leptoskit_rive` `gpu` and `gpu-renderer` features: `Player::render_scene` and `Player::render_to_gpu`) recording Rive commands directly into `leptoskit_canvas::Scene` with all 17 blend modes and zero-copy GPU rendering.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Changed

#### No package-specific changes were recorded; `leptoskit_rive` was updated to 0.4.0 as part of group `release`.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_rive: Rive playback

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_rive` plays Rive animations that ship inside the app: it checks a `.riv` file before loading it, picks one animation or state machine to run, and sends typed state-machine inputs (booleans, numbers, and triggers) so an animation can react to the interface.

The shared `Rive` component uses it on the web through the `web` feature and on macOS, iOS, Android, Linux, and Windows through the `native` feature; the terminal has no Rive playback. Native playback draws vector scenes only and rejects files that use images, fonts, text, layout, scripts, or audio. It never fetches anything over the network, and it should only load files you trust.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
