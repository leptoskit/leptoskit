---
"leptoskit_bridge_ffi": patch
"leptoskit_native": patch
"leptoskit_wasm": minor
---

# Let native apps show as much as they have memory for

A native app no longer stops with a render limit error because a screen holds a lot. These limits are gone:

- 4,096 elements on the screen
- 64 KiB of text and other properties in one element, and 4 MiB in all of them
- 32 MiB of changes waiting to be drawn, and 64 MiB in one update
- 16 MiB of copied screen reader text. Labels past that are now cut short, and the app keeps running.

An app may now use 512 MiB of memory instead of 64 MiB, and run five times as many instructions in one turn. It still stops if it passes either of them, for example when it changes its interface in a loop that never ends.

When Rust plugins answer many calls in a row and each answer changes much of the screen, the platform now draws in between.

A text with more than 65,535 styled spans, or an animation with more than 255 keyframes, no longer stops the app either. On Android, spans with an underline, a link, or a size of their own now keep their colors and weights.

In `leptoskit_wasm`, `MAX_RENDER_ALLOCATED_NODES`, `MAX_NODE_PROPERTY_BYTES`, and `MAX_RENDER_COMMIT_BYTES` are removed, and `MAX_RENDER_WORK` is a `u64`.
