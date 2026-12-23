---
"leptoskit_android": patch
"leptoskit_appkit": patch
"leptoskit_aria": patch
"leptoskit_bridge_ffi": patch
"leptoskit_cli": patch
"leptoskit_windows": patch
---

# `ComboBox` works on Windows and Android

The list of a `ComboBox` took the keyboard away from its field on Windows and Android. On Windows it closed as soon as it opened, and on Android the field could not be typed in while it showed. Typing now goes on while the list is open, and the arrow keys, Enter and Escape work, on Android with a keyboard connected.

This holds for any `Popover` whose `initial_focus` names an element outside it: focus stays with that element. A press elsewhere still asks to close it, and so does going to another app on Windows and the Back gesture on Android.
