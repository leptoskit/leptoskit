---
"leptoskit": minor
"leptoskit_game": minor
---

# People who stand still are no longer frozen

A `Character` that stands now shifts its weight from one leg to the other, breathes, and looks about. You write nothing for it, and no two people do it together. Feet stay where they are, and all of it fades once someone walks.

```rust
character.set_idle_motion(0.0); // a guard at attention
```

- 1 is what people do unless you say otherwise, less is calmer, and 0 is none.
- `Character::seed` fixes the movements, together with the blinks.
- What a motion moves much itself is left to it. Someone who sits breathes and looks about, but does not shift their weight.
- `BodyNames::{spine, shoulders, neck, head, eyes}` name the bones it moves. A face without bones for its eyes uses the shapes `eyeLookInLeft`, `eyeLookUpLeft`, and so on.
- A leg that is bent to reach its foot now gets it there to a thousandth of a millimetre. It was up to half a millimetre off.
