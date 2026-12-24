---
"leptoskit_bridge_ffi": patch
---

# Select on iOS and macOS says and shows what is chosen

VoiceOver on iOS said only the label of a `Select`, never the chosen option. It now says both. The menu names the groups of the options on iOS and macOS.

On macOS a `Select` without a value showed its first option as if the app had chosen it, let a person pick options that are off, and dropped the first of two options with the same label. It now shows the placeholder until the app has a value.
