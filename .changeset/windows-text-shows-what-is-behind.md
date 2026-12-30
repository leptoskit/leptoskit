---
"leptoskit_windows": patch
---

# Show what is behind a text on Windows

A text without a background of its own now shows whatever is drawn behind it, including a `Vector`, an image or a view that is not its parent. Before, it stood on a box in the page's color, which covered the drawing.
