---
"leptoskit_bridge_ffi": patch
---

# Survive a Mac field that gets the keyboard off screen

AppKit's password autofill looks at a text field a moment after it got the keyboard. When the field's window was closed by then, or not shown yet, AppKit could raise an exception that ended the app.
