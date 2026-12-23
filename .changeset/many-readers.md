---
"leptoskit_native": patch
"leptoskit_reactive": patch
---

# Keep screens with hundreds of lists fast

When many lists, conditions, or labels follow one signal, updating them now takes time in proportion to how many there are. Each of them used to look through all the others, so a press that changed a dashboard of 256 widgets took over a second, and then stopped the app because it ran out of its instruction budget. The same press now takes a sixth of the time, and one on 1,024 widgets a seventeenth.

`leptoskit_reactive::graph::SourceSet` keeps the sources of a custom subscriber, each once.
