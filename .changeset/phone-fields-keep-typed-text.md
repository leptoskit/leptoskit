---
"leptoskit_bridge_ffi": patch
---

# Keep every letter typed into a text field on a phone

Text fields on Android and iOS keep what a person types while the app works out its answer. Before, Android put the old text back after each letter and moved the cursor to the start, so "hello" came out as "olleh". iOS dropped letters typed quickly.

A field still shows the app's own value once the app has answered, so an app can refuse or rewrite what was typed. The cursor then stays where the person was typing. A field without a value keeps its text on Android too.
