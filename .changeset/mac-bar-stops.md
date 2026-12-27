---
"leptoskit_appkit": patch
"leptoskit_bridge_ffi": patch
---

# Tab passes over the scroll bars on a Mac

With Keyboard Navigation on, AppKit counts a scroll view's bars among the controls that Tab goes to. In a LeptosKit app the way from the last control of a page to the tabs below it went over "vertical scroll bar" and "horizontal scroll bar". They no longer take the keyboard. A page still scrolls to the control that does.
