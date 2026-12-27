---
"leptoskit_bridge_ffi": patch
"leptoskit_cli": patch
---

# TalkBack skips empty texts

An empty `Text` in a labelled part of an Android app was a stop of its own: TalkBack said nothing there, and on Android 16 it read a guess at the whole screen. An app with a `ToastViewport` had two of them.

A radio button drawn by the app, as in `SegmentedControl`, now says "selected" as Android's own does, and not "checked".
