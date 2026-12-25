---
"leptoskit_bridge_ffi": patch
"leptoskit_uikit": patch
"leptoskit_cli": patch
---

# VoiceOver goes through a scrolled page in order

On iOS, swiping through a page that was scrolled part of the way jumped to the tab bar in the middle of it, and stuck at the page's last element. VoiceOver now goes through all of a `ScrollView` before what is around it.
