---
"leptoskit_bridge_ffi": patch
---

# Let plugin calls made at once wait their turn

An app that allowed large HTTP replies could only have two requests running on a device: a third made at the same time failed at once, although each reply was small. Calls to async plugins now wait for room, in the order they were made, and four of the largest replies fit at a time instead of two. A finished reply keeps only its own size reserved.
