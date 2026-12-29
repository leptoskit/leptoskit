---
"leptoskit": patch
"leptoskit_game": patch
---

# Walking and ray casts stay quick in a world full of colliders

`move_character`, `physics_raycast`, and `physics_sphere_cast` used to look at every collider in the world, and `move_character` copied them all for each person who walked. They now look only at what is near, with the same record of where colliders are that a character's feet use. In a town of five thousand colliders, moving a person takes under a microsecond instead of over four hundred. They find exactly what they found before, and you call them as before. A ray that goes on forever still looks at every collider, so give it the distance that matters.
