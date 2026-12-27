---
"leptoskit_bridge_ffi": minor
"leptoskit_cli": patch
---

# Android apps show ColorPicker

A `ColorPicker` was blank in generated Android apps. It is now a button in the app's colour that opens a palette, with a field for any other `#rrggbb`. TalkBack says its label and its colour. Generated Android projects ship one more Kotlin file, `NativeColorButton.kt`.
