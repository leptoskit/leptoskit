---
"leptoskit_bridge_ffi": minor
"leptoskit_android": patch
---

# Draw Android text whole, on the lines layout measured

Android labels and buttons now take every setting that decides where text breaks from the same place layout measures with, so a word whose ink is wider than its advances no longer loses its last letter on Android 15 and later. Ink that reaches past a line box, such as a descender under a tight `leading-*` or an overhang left of the first glyph, is drawn as it is on the web, and only `overflow-hidden` and scroll views cut what their children draw.

In apps the CLI generates, line heights grow with the user's font scale exactly as font sizes do, in layout and in drawing. With larger text set in the device's settings, labels with a line height become taller; children that overflow a view without `overflow-hidden` now show. A host that calls `lk_app_set_text_measurer` receives the line height as a new argument before the output and returns the height of the lines at it.
