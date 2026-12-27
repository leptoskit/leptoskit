---
"leptoskit_bridge_ffi": patch
---

# TalkBack reads the heading after Back, and counts tabs

In generated Android apps, TalkBack moved to the heading of the screen someone came back to but often said nothing: it ignores a view that gets its cursor back within a second, and the renderer used the text that had it again for the heading. That text is no longer used again.

A `Role::TabList` counts its tabs: "Notes, tab, 2 of 3".
