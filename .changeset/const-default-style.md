---
"leptoskit_yoga": patch
---

# Build the default style from one constant

`Style::default` now copies one constant instead of setting each field. Inside a wasm interpreter, such as the native guest's, one bulk copy costs less than a store per field, and every element builds a default style. In the native benchmark's screen guest, a ticker frame and updating 1,000 cards cost 1.9% fewer host CPU instructions, drag scrolling 2.2%, fling scrolling and creating 1,000 cards 1.5%, and a jump to an unrelated scroll offset 0.6%; mounting the feed costs 0.7% more, in the interpreter's one-time compilation of the changed code.
