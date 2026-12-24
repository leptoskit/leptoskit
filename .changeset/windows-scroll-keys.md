---
"leptoskit_windows": minor
---

# Scroll a page with the keyboard on Windows

On Windows a `ScrollView` could only be scrolled with a mouse or a touch pad, so a long text without a control in it could not be read to its end with the keyboard. Page Up, Page Down, Home, End and the up and down arrows now scroll the page around the control with focus, or the first page in the window when there is none around it. Keys that a control uses stay with it: a field keeps Home, End and the arrows, a slider and a drop-down list keep them all, and the application's own key listener still comes first.
