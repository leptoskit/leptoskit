---
"leptoskit_gtk": patch
---

# Animate scroll offsets on GTK

A scroll offset marked `animated` jumped to its place at once on Linux, since GTK animates no scroll of its own. It now moves there over a quarter second, easing out, as Android's `smoothScrollTo` and UIKit's animated `setContentOffset` do, and the scroll view reports each offset it passes as the person's own scrolling would. A later offset, or the person scrolling, stops the animation where it is.

The arena's `busy` scenario, which blocks app logic while the platform animates a scroll, measured nothing on Linux before: the scroll ended within one frame, before the first block.
