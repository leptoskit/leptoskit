---
"leptoskit_windows": patch
---

# A pressable keeps showing what it holds on Windows

A `Pressable` with rounded corners could open as an empty box, and any other lost its text when it drew itself again, for example under the pointer. The button now leaves out the part of itself that its content covers.
