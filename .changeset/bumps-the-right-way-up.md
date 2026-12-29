---
"leptoskit": patch
"leptoskit_game": patch
"leptoskit_3d": patch
---

# Bumps in 3D scenes are the right way up

Normal maps were read upside down on models whose files have no tangents, which is how Blender exports them unless you ask for tangents. Pores looked like pimples in light from above or below, and wrinkles bent the wrong way. Models with tangents were right, and don't change.

The same models turn their brushed grain (`KHR_materials_anisotropy`) the way glTF says, instead of the opposite way.

If you turned a normal map's green channel over to work around this, turn it back.
