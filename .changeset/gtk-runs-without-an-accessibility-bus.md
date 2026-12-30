---
"leptoskit_gtk": patch
---

# Run on Linux desktops without an accessibility bus

An app that announces something, such as an `Alert`, no longer crashes on a Linux session that has no accessibility bus. GTK falls back to a stand-in there that cannot announce, and ends the process when asked to. The app now keeps running and says nothing, because no screen reader can be listening. Where there is a bus, announcements reach screen readers as before.
