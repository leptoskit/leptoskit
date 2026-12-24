---
"leptoskit_windows": patch
---

# Keep the keyboard when a control goes away on Windows

When the control with focus left the page, such as a "Next" button that brings another step, Windows sent every later key to a hidden window. The app didn't hear the keyboard again until a click. The keys now stay with the window, and Tab goes to its first control.
