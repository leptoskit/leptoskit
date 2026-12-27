---
"leptoskit_windows": patch
---

# Leave the keyboard with the button behind a hint on Windows

On Windows a `Tooltip` took the keyboard from the button it hangs from. Nothing in a hint can be focused, so Tab and every other key went nowhere until the person clicked somewhere. A hint, and any other `Popover` with no control in it, now leaves the keyboard where it is. A screen reader says the hint's words when it opens, and Escape asks it to close.
