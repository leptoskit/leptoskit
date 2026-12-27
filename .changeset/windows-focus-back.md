---
"leptoskit_windows": patch
---

# Give the keyboard back when a dialog closes

On Windows, a dialog, a sheet, a menu or a popover that closed left the keyboard with the window and not with the button that had opened it. Space and Enter did nothing until Tab started again from the top of the page, and a screen reader said the window's name. Focus now goes back to where it was, also when the app takes the dialog out of the page.
