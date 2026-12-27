---
"leptoskit_bridge_ffi": patch
---

# Keep VoiceOver inside a dialog the app draws

An element with `aria_modal(true)` now holds VoiceOver on iOS while it is in sight, and VoiceOver goes to it when it opens. Before, the page behind it could still be read and pressed. On macOS the element now says that it is modal.
