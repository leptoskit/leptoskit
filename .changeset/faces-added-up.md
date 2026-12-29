---
"leptoskit": patch
"leptoskit_3d": patch
---

# A face with every shape at work is quick to draw

The GPU used to work out each morph target for each vertex of a face, and again for its shadow. A model with four or more of them at work is now added up once a frame instead, and the GPU draws it as if it had one. On an Apple M4, a recorded face of 57 shapes on a head of 4,600 vertices took more than 300 µs of GPU time. Now it takes 4 µs, and about 80 µs on the CPU. The pictures are the same.
