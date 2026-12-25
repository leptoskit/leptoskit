---
"leptoskit_bridge_ffi": patch
"leptoskit_android": patch
"leptoskit_cli": patch
---

# Enter submits a field once, and TalkBack stays on it

In an Android app, pressing Enter in a text field moved focus to the whole page, and TalkBack read out everything on it. TalkBack now stays on the field. So does focus after Enter on a hardware keyboard, where the next Tab used to start from the top of the page.

On Android 15 and later, Enter on a hardware keyboard also submitted the field twice.
