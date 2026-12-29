---
"leptoskit": patch
"leptoskit_game": patch
"leptoskit_3d": patch
---

# 3D scenes draw in two thirds of the time

Every surface was drawn with one shader that could do everything: clear coat, sheen, glass, skin, toon, and print. Code like that slows a GPU down even where it never runs. Now each surface gets the smallest shader that has what its material uses. On an Apple M2 Max at 2560×1440, an outdoor scene that took 11.4 ms draws in 7.8 ms, and no pixel changes by more than 1 of 255. There is nothing to set.

A frame also no longer waits when something new comes into a scene that is already on screen. Ground used to hold one frame for up to a second while its shader was compiled. That now happens in the background: a surface with a clear coat is drawn without it until its own shader is ready, and ground appears a moment late. In a browser, where there are no threads, such a frame still waits.

An app's first frame is ready sooner on a desktop. With WebGL2, a page is about 0.1 s slower to start.
