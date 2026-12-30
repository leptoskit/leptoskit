---
"leptoskit_3d": patch
---

# Light gets in under a body again

With contact shadows, the ground under an animal's belly could lose more than a third of the light that it should keep. The body and the ground behind it were taken for one thing, solid all the way back. Now light comes in from behind and from the sides, and the ground gets its share of the sky to within 0.10 of what ray tracing finds.

Three more things are closer to the truth:

- **Bare ground** keeps all of its light, however flat you see it. It used to lose up to 8%.
- **Corners, folds, and hands that hold something** get a little darker, since they were too bright.
- **Thin things before a wall**, such as twigs and bars, darken it less.

`ContactShadows` has the same settings as before, and costs the same.
