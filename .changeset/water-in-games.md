---
"leptoskit_3d": minor
"leptoskit_game": minor
---

# Water in a game's world

Insert a `Water` in a game's world and it is drawn with the 3D scene, in the window, in a browser, and in `GameRenderer3d::render_frame`, and moves on the game's clock. A game without water does no more work than before.

`Water::default` mirrors the scene's sky, and `Water::under` a picture of one, for a scene that has none. Neither needs a GPU, so a game can fill a creek before it has a window. `Renderer::render_to_rgba_with_water` draws water to pixels in memory, and `Renderer::can_draw_water` says whether the camera is where water can be drawn. Waves now carry on when the size of the picture changes.

Without HDR, water now has the exposure and the tone curve of the rest of the picture. It had neither before, so its brightness did not match what stood beside it.
