---
"leptoskit_windows": patch
---

# Leave a text area with Tab on Windows

Tab and Shift+Tab stopped in a `TextArea` on Windows: the keyboard could enter it and not leave it again. Escape took the text area off the page. Both now do what they do in every other field: Tab goes on to the next control, and Escape closes the dialog or popover around the field, if there is one.
