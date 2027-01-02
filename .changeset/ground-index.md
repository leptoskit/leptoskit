---
"leptoskit": patch
"leptoskit_game": patch
---

# Feet find the ground quickly in a world full of colliders

A `Character` that holds its feet to the ground used to look at every collider in the world on every fixed step. The game now remembers where the colliders are and takes in only the ones that moved, changed, came, or went, so a town of five thousand costs about as much as a yard with fifty. Feet stand exactly where they did before.
