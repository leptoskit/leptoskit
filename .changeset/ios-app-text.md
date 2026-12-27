---
"leptoskit_bridge_ffi": patch
---

# Let a field on iOS follow the app again

On iOS 26, a text field with the keyboard could stop showing what the app gave it. A message the app cleared after sending it stayed in the field until the next letter. The keyboard sometimes reports an edit for text that the app has just put there, and the field then waited for an answer to it that never came.
