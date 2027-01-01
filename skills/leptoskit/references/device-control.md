# Controlling Simulators, Emulators, Phones, Desktop Apps & Websites (`lk device`, MCP `control`)

Use this for any task on a device's screen: changing a setting, filling in a form, trying out an app, checking what a person would see, taking a screenshot. The app doesn't have to be made with LeptosKit. The phone's own Settings, Safari, and Contacts work the same way, and no project is needed.

<!-- {=deviceSnapshotLoop} -->

LeptosKit controls simulators, emulators, connected phones, browsers, and desktop windows. For local Android, `lk device boot` prefers apksim on Apple Silicon Macs and x86-64 Linux with Google’s Android CLI. It runs one APK on API 37. Use `lk device boot --android-runtime emulator` for Play services, camera access, recording or other API levels.

Read the screen, act on what it lists, and read it again.

1. Take a `snapshot`: the screen as text, with a ref such as `@e3` for everything that takes input. It is cheaper than a `screenshot` and leaves nothing to guess.
2. Act on a ref or on visible text (`tap`, `enter_text`, `scroll_to`, `press_key`, `back`). Refs stay valid for later commands, and an element that moved or is under the keyboard is found again.
3. End the action with the new screen: `--show` on the command line, or a `snapshot` step at the end of the MCP `control` call. Several steps in one call save a round trip each.
4. Take a `screenshot` only to judge how something looks.

<!-- {/deviceSnapshotLoop} -->

## From the command line

```bash
lk device list                                    # ids of everything attached, booted or not
lk device boot                                    # local Android, apksim when supported
lk device boot <id>                               # start a simulator or AVD
lk device snapshot --device <id>                  # the screen as text, with refs
lk device apps --device <id>                      # what is installed
lk device open Settings --device <id> --show      # an app by name or id; --show prints the screen afterwards
lk device tap @e3 --device <id> --show            # by ref, or by visible text: tap "Sign in"
lk device enter-text @e5 "ada@example.com" --device <id>     # replaces what the input holds
lk device scroll-to "Privacy" --device <id>       # scrolls until it is on the screen
lk device press-key enter --device <id>           # also cmd+a, home, and on Android back
lk device open-url "myapp://notes/42" --device <id>
lk device screenshot screen.png --device <id>
```

`--device` alone is enough: the kind follows from the id. On an iPhone the commands work with the app on the screen, and `--app Calendar` picks another. A website takes `--url https://example.com` in place of `--device`. `lk device <command> --help` has the options.

Several steps in one go are quicker than one command for each, because they share a session:

```bash
echo '[{"action":"open_app","identifier":"Settings"},{"action":"tap","locator":"General"},{"action":"snapshot"}]' |
	lk device run --device <id>
```

## Over MCP

`lk mcp serve` (stdio) and `lk mcp http` have the same abilities as tools: `list_devices`, `control`, `snapshot`, `screenshot`, and `read_logs`. Put the steps that belong together into one `control` call and end it with a `snapshot` step:

```json
{
	"target": { "kind": "ios_simulator", "device": "<id>" },
	"steps": [
		{ "action": "open_app", "identifier": "Settings" },
		{ "action": "tap", "locator": "General" },
		{ "action": "snapshot" }
	]
}
```

When the answer is "Not done yet", make the same call again to get the result. The steps don't run twice.

## Every step

The command line writes them with dashes (`scroll-to`), documents and MCP with underscores (`scroll_to`).

| Step                                                   | What it does                                                                                                                                                                                                                       |
| ------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `snapshot`, `screenshot`, `logs`                       | Read the screen as text, as a picture, or the device's log                                                                                                                                                                         |
| `tap`, `double_tap`, `hold`                            | Touch an element: `"@e3"` or its text; `tap --at 120,300` (`tap_point`) for a place                                                                                                                                                |
| `enter_text`                                           | Replace an input's text; also sets a slider to `"70%"` and an iPhone picker's wheel to `"15"`                                                                                                                                      |
| `type_text`, `press_key`                               | Type into what has focus; press `enter`, `tab`, `escape`, `backspace`, an arrow, or `cmd+a`, also several `times`                                                                                                                  |
| `scroll`, `scroll_to`, `swipe`                         | Move the page, move it until a text shows up, or flick from one point to another                                                                                                                                                   |
| `drag`                                                 | Pick something up and put it down elsewhere: `drag "@e3" 200,640`. In a list, end it with `--after "@e7"` or `--before "@e7"` (in a document `"end": {"after": "@e7"}`), because a row dropped on another one can end up inside it |
| `back`, `rotate`, `set_appearance` (`appearance dark`) | Go back a page, turn the phone, switch light and dark                                                                                                                                                                              |
| `list_apps` (`apps`), `open_app` (`open`), `stop_app`  | List, open, and stop apps, by name or id                                                                                                                                                                                           |
| `open_url`, `install_app`, `clear_app_data`            | Open a link or deep link, install a build, reset an app (Android)                                                                                                                                                                  |
| `expect_visible`, `expect_text`, `expect_absent`       | Fail unless the screen says so: for checks in a script                                                                                                                                                                             |

## Reading a snapshot

```text
screen 402x874 hash=a5f41b914255
navbar "General"
  @e1 button "Settings" id=BackButton
  heading "General"
@e2 list scrollable
  @e3 button "About" id=com.apple.settings.general.about
… the keyboard is open and covers the screen from y=573
… below the screen, scroll down to reach: "Fonts", "Keyboard"
```

- Indentation says what is inside what. With several buttons called "Choose", take the one under the right heading.
- `checked`, `selected`, and `disabled` say how a control stands; a box without `checked` isn't ticked. Only `value="state unknown"`, on some Android web pages, needs a screenshot to tell. `under-keyboard` needs nothing from you: an action uncovers the element first.
- A `webview` with `value="contents unknown"` is busy, or its browser tells nobody what it shows. Answer a question that lies over it, take another snapshot, or look at a screenshot.
- A web page's drop-down is a `picker`, or in an older Chrome a `view` with its value: tap it, and the next snapshot lists its choices.
- Nothing changed after a tap? Take another snapshot before you repeat it, because the first one may have worked and repeating can undo it.
- An element that a picture shows and the snapshot doesn't can still be tapped with `--at X,Y`, in the snapshot's coordinates and not the picture's pixels.

## Mac apps

Open the app first: `lk device open TextEdit --kind macos --show`. The commands after it, from the same directory, are for that app: `lk device tap @e3 --kind macos --show`. `--app Preview` turns to another one. In a document, start with `open_app`, or name the app in the target: `{ "kind": "macos", "application": "TextEdit" }`. `lk device apps --kind macos` lists what is installed. For another Mac, add `--remote <name>`. Commands work with the app as it is and leave it open. They move the real mouse, so don't use a Mac that someone is working on without asking.

- **Menus:** `tap File`, then tap the item in the snapshot that follows, which shows only the open menu, with the items that need `option` too, such as "Save As…": tap them like the others. `escape` closes it. Shortcuts are quicker: `press_key cmd+s`, `cmd+n`, `cmd+z`. `cmd+shift+s` duplicates the document in Apple's apps.
- **Right click:** `hold` without a duration. **Double click:** `double-tap` (or `double-click`), which opens a file in Finder and selects a word in a text. `enter` renames what is selected in Finder.
- **Pop-up menus and sliders:** `enter_text` with the name of the choice, or with `"70%"`.
- **Typing:** prefer `enter_text` to `type_text`: it types again when letters got lost on the way. If it says `which made "…" of it`, the input changed the text itself.
- **é, →, 🎉:** a line with characters outside of ASCII is pasted, and the clipboard is given back afterwards. A field that forbids pasting doesn't take it. `nothing pasted the text` means that no input has the focus: tap one first. If it stays, a window of another app lies over it, often a question from macOS.
- **Windows:** the first in the snapshot is in front. Tap one that says `behind another window` to bring it there. A `sheet` has to be answered before the rest of its window takes input, and a `dialog` in a browser before its page does anything else.
- **Selecting text:** words in a text have no refs. Search for them: `press-key cmd+f`, `type-text closed`, `press-key enter`, `press-key escape`, and they stay selected. Or tap into the text and use `cmd+a`, `cmd+shift+left`, `press-key right --times 14`, and `press-key shift+right --times 6` (in a document `"times": 6`).
- **Save panels:** `cmd+s` opens one for a new document. `enter_text` into "Save As" takes a full path, `/Users/ada/Notes/list`: it goes to the folder and types the name. Then tap `Save`. In a panel that opens a file, `cmd+shift+g` opens a field for its path.
- **Links:** `open-url https://… --kind macos --app Safari`.
- **Screenshots:** only this app's windows and open menus, with what lies between them in grey. The picture has one pixel for each point, and the answer says what to add to a place in it to get a point for `--at`. The same picture with all of a Retina screen's pixels is beside the saved one, with `-2x` in its name. On a screen to the left of the first, or above it, they are negative: `tap --at -201,-730`.
- **A click did nothing:** the snapshot after it says so. The app may list an element in the wrong place, as Apple's Chess does with its squares: take a screenshot and click where you see it, `tap --at X,Y`.

## What each target needs

| Target                              | Needs                                                                                                                              |
| ----------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| Android phones and emulators        | `adb` only                                                                                                                         |
| iPhone and iPad simulators, iPhones | A running [Appium](https://appium.io) with `appium driver install xcuitest`; without one the error says how to start it            |
| Mac apps                            | Appium with `appium driver install mac2`, `--kind macos`, once `automationmodetool` with an admin password, and an unlocked screen |
| Websites                            | The browser and its driver, such as `chromedriver`. `snapshot` isn't there yet: use `source`                                       |
| Windows and Linux apps              | Their Appium or AT-SPI driver, and `source` in place of `snapshot`                                                                 |

## Devices on another machine

A simulator on a Mac across the network works from here like a local one:

```bash
lk device remote add mac-mini ssh://user@mac-mini.local     # or: lk device remote scan --add
lk device remote check
lk device snapshot --remote mac-mini --device <id>
```

Work on simulators and emulators unless you were asked to use someone's own phone. What you type, delete, or send there is real.
