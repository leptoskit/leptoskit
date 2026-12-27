---
"leptoskit_bridge_ffi": patch
"leptoskit_uikit": patch
---

# VoiceOver finds what a press just opened

After a press opened a part of a page on iOS, VoiceOver's next swipe passed over it, because it still knew the page as it was. It is told now when something comes or goes. A slider says "40" and no longer "40.0". In a generated app, pages also stay clear of the camera on a phone held sideways, and of the clock on a folded iPhone Duo.
