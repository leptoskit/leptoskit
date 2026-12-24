---
"leptoskit_android": patch
"leptoskit_bridge_ffi": patch
"leptoskit_native": minor
---

# TalkBack says "Link" and "Tab"

Android has no word for a link or a tab, so TalkBack called both a button. It now says "Link" and "Tab", or the app's own words: `ComponentLabels` has a `link` and a `tab` for `provide_component_labels`.
