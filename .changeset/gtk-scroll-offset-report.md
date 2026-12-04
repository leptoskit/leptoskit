---
"leptoskit_gtk": patch
---

# Report the offset a GTK scroll view ends at

A scroll view given a `scroll_offset` scrolled there, but its `Scroll` event was dropped because events are held back while a commit applies, so an app that set the offset never heard where the view ended up. The backend now reports it once the commit ends, as the event's contract says.
