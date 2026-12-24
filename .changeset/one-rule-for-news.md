---
"leptoskit_native": minor
"leptoskit_appkit": patch
"leptoskit_bridge_ffi": patch
"leptoskit_gtk": patch
"leptoskit_uikit": patch
"leptoskit_windows": patch
---

# One rule for what screen readers announce

A polite live region, such as `Status`, no longer reads itself out on iOS and macOS just because its screen opens. It speaks when its text changes, as it already did on Linux and the web. To announce something new, keep the region on the screen and change its text.

An `Alert` is announced as soon as it appears. In apps that use `leptoskit_appkit` or `leptoskit_windows`, which includes generated Windows apps, it was silent until its text changed.
