---
"leptoskit_bridge_ffi": patch
---

# Scroll a page to the control with focus on macOS

In a generated Mac app, Tab could move the keyboard to a control further down a `ScrollView` while the page stayed where it was, so the person couldn't see what they were about to press. AppKit doesn't scroll for this by itself. The page now moves as little as it takes to show the control and its focus ring, and so does every `ScrollView` around it. A mouse press scrolls nothing.
