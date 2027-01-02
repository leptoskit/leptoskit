---
"leptoskit_cli": patch
---

# A Mac app's widgets run on an Intel Mac

`lk build` made the widgets in a Mac app for Apple silicon whatever the app itself was built for, so on an Intel Mac the app opened and its widgets never started. They are built for the app's own processor now.
