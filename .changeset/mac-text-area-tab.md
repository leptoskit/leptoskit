---
"leptoskit_bridge_ffi": patch
"leptoskit_appkit": patch
---

# Leave a text area with Tab on macOS

Tab in a `TextArea` of a Mac app typed a tab character, so the keyboard couldn't get past the field with the keys that work everywhere else. Tab now goes to the next control and Shift+Tab to the one before, as on the web, Linux and Windows. Option+Tab still types a tab.
