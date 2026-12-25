---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# Web pages in Android's Chrome stay readable

Chrome stops telling what is on a web page five seconds after the first look at it, unless a screen reader is on. `lk device snapshot` then showed the toolbar and an empty page. LeptosKit now notices, takes Chrome to the background and back, and reads the page. What was typed and which input has the focus stay as they were.

An Android slider that isn't "clickable" gets a ref too, and its name means the slider even with the same words beside it. When a step does need an Appium driver on Android and none can start, the error says which steps don't.
