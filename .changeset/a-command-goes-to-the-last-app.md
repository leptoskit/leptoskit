---
"leptoskit_cli": minor
"leptoskit_testing": minor
---

# Commands on a Mac go to the app you used last

Every command on a Mac had to name its app, and `lk device open TextEdit --kind macos --show` failed because it didn't. Now `open` is enough: the commands after it, from the same directory, are for that app. `--app` turns to another one. Documents and the MCP tools do the same after an `open_app` step.

- `lk device enter-text "Save As" "/Users/ada/Notes/list"` saves a file under a full path. It goes to the folder and then types the name. Before, macOS opened its field for a folder in the middle of the path, and the file got a name such as "Users/ada/Notes/list".
- `lk device press-key shift+right --times 6` presses a key several times, and so does `"times": 6` in a `press_key` step.
- A screenshot shows only the app's windows, and no longer the whole screen with everything else in grey. On a large screen, or with two of them, an app was too small in it to read. It has one pixel for each point and says what to add to a place in it to click there. The one with all of a Retina screen's pixels is beside it, with `-2x` in its name.
- `tap "Save As…"` holds `option` for menu items that show only then. Before, the click hit "Duplicate", which is in the same place.
- `tap --at -201,-730` clicks on a screen to the left of the first one, or above it. The command line took such a place for an option.
- A snapshot after a click on a Mac says when nothing changed, and that the app may list the element in the wrong place. Apple's Chess does that with its squares.
- A snapshot keeps the line breaks of a text, as `\n`. Before, all its lines ran together.
- `tap "closed"` on a word inside a text says which input has it, and how to select it there with `cmd+f`.
- A command for an Android device no longer waits until Xcode's tools have listed their simulators and iPhones. On one Mac that took 23 seconds each time.
- `lk device list` says that commands on a computer need an app.
- `tap "Three"` finds the calculator's key "3", because a snapshot shows its id: `button "3" id=Three`.
