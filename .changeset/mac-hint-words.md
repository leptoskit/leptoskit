---
"leptoskit_bridge_ffi": patch
"leptoskit_appkit": patch
---

# Read a hint out on macOS when it opens

A `Tooltip` that opened on macOS was silent for a person with VoiceOver: nothing in a hint takes focus, so VoiceOver never came to its words. It now says them when the hint opens, as the screen readers on iOS, Android, Windows and Linux do.
