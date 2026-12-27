---
"leptoskit_native": minor
"leptoskit_web": patch
"leptoskit_gtk": patch
"leptoskit_windows": patch
"leptoskit_appkit": patch
"leptoskit_uikit": patch
"leptoskit_android": patch
"leptoskit_tui": patch
"leptoskit_bridge_ffi": patch
"leptoskit_platform_harmonyos": patch
"leptoskit_cli": patch
---

# Keep typed text in fields without a value

A text field that you give no `value` now keeps what the person types on every platform. Before, it lost each letter on the web, in the terminal, and on Linux and Windows as soon as the app redrew the screen, for example to show how many letters were typed. Generated iOS, Android, and macOS apps lost the text when anything else about the field changed.

A field with a `value` works as before: it goes back to the value you render. When you take the value away, the field empties once and then belongs to the person typing in it.

`NumberInput` now takes typed numbers in the terminal, where only the Up and Down keys worked, and it shows its value and reports changes on Windows, where it did neither. `NativeKind::is_text_field` tells a backend which kinds a person types into.

On HarmonyOS, submitting a field without a `value` now sends the text in it instead of nothing.

Backends can ask `NativeProps::field_text` and `NativeProps::field_text_after` what to write into a field.
