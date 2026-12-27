---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# Android pages no longer look empty after a quick step

Chrome on Android stops telling what is on a web page five seconds after the first look, unless a screen reader is on. A page that was opened at just that moment showed its title and nothing else, for as long as it stayed open. `lk device snapshot` now notices that and gets its elements back, as it already did for a page that was hidden while it was open. Reading such a page no longer fails on Android 10 to 13 either.
