---
"leptoskit_uikit": patch
---

# Popovers and fields on the direct iOS host

Apps that host `leptoskit_uikit` themselves had some faults the generated iOS app did not, or no longer has.

- A `Popover` closed by itself whenever assistive technology read the screen. Now only a touch outside, Escape or the VoiceOver escape gesture asks to close it.
- A `Modal` that opened as a `Popover` closed could stay off the screen. It now waits until the other one is gone. An overlay closed while it is still opening goes away.
- A `Popover` takes the other side of its anchor when only that one has room for it, as above a field that the on-screen keyboard has come up to.
- When an overlay closes, focus goes back to the text field that had it.
- The caret stays at the text being typed when the app replaces the text of a `TextInput` or `TextArea`.
