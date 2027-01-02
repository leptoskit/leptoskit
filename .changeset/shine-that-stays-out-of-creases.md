---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Creases in 3D scenes no longer glow

Faces, cloth, and earth look less like plastic:

- Creases don't reflect sky that they can't see. Models with an occlusion map lose the pale lines around nostrils, lips, and folds.
- The sun and lamps no longer light the bumps of a normal map on the side that faces away from them, which left white specks along edges.
- `KHR_materials_specular`'s `specularFactor` now scales reflections at every angle, as glTF says it should. It used to have no effect at a glancing angle, so dry ground in low sun shone white. Point, spot, and area lights follow it too, as well as `specularColorFactor`, the index of refraction, and transmission. They used to ignore all four.

Materials without a normal map, an occlusion map, or one of these extensions draw exactly as before. If you compare pictures of your scenes in tests, expect the others to change once.
