---
"leptoskit_3d": minor
---

# Models take less memory

A morph target moves a brow or a lip, but a model kept a number for every other vertex as well, and all of them were zero. Now only what moves is kept. A face with 52 shapes takes 5.3 MB and not 35.3, and looks the same to the last bit. Adding its shapes up takes half as long, too.

Models with few shapes or none take a quarter to almost half less, since what the ink line and the second four bones of a skin need is only kept where it says something new.

`Asset::reloadable` goes further. It takes a closure that loads the model, and lets go of the triangles once they are on the GPU. They are loaded again if a ray comes near, or another GPU asks. Use it for scenery that nobody picks.
