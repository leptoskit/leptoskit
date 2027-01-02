---
"leptoskit": minor
"leptoskit_3d": minor
"leptoskit_game": minor
---

# Shapes of clothes are drawn from any distance

A long wrapper has morph targets that open it where a knee comes forward, and the clips move them with the legs. A `Character` treated them like the shapes of a face: from three metres on they competed for twelve places, and far away none was drawn. The wrapper closed, and the legs came through.

Now a shape that moves the head less than everything else is drawn at the weight the clip gives it for as long as its model is, whatever `BodyNames::faintest_shape` says. It takes none of the twelve places. There is nothing to set.

`Asset::morph_reach(part)` says how far each morph target moves what hangs from a part, and how far it moves the rest.
