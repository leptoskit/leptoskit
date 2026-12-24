---
"leptoskit_native": patch
---

# Toasts leave the rest of the page alone

`ToastViewport` covered the whole page, with or without a toast in it, so buttons behind it could not be pressed in a browser or on iOS, macOS, Windows and Linux, and VoiceOver could not find them. It is as large as its toasts now, and one point while there are none.

A toast at the top or bottom center is in the center in native apps too, where it was at the left. One with much to say wraps on a phone instead of leaving the screen, its progress bar is as long as its progress, and a screen reader says it once.
