---
"leptoskit_bridge_ffi": patch
---

# Android popovers stay clear of the keyboard

In generated Android apps, the list of a `ComboBox` stays beside its field and above the on-screen keyboard, which used to cover it. It moves along when the page scrolls or makes room for the keyboard, and stays on its side of the field when it gets shorter.

A press on the control that a `Tooltip`, a menu or a `ComboBox` list belongs to is left to that control. A button that opens and closes its own hint used to open it again at once, and a press on a field took its suggestions away.

When a menu inside a dialog closes, TalkBack goes back to the button that opened it.
