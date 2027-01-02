---
"leptoskit_3d": patch
---

# The sun no longer shines through a face

With the sun behind a head, thin bright lines and specks showed on its shaded side: along the nose, in the nostrils, and at the corners of the mouth. They are gone. The same happened to anything round in front of something thick, wherever the sun just grazed it, and most of all in a coarse shadow map.

There is nothing to turn on, and flat things look as they did.

Braids and other thin things can still let specks of sun through when the shadow map is coarser than they are. For a close shot of a face, bring the first map to it:

```rust
// The face is 5 m from the camera, whose near plane is at 0.1 m.
let shadows = ShadowConfig::default().with_first_map_to(5.5, 0.1);
```
