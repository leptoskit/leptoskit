---
"leptoskit_bridge_ffi": patch
---

# Show a chosen radio button on iOS without a box

A chosen `Radio` or `Checkbox` in a generated iOS app had a filled box behind its picture, because UIKit draws one for its own kind of button while it is selected. A chosen radio button is a circle with a dot now, and a ticked box is only the box, as in an app that uses `leptoskit_uikit` directly.
