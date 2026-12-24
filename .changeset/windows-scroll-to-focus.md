---
"leptoskit_windows": patch
---

# Scroll a page to the control with focus on Windows

Tab could move the keyboard to a control further down a `ScrollView`, and the page stayed where it was, so the person couldn't see what they were about to press. The page now scrolls as little as it takes to show the control, as it does in a browser, and so does every `ScrollView` around it. This also holds for focus the application moves with `focus_request`. A mouse press scrolls nothing.
