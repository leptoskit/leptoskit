---
"leptoskit_android": patch
"leptoskit_bridge_ffi": patch
---

# Close a hint with the button that opened it

On Android with TalkBack on, a second press on a button didn't close its hint: the hint went away and came back at once. Android doesn't tell an app where a double tap was, only that it was at 0, 0. The hint took that for a touch elsewhere and asked to close, and then the button opened it again. The place of TalkBack's cursor decides now. The same goes for a list of suggestions, which no longer asks to close when an option in it is pressed.

Without TalkBack, apps that use `leptoskit_android` directly had this too. A press on the control that a popover hangs from is left to that control there now, as in generated apps.
