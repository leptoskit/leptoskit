---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Know when everything in a game's picture is there

The first time a computer draws a kind of surface, it is drawn more simply for a moment, or comes in late. `RenderStats::waiting` now says how many parts of the picture that is true of. Keep your loading screen up until it is 0, and players see the whole place at once. Scenes outside a game have the same number in `FrameStats::waiting`, which also counts models that are still loading.
