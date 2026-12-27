---
"leptoskit_windows": patch
---

# Tell NVDA what a button is on Windows

NVDA said "button" for every link, tab, toggle, and disclosure on Windows, and never whether one was selected, pressed, or expanded. It reads any window called `BUTTON` through an old interface that knows none of this. Our buttons now have a window class of their own, so NVDA asks LeptosKit.

NVDA also reads the `aria_description` of fields, check boxes, and sliders, and the `aria_value_text` of a slider. A `Status` region is no longer called a "status bar".
