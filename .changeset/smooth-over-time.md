---
"leptoskit_3d": minor
---

# Hair, nets, and leaves without flicker

Beards, nets, and thatch are thinner than a pixel, so they broke up into dots that flickered whenever the camera moved. In a scene with water, every edge did. Set `PostProcessConfig::anti_aliasing` to `AntiAliasing::OverTime`, and each frame is mixed with the ones before it, which follow the camera and everything that moves: people, faces, props, and water. A picture that stands still ends up as smooth as with 64 samples in every pixel.

It is off by default, and needs `hdr` and `RenderTier::Modern`. Elsewhere, such as with WebGL2, a scene keeps its four samples.

- **`Renderer::cut`** starts over between two views that lie close together. A camera that jumps far does so by itself.
- **`Renderer::render_to_rgba`** draws the finished picture, so with this setting it draws 65 frames.
- **Cut-out textures have smooth edges with four samples as well.** Leaves, hair, and nets with `AlphaMode::Mask` used to be cut pixel by pixel. Scenes that have them look slightly different, unless something shows through their background.

`PostProcessConfig` has a new field, so code that writes it out in full needs `..PostProcessConfig::default()`. A native app needs a host built with this version before its interface sends `Op::SetPostProcess`.
