---
"leptoskit_native": minor
"leptoskit_wasm": patch
---

# Generated apps know how far a page is scrolled

In a generated app, layout took every scroll view to be at its start. A `Menu`, a `ComboBox` list or a `Tooltip` on a scrolled page opened too low on Android, `reveal` could scroll a page that already showed the element, and a sideways scroll view in a right-to-left app reported its offset from the wrong end. `NativeSurface::note_scroll` now takes what the platform reports.
