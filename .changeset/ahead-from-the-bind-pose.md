---
"leptoskit": minor
"leptoskit_3d": minor
"leptoskit_game": minor
---

# Characters saved sitting down can look up

A model may be saved in any pose, such as sitting bent over some work. A `Character` took that pose for upright and looking ahead. So someone who sat with their head down kept it down when you told them to look at a person in front of them.

What counts now is the pose the model had when its skin was put on it. The front of the head and the eyes, the soles of the feet, and the height of the hips are all measured there. Models that are saved the way they were made, which is nearly all, move exactly as before.

- **`Motion::anchored()`** keeps the body where the clip has it in the file. Use it for someone who sits on a bench or holds a tool that is in the same file. Without it, a motion puts the hips over the character's place and turns them to face ahead. A clip that never moves the hips is anchored by itself.
- **`Asset::bind_pose()`** in `leptoskit_3d` says where each part of a model was when its skin was put on.
