---
"leptoskit_gtk": patch
---

# Linux screen readers read dialogs and controls in full

A `Dialog` or a `Sheet` opens as a dialog with its title and description, where it was a window without a name. A `TextArea` says its label, a half-ticked `Checkbox` says that it is partly checked and draws the dash, and a button with `aria_pressed` says whether it is pressed on GTK 4.10 and newer.

A `Slider` reads its value once and leaves out the English range. A `Radio` keeps the description the app gave it instead of "Option 1 of 2". An app that never set its program name is listed under its own name instead of "Unnamed".
