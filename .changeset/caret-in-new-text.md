---
"leptoskit_android": patch
"leptoskit_gtk": patch
"leptoskit_native": minor
"leptoskit_tui": patch
"leptoskit_web": patch
"leptoskit_windows": patch
---

# The caret stays at the text being typed

When your app replaces the text of a field someone is typing in, the caret now stays before the same text as it was. A field that groups the digits of a number keeps the caret at the digit just typed, and picking a suggestion puts it behind the suggestion. On Linux, Windows and in the terminal, and in a Rust app that hosts `leptoskit_android` itself, the caret kept its old distance from the start: typing 12345 into a field that shows 12,345 gave 12,354. On the web it jumped to the end, also when the person was correcting a letter in the middle. Generated Mac, iOS and Android apps already did this.

A backend of your own can use the same rule: `leptoskit_native::caret_in_new_text`.
