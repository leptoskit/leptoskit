---
"leptoskit_3d": patch
---

# Keep thin twigs dark while the camera moves

With `AntiAliasing::OverTime`, dark twigs about a pixel wide in front of a bright sky turned pale and broke up while the camera moved, and came back when it stopped. They now keep about four fifths of what is dark of them at rest, where they lost half of it, and edges are smoother in motion everywhere. It costs about 0.13 ms a frame at 2560×1440 on an M4.
