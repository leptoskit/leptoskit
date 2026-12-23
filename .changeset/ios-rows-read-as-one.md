---
"leptoskit_bridge_ffi": patch
---

# Read a labelled row out loud when its parts are hidden on iOS

A row with an `aria_label` whose parts are all `aria_hidden` was silent in VoiceOver. It is now read once, by its label. A labelled group with parts to read stays a group. A scroll view also moves back when what it holds gets shorter than where it had scrolled to, instead of showing empty space until the next touch.
