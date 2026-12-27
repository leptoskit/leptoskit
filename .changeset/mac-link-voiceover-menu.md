---
"leptoskit_bridge_ffi": patch
---

# Open a link with VoiceOver on a Mac

In an app on macOS, opening a link with VoiceOver's own keys (Control, Option and Space) brought up an empty VoiceOver menu called "Jump" over the new page, which stayed until Escape. VoiceOver opens it when the page changes before it has finished pressing the link, so the link now follows a fifth of a second later. A click, Space and Return open it at once, as before.
