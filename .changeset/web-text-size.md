---
"leptoskit_native": patch
"leptoskit_web": patch
---

# Web text follows the browser's font size

Text without a size of its own, and text sized in code with `font` or a `TextSpan`, now grows with the font size people set in their browser, as text sized with a class such as `text-sm` already did. The page writes these sizes, and line heights set in code, in `rem` instead of `px`. Nothing changes for someone who left the setting alone.

A size you write in pixels, such as `text-[15px]`, stays as it is.
