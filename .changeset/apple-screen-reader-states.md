---
"leptoskit_bridge_ffi": minor
"leptoskit_appkit": minor
"leptoskit_uikit": minor
"leptoskit_cli": minor
---

# Tell VoiceOver about roles and states

In a generated macOS or iOS app, VoiceOver now hears the role, states, description, and value text you declare with ARIA: headings, links, tabs, toggle buttons, custom checkboxes and switches, selected and expanded items, dialogs, lists, and landmarks. `Status` and `Alert` announce their changes.

A named view that holds other elements stays a group you can move into, so its contents are no longer hidden from VoiceOver. A named link or picture reads as one item. An `Image` with a description is found on iOS, and one without is skipped.

Apps built on the `leptoskit_appkit` and `leptoskit_uikit` backends get the same. A checkbox on iOS says "on" and "off" as a switch does, and a radio button says that it is selected.
