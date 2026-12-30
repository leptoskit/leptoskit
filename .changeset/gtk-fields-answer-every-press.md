---
"leptoskit_gtk": patch
---

# Press anywhere in a field on Linux

A click in the space around the text of a `TextInput`, `PasswordInput` or `NumberInput` now focuses the field and puts the caret at the nearest letter, and a drag that starts there selects. GTK answered only a press on the line of text itself, so most of a field with padding ignored clicks. Screen readers and testing tools are now told the field's own frame, which had been the smaller one of its text.
