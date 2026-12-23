---
"leptoskit_appkit": patch
"leptoskit_bridge_ffi": patch
---

# The caret stays while typing on a Mac

On macOS the caret jumped to the end of a field when the app replaced its text, as when a letter in the middle is corrected in a field that groups digits. It now stays before the same text as it was, or as far along as the new text reaches, as on every other platform.

In a Rust app that hosts `leptoskit_appkit` itself, the keyboard also goes back to what had it when a `Popover` closes, and a text field gets its caret back with it.
