---
"leptoskit_bridge_ffi": patch
---

# VoiceOver says a table's new order

On iOS a press on the header of a sortable column says how the table is sorted now. VoiceOver kept quiet, and the order was heard only on coming back to the header. The same goes for every control but a text field: when a press gives it another `Element::aria_description`, VoiceOver reads that out.
