---
"leptoskit_bridge_ffi": patch
---

# Say why an app stopped

An app that can't go on shows the reason instead of its page, or "This app could not open. Close it and try again." On Android, TalkBack said only "leptoskit-error", a name meant for tests: it was the view's `contentDescription`, which TalkBack says instead of the text. The name is the view's resource id now, so tests find it with `By.res("leptoskit-error")` instead of `By.desc("leptoskit-error")`, and TalkBack says the message.

On iOS, VoiceOver goes to the message when it appears, and on macOS it says it. Until now it stayed on what was no longer there.
