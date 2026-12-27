---
"leptoskit_appkit": patch
"leptoskit_bridge_ffi": patch
---

# The caret stays while typing on a Mac

On macOS the caret of a `TextArea` jumped to the end when the app replaced its text, and that of a `TextInput` kept its old distance from the start, so typing 12345 into a field that shows 12,345 gave 12,354. It now stays before the same text as it was, or as far along as the new text reaches, as on every other platform.

In a Rust app that hosts `leptoskit_appkit` itself, the keyboard also goes back to what had it when a `Popover` closes, and a text field gets its caret back with it.
