---
"leptoskit_bridge_ffi": patch
---

# VoiceOver says a table's new order

On iOS a press on the header of a sortable column says how the table is sorted now. VoiceOver kept quiet, and the order was heard only on coming back to the header. The same goes for every button whose `Element::aria_description` changes when it is pressed.
