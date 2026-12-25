---
"leptoskit_cli": minor
"leptoskit_testing": minor
---

# Android apps open by their name

`lk device open Files --device <ID>` and `open_app` find Android apps whose package says something else, such as Files, Messages, Phone, Camera, Gmail, and Drive, and `lk device apps` prints those names. An app of your own is found by the last part of its package: "Trail Notes" opens `dev.example.trail_notes`.

The first start of an app on a slow emulator no longer fails after two seconds, and neither does one that begins by asking for a permission. When an app really doesn't come to the front, the error says what is there instead.
