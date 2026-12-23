---
"leptoskit_uikit": patch
---

# An image keeps its role on the direct iOS host

In a Rust app that hosts `leptoskit_uikit` itself, the role an app gives an `Image`, such as `Role::Link`, was ignored, and VoiceOver still called it an image. The role now counts, as in a generated app.
