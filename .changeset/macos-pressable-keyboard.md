---
"leptoskit_bridge_ffi": patch
---

# Reach macOS pressables with the keyboard

With Keyboard Navigation on in System Settings, Tab now stops at a `Pressable` in a macOS app with a Swift host, as it does at a `Button`. Space or Return presses it, a focus ring shows where the keyboard is, and it reports `NativeEvent::Focus` and `NativeEvent::Blur`. Before, Tab passed it by. A click still leaves the keyboard where it was.
