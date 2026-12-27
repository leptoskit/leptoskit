---
"leptoskit_aria": patch
"leptoskit_bridge_ffi": minor
"leptoskit_cli": minor
---

# Keyboard shortcuts and `on_key` on Mac, iPhone and Android

Generated Mac, iPhone, iPad and Android apps now hear the keyboard. `on_key` gets each key press before the focused control acts on it, and `use_shortcut` runs wherever focus is, as on every other platform. The arrow keys work in `Tabs`, `RadioGroup` and `Menu`. iPhone, iPad and Android hear a connected keyboard, not the one on the screen.

A pressable on iPhone and iPad can now take the keys of a connected keyboard, and shows a ring while it has them. Space and Return press it.

`on_focus` and `on_blur` now also run when the app moves focus itself, such as with a `FocusRequest`.

`F1` to `F12` have the names browsers give them.
