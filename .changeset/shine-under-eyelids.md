---
"leptoskit": patch
"leptoskit_game": patch
"leptoskit_3d": patch
---

# Eyes in shade no longer shine too much

3D scenes now read `specularTexture` in `KHR_materials_specular`: its alpha says how strongly each part of a surface reflects, times `specularFactor`. Eyes that carry the shade of brow and lid there no longer mirror sky that the lids hide.

It has to show the same picture as the material's occlusion or metallic-roughness texture, with the same texture coordinates. Another one is left out, as before, and the log now says so. Materials without it draw exactly as before.
