---
"leptoskit_skribble": patch
---

# Draw charts with a lot of hatching in native apps

A native app refuses an element whose properties take more than 64 KiB, and stops. A chart with thirty hatched bars has more ink than that, although a browser draws it without trouble. Such a drawing is now shared out over several elements, one on top of the other, and looks the same.
