---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Textures in 3D scenes stay sharp, bright, and full from afar

Every textured model looks a little different, and closer to what its artist made:

- Ground and walls seen at a low angle stay sharp instead of smearing.
- Fine patterns keep their brightness from afar. They used to get darker.
- Leaves, nets, hair, and other cut-out textures keep their fullness from afar, and have no dark edges.
- Glossy bumps don't sparkle or turn into mirrors when they are too small to see.
- Normal maps with two channels (BC5) work. They used to draw black. GPUs that can't read BC5 get them unpacked. Models without tangents make them from the texture coordinates that the normal map uses.
- Colours in KTX2 files are read as sRGB even if the file is labelled as linear, so they match the same picture in a PNG.

If you compare pictures of your scenes in tests, expect every textured one to change once.

A texture the GPU can't read, such as BC7 on a phone, used to draw as black or as noise. Now its material draws in its own colour, the log names the texture, and `FrameStats::unreadable_textures` counts it. Code that builds a `FrameStats` with every field needs the new one.

The engine uses the mips in a KTX2 file as they are. The [3D guide](https://leptoskit.dev/docs/3d-scenes#textures) says what the tool that writes them has to do.
