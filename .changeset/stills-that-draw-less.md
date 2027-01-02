---
"leptoskit_3d": minor
---

# Stills and still scenes draw less

A picture from `render_to_rgba` is made of 65 frames, and each of them drew every shadow map, the bloom, and the tone curve again, though nothing in the scene moves and only the last one is seen. Now shadow maps are drawn once, and what only the eye needs comes at the end. A scene with four fine cascades and bloom takes less than half as long, and every pixel is the same as before.

The same goes for frames on a screen: a shadow map is drawn again only if something in it moved, or the light or the camera did. `FrameStats::shadow_maps` says how many a frame drew.

Scenes without shadows or bloom gain little, because the scene itself still has to be drawn 65 times.

`ComputeSkinner` can now deform several models in one command encoder. All of them used to get the numbers of the last one.
