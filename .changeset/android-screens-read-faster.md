---
"leptoskit_cli": minor
"leptoskit_testing": minor
---

# Android screens are read five times faster

`lk device snapshot` and the steps that look for an element take about half a second on Android where they took three, and they also read a screen that never stands still, such as a running timer or the "About phone" page, where `uiautomator` gives up. The snapshot now tells where a slider is, what is a heading, whether a menu is expanded, the suggestions that lie over an app, and what the keyboard covers.

Text in any language and emoji, `source`, and the names of the apps need no driver on Android any more: `lk device open "YT Music" --device <ID>` opens the app that has this name under its icon. LeptosKit puts a small helper in the device's `/data/local/tmp` for this, and installs nothing.

The first start of an app on a slow emulator no longer fails after two seconds, and neither does one that begins by asking for a permission. When an app really doesn't come to the front, the error says what is there instead.
