---
"leptoskit_cli": minor
"leptoskit_testing": minor
---

# `lk device` finds what is further down a page

- On an iPhone, a snapshot tells what is further down a page that ends above a tab bar or a keyboard, as every LeptosKit app with tabs does. `lk device tap "Place order"` scrolls there. Before, such elements were missing from the snapshot, or were touched through the tab bar.
- `enter-text Donation 35%` sets an iPhone's slider to within a percent. It stopped a few percent off before.
- With words and a control of one name on the screen, such as "Media volume" over its slider, commands use the control.
- `tap --at`, `hold --at`, `swipe`, `pan`, `pinch`, and `screenshot` steps work on Android through `adb` alone. They asked for an Appium driver.
- Commands can be written the way the steps are: `lk device enter_text` and `scroll_to`, and also `type` and `press`.
- `lk skill show device-control` prints the page about all this. The installed skill pointed to it without having it.
- An input's value shows where its lines end, as in `value="First\nSecond"`. A line break looked like a space, so an agent took the input for a single line.
