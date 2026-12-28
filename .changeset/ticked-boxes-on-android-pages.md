---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# See whether a box on an Android page is ticked

Chrome on Android tells only a screen reader whether a checkbox, a radio button, or a switch on a web page is on, and how far a slider goes. `lk device snapshot` therefore showed a ticked box as an empty one, and an agent ticked it again and again. LeptosKit now asks the page itself. Where that isn't possible, as in the web view of most apps, the box says `state unknown`.
