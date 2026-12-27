---
"leptoskit_gtk": patch
"leptoskit_windows": patch
---

# `on_focus` hears focus the app moves on Linux and Windows

Your app moves focus itself when it asks for it with a `FocusRequest`, and when it closes a `Popover` and focus goes back to the control that opened it. On Windows neither reached `on_focus` and `on_blur`, and on Linux the second didn't. Both do now, as on the web and in the terminal.
