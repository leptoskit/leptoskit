---
"leptoskit_3d": patch
---

# The mesh shader is made of modules

The shader that draws 3D models is now joined from separate WGSL modules for each way of drawing: plain, with shadow maps and many lights, and for both eyes of a headset at once. Before, the last two were made by replacing text in the first, so a small edit could break them without a word. Pictures look the same, and `forward_plus_shader_source` and `multiview_shader_source` still return the whole shader.
