---
"leptoskit_3d": patch
---

# A jaw mirrors the neck behind it, not the sky

With an outdoor sky, a thin pale line ran along the edge of a jaw in the shade. Skin mirrors most where you see it from the side, and there it showed the open sky, though the neck is in the way. With `PostProcessConfig::contact_shadows` set, everything shiny now mirrors the sky only where nothing close hides it: skin, wet stone beside a wall, metal things that touch each other.

Smooth things that nothing is close to keep all of their reflections. They lost up to a tenth before, so eyes, water, and metal get a little brighter.

There is nothing to turn on beyond contact shadows. They take 0.12 ms a frame longer at 2560×1440 on an M4, and 11 MB more of the GPU's memory. Without them, every picture stays as it was.
