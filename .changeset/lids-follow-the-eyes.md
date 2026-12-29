---
"leptoskit": minor
"leptoskit_game": minor
---

# Eyelids follow the eyes

Someone who looked down did so with wide open eyes, and seemed to stare. Now the lids of a `Character` go along with its eyes, when its model has bones for the eyes and the shapes `eyeLookDownLeft`, `eyeLookUpLeft`, and the same on the right. There is nothing to call. A blink shuts the eyes wherever they look, and `set_face` still goes on top.

Two things to know about your model:

- **The lids now decide these four shapes, not the clip.** A clip's own lids belong to where its eyes looked, and they may look elsewhere now.
- **Leave the shapes out of the eyeballs.** There they turn the eyes a second time.

The names of shapes may end in `_L` and `_R` as well as in `Left` and `Right`. A model that wrote them the short way did not blink until now, and nothing kept its eyes from opening too wide.
