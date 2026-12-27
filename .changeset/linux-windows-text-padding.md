---
"leptoskit_gtk": patch
"leptoskit_windows": patch
---

# Keep text inside its padding on Linux and Windows

- **Padding on text:** padding and borders set directly on a `Text`, `TextInput`, `PasswordInput`, `NumberInput` or `TextArea` now move the text in from the edges, as they do on iOS, Android and macOS. Before, the box grew but the text stayed at its edge. A `TextArea`'s scroll bar stays at the edge.
- **Placeholders:** an empty `TextArea` shows its placeholder, faded from the field's own text colour and wrapped like the text. Before, it looked blank.
- **Windows fields taller than their text:** the line sits in the middle, and a click on the space around it puts the caret in the field.
