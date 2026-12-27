---
"leptoskit_android": patch
"leptoskit_bridge_ffi": patch
---

# TalkBack says suggestions, and only what is news

The arrow keys in a `ComboBox` say the suggestion they are on. TalkBack repeated the number of suggestions instead, as it does for any live region with a name that also holds a text.

A polite live region, such as `Status`, no longer reads itself out just because its screen opens, as on the other platforms. An `Alert` that appears below the visible part of a page is announced too.
