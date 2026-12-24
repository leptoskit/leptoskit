---
"leptoskit_bridge_ffi": patch
---

# Android popovers stay clear of the keyboard

In generated Android apps, the list of a `ComboBox` stays beside its field and above the on-screen keyboard, which used to cover it. It moves along when Android moves the page to make room for the keyboard.

A press on the control that a `Tooltip` or a `ComboBox` list belongs to no longer counts as a press outside. A button that opens and closes its own hint used to open it again at once.
