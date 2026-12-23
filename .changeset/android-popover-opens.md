---
"leptoskit_bridge_ffi": patch
"leptoskit_cli": patch
---

# Android apps open a `Popover` again

A generated Android app stopped when it opened a `Popover`, and so a `Menu` or `ComboBox`. The view the popover holds already had a parent, which Android's popup window refuses. It now opens.
