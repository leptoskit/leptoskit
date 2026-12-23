---
"leptoskit_android": patch
"leptoskit_appkit": patch
"leptoskit_bridge_ffi": patch
---

# Readable plain controls on the Mac

A `TextInput`, `TextArea` or `Button` without a background of its own took the text color of the page but kept the fill of the system's theme. On a dark page under the light theme that was white text on white. On macOS such a control now takes the theme that suits its text: the dark one for light text, and the light one for dark text. A color that shows on either changes nothing. The color of selected text follows too, also in a field that has a background. A plain `Button` of a generated Mac app now shows its title in the app's text color.

In a Rust app that hosts `leptoskit_android` itself, the fill of a plain `Button` suits its text in the same way.

On iPhone and iPad the text cursor now stays in place when the app replaces a letter and its separate accent with one accented letter, or the other way round.
