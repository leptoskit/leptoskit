---
"leptoskit_bridge_ffi": patch
"leptoskit_uikit": minor
"leptoskit_android": patch
"leptoskit_cli": patch
---

# Fit text for people who turned on bold text

Someone can ask their device for bold text everywhere. iOS and Android 12 and later then draw every label heavier, which also makes it wider.

- An iOS app measures its text again when Bold Text is switched on or off while it runs. Before, the heavier labels were cut off until the app was started again.
- On iOS, a `TextArea` placeholder that is longer than its line continues on the next one in apps built on `leptoskit_uikit`. Before, it ran out of its box.
- An Android app measures its text as heavy as Android draws it. Before, long labels lost their end.

An iOS host you wrote around a `NativeSurface` yourself calls `leptoskit_uikit::fonts_changed()` and then `refresh_text_measurer` when `legibilityWeight` changes. `UIKitHost` does this by itself.
