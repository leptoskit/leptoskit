---
"leptoskit_3d": patch
---

# Draw no shadows for what a reflection can't show

With water's planar reflection or a second eye, each shadow map drew everything that could fall on any part of it, far behind the camera too. It now draws only what can shade something that one of the views sees. In a scene with many trees beside water that halves the triangles in the shadow maps, and a frame takes 0.7 to 1 ms less on an M4 at 2560×1440. The picture stays the same.
