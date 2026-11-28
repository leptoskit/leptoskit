---
"leptoskit_3d": patch
---

# Transparent scenes show the views behind them on iOS and macOS

A scene with `Backdrop::Transparent` drew over solid black in a `CAMetalLayer`. wgpu lists only `Opaque` and `PostMultiplied` for one; the surface asked for premultiplied or inherited alpha, found neither, and wgpu fell back to opaque, which switches the layer's `isOpaque` on so the compositor drops the alpha the scene writes. Metal surfaces now take `PostMultiplied`, the mode wgpu draws as a non-opaque layer, so empty pixels and the room around a model show the page, the camera, or the views behind. Scenes with a colour or camera backdrop are unchanged: every pixel they write is opaque. Android's transparent `TextureView` and the browser's canvas already composite this way.
