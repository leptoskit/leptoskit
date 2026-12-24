---
"leptoskit_bridge_ffi": patch
---

# Android apps read right with TalkBack

TalkBack was run on every page of a test app on Android 14 and 16, and generated Android apps now read what it missed:

- Headings, lists and their positions, which Android 14 left silent, and short texts that both versions skipped.
- The text inside a group or a tab panel that has a name. The name used to replace it.
- An `Alert`, whose second event cut off its own words.
- The label of a text field that holds a value or a placeholder, whether a toggle button is on, and how a table column is sorted, also at the moment it changes.
- An alert or a status whose text is further down the page than the screen reaches.
- The value of a `Slider` as "40" instead of "40.0". A swipe moves it by a whole step, also down.

A popover is called by its own name or that of the menu it holds, instead of "Popup window", and TalkBack goes from a `ComboBox` into its suggestions. A `Tooltip` is read without taking focus. A dialog or menu moves TalkBack to its `initial_focus`. When a button turns off while it has focus, as "Next page" does on the last page, focus goes to the nearest control instead of the first on the page.

A `Select` no longer picks its first option by itself. It shows its placeholder until the app has a value, shows the headings of its groups, marks the chosen option in its list and starts there, does not let a disabled option be picked, and no longer loses a choice when the app draws at the same moment.

A `Modal` opens on the side of the screen the app puts it, so a bottom sheet is at the bottom. A text field without a height class no longer cuts its text off.

Right-to-left pages no longer stack their content against the right edge.
