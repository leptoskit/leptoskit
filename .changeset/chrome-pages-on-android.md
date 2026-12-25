---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# Web pages in Android's Chrome stay readable

Chrome stops telling what is on a web page five seconds after the first look at it, unless a screen reader is on. `lk device snapshot` then showed the toolbar and an empty page. LeptosKit now notices, takes Chrome to the background and back, and reads the page. What was typed and which input has the focus stay as they were.
