---
"leptoskit_bridge_ffi": patch
"leptoskit_appkit": patch
---

# Reach views that come later with Tab on macOS

AppKit works out where the Tab key goes once, as a window opens. In a Mac app everything the app showed after that, such as the next page, a field that a choice brings up, or a dialog's changed content, could be out of the keyboard's reach. The order now follows what the window shows.
