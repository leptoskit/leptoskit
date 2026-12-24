---
"leptoskit_devtools_protocol": minor
"leptoskit_devtools": minor
"leptoskit_bridge_ffi": minor
"leptoskit_cli": minor
---

# Lead a guided review from the phone

`leptoskit review --phone` now shows a card over the app on your phone, so you don't need the computer beside you. It says what changed at each step and what to try there, switches between **Before** and **After**, and takes comments: press **Comment**, tap an element, and write what should be different. After the last step you can approve the change or ask for more.

**Hide** folds the card away, and it can be dragged to the top of the screen. It follows dark mode and the text size of the phone.

The review decides what the card says and what its buttons do, with the new `Command::Panel` and `Event::Pressed`. The LeptosKit app on your phone needs to be built once with this version.
