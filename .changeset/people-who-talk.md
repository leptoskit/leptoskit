---
"leptoskit": minor
"leptoskit_game": minor
---

# People's lips follow what they say

A `Character` could smile, blink, and look at you, but a voice came from a still mouth. Now their lips, jaw, and brows go along with a recording:

```rust
// Once, where the line is loaded.
let line = Arc::new(Speech::new(&voice, &letters));

// In the step in which the sound starts.
character.say(&line);
```

`letters` says when each character of the text is said, as services that make voices from text give it with the sound. Lips meet for every _m_, _b_, and _p_, are round for _two_, and open further when someone speaks up. Without letters, the jaw follows how loud the voice is.

`say_from` keeps the lips with a sound that starts late or stops to load, `hush` interrupts someone, and `saying` tells where in the line they are. The model needs the mouth shapes that ARKit names, `jawOpen` first of all.
