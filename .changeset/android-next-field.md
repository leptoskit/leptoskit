---
"leptoskit_bridge_ffi": patch
---

# Enter goes to the next field on Android

In a form on Android, Enter on a hardware keyboard goes to the next field again after typing. The app's answer to a letter named the return key "Done" once more, so Enter closed the keyboard and submitted the field instead.

`submit_label` now also names the return key in a form. The order of the fields replaced it with "Next" or "Done".
