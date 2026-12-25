---
"leptoskit_bridge_ffi": patch
"leptoskit_uikit": patch
---

# Show digits for a number field on phones

A `NumberInput` brought up the keyboard with letters on iOS and Android unless the app chose another. It now shows digits, a decimal separator and a minus sign, as `<input type="number">` does in a phone's browser. On Android, letters of a hardware keyboard no longer get into it, and `Keyboard::Date` and `Keyboard::Time` bring up digits too.
