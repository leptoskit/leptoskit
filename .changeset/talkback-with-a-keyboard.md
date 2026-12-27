---
"leptoskit_bridge_ffi": patch
"leptoskit_android": patch
---

# Android: TalkBack stays on a new screen's heading

For someone with a keyboard, a braille display or a remote, TalkBack left the heading of a new screen at once for the first control, on the way in and after going back. The heading, or any other text that `Element::focus_on` leads to, now holds input focus until the person moves on, and the next Tab goes on from there.
