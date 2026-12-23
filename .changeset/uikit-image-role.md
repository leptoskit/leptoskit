---
"leptoskit_uikit": patch
---

# Images say what they are on the direct iOS host

In a Rust app that hosts `leptoskit_uikit` itself, a named `Image` is now marked as an image for VoiceOver, as in a generated app. A role the app gives it, such as `Role::Link`, was ignored and now counts.
