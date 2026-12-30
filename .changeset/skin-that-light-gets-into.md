---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Skin lets light in, in 3D scenes

Skin no longer looks like painted clay. Light gets into it, spreads, and comes out again close by, red the furthest: pores look softer, the edge of shade is warm, and ears glow with the sun behind them. Wax and milk work the same way.

A glTF file asks for it with the draft extension `KHR_materials_scatter` in a `KHR_materials_volume`. It works with WebGPU and WebGL2, and materials without it cost what they did.

`ProceduralMaterial::subsurface` now takes a third number, how far the light spreads in metres, and no longer adds light that was never there. For skin, write `.subsurface(0.6, [1.0, 0.35, 0.2], 0.001)`.
