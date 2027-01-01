# Controlling devices, apps, and browsers

Testing tells you a build works on your machine.

Building a product asks a different question: _what is on the screen of every device on my desk right now?_ An agent fixing a layout bug needs to boot a simulator, launch the app, tap through the flow, read what actually rendered, and see the logs — on an iPhone, an Android phone, a desktop app, and the website, in one loop.

`leptoskit device` answers that. One control document names a target and lists ordered steps; the same document runs from shell flags, from JSON piped into the CLI, or through an MCP server that agents connect to. Every step reports what it did and where its screenshots and logs landed.

## What is attached

`leptoskit device list` reads the machine directly — `simctl` for simulators, `devicectl` for connected iPhones, `adb` for Android devices and emulators and installed AVDs, plus the desktop and every browser whose driver is installed:

```sh
leptoskit device list            # a table for humans
leptoskit device list --json     # the same inventory for scripts
```

Run `lk device boot` without an ID for [local Android](../platforms/android.md#choose-an-android-runtime). Look for `android_apksim` in `lk device list`. Its serial also starts with `emulator-`. Install and open your APK before taking a screenshot or tapping. A control document can omit `avd` from `start_emulator` and optionally set `android_runtime` to `apksim` or `emulator`.

`leptoskit device boot <id>` starts an iOS simulator or Android virtual device (AVD) without opening a window. You can still take screenshots and send input. Add `--headful` to see the window on the machine that boots it, including an SSH host. In a control document, set `target.headless` to `false` for the same effect with `boot` or `start_emulator`.

On Apple Silicon Macs, a local headless Android emulator [uses the host GPU at 30 Hz](../platforms/android.md#rendering-without-a-window). Set `LEPTOSKIT_EMULATOR_PROFILE=full` to keep the SDK defaults without opening a window.

The device stays up after the command exits. To stop it, look up the running device in `device list`. Use its Android serial or iOS UDID for shutdown, even if you started it by AVD name.

```sh
leptoskit device boot Pixel_7
leptoskit device list
leptoskit device shutdown emulator-5554
leptoskit device boot Pixel_7 --headful
```

## One command at a time

Action commands exit non-zero when a step fails. Most print a JSON outcome. When you give a screenshot or recording a destination, the command prints just that path on success.

```sh
leptoskit device boot "278DD3BE-CDCE-4D60-B5CE-A998A979A078"   # a simulator UDID or AVD name
leptoskit device snapshot --device SM02E4060324957             # compact screen tree with refs
leptoskit device tap @e1 --device SM02E4060324957             # tap a ref from that snapshot
leptoskit device tap "Sign in" --device SM02E4060324957 --show   # or a text, and print the new screen
leptoskit device enter-text @e2 "ada@example.com" --device SM02E4060324957
leptoskit device press-key enter --device SM02E4060324957
leptoskit device scroll-to "Privacy" --device SM02E4060324957
leptoskit device back --device SM02E4060324957
leptoskit device rotate landscape --device SM02E4060324957
leptoskit device screenshot home.png --device SM02E4060324957  # the whole screen, no driver needed
leptoskit device apps --device SM02E4060324957                 # what is installed, by name and id
leptoskit device open Settings --device SM02E4060324957         # by name, or by id: dev.example.app
leptoskit device open-url "https://example.com" --device SM02E4060324957
leptoskit device appearance dark --device SM02E4060324957
leptoskit device clear-app-data dev.example.app --device SM02E4060324957
leptoskit device expect-text --locator-id title --text "Welcome" --device emulator-5554
leptoskit device logs --device SM02E4060324957 --tail 100
leptoskit device install app.apk --device emulator-5554
leptoskit device sanity --kind android --device emulator-5554 --app dev.example.app --path app.apk
```

`--device` looks the id up in the inventory to pick the target kind; `--url https://example.com` targets a website; `--app` names the app a UI session attaches to (an installed identity, a path with a separator, or `desktop` for the whole screen on Windows and Linux).

Wherever a command takes an app, the name under its icon does too: `open Settings`, `--app Calendar`. So does a part of the app's id: `open "trail notes"` finds `dev.example.trail_notes`. A name that fits no app, or several, is an error that lists the choices.

## Record a short clip

To catch a flicker or check an animation, record the whole screen while you trigger the problem from another terminal. A headless device can stay in the background.

```sh
lk device record scroll.mp4 --device emulator-5554 --seconds 5
lk device record transition.mov --device 278DD3BE-CDCE-4D60-B5CE-A998A979A078
```

For video, start `lk device boot --android-runtime emulator` and select that serial. apksim supports screenshots only. Use an Android serial for an MP4 from a local phone or emulator. On a Mac, use an iOS simulator UDID for an H.264 MOV. Find the ID with `lk device list`. Recording works on local devices only and excludes physical iPhones and iPads. Choose 1 to 180 seconds. The default is 10.

In a JSON document or the MCP `control` tool, add `{ "action": "device_record", "seconds": 5 }`. The next step waits until the clip finishes. The result gives the video path in the run's artifacts directory. The CLI also keeps this copy when you choose a destination.

## Reading the screen cheaply and acting by ref

A full-resolution screenshot or a raw accessibility XML `source` dump can cost thousands of tokens per look and still leaves you guessing coordinates or writing XPath queries.

<!-- {=deviceSnapshotLoop} -->

LeptosKit controls simulators, emulators, connected phones, browsers, and desktop windows. For local Android, `lk device boot` prefers apksim on Apple Silicon Macs and x86-64 Linux with Google’s Android CLI. It runs one APK on API 37. Use `lk device boot --android-runtime emulator` for Play services, camera access, recording or other API levels.

Read the screen, act on what it lists, and read it again.

1. Take a `snapshot`: the screen as text, with a ref such as `@e3` for everything that takes input. It is cheaper than a `screenshot` and leaves nothing to guess.
2. Act on a ref or on visible text (`tap`, `enter_text`, `scroll_to`, `press_key`, `back`). Refs stay valid for later commands, and an element that moved or is under the keyboard is found again.
3. End the action with the new screen: `--show` on the command line, or a `snapshot` step at the end of the MCP `control` call. Several steps in one call save a round trip each.
4. Take a `screenshot` only to judge how something looks.

<!-- {/deviceSnapshotLoop} -->

Example `snapshot` output:

```text
screen 1080x2400 hash=7c3a91e04b12
@e1 button "Sign in" id=login_button
@e2 textfield "Email" value="a@example.com" focused
text "Forgot your password?"
@e3 switch "Remember me" checked
```

Below the tree, a snapshot says what else matters: that a keyboard is open and from which height it covers the screen, and which elements are further down the page.

`enter-text` (or `enter_text`) replaces what the input holds. To add to it, tap the input and use `type-text`. A newline (`\n`) in either presses Enter.

On a phone, `enter-text` also sets controls that take no typing. A slider goes to a part of its length (`enter-text Volume "70%"`), and a wheel of an iPhone's date or time picker goes to a value it has (`enter-text @e11 "15"`), each wheel by its own ref.

Add `--show` to an action to print the screen as it is afterwards, in place of a second command.

Useful options on `snapshot`:

- `--interactive`: print only actionable elements (those that receive a ref). A last line says when texts were left out, and the hash changes with them.
- `--depth <n>`: stop after `n` kept nesting levels.
- `--unchanged-since <hash>`: return `unchanged hash=<hex>` without writing an artifact when the screen hash has not changed, so polling a loading screen costs almost nothing.
- `--driver`: on Android, read through an Appium driver session instead of `adb`.
- `--json`: print the full JSON control outcome instead of the snapshot text.

How each target handles `snapshot`:

- **Android on apksim** reads the app’s view tree and sends input to its named instance. Use the emulator for timed double taps and drags that start with a hold.
- **Android phones and AVDs (`android`)** read through `adb` in about half a second, with no Appium server, unless the document already has a driver session open or sets `driver: true`. LeptosKit puts a helper of 20 KB in the device's `/data/local/tmp` the first time, starts it with Android's own `app_process`, and installs nothing. It also reads a screen that never stands still, such as a running timer, where `uiautomator` gives up. Actions by ref, text, or id go through `adb` too, and so does text in any language.

  Unless a screen reader is on, Chrome leaves out whether a box on a web page is ticked and how far a slider goes, and [since version 158](https://github.com/software-mansion/argent/issues/2113) everything else on the page as well. The Chrome on the emulators of Android 11 and 12 also forgets an input once it is tapped. LeptosKit then asks the page itself, over the socket that `chrome://inspect` uses. What a page shows in a frame from another site stays closed to it: the frame says only where it is from. The web view of an app has that socket only when its developer allows debugging. Without it a box says `value="state unknown"`, so look at a screenshot, and a page that shows nothing is sent to the background and back, which takes about a second and keeps what was typed. A page that can't be read at all says `value="contents unknown"`.
- **iOS simulator, iOS device, and macOS (`ios_simulator`, `ios_device`, `macos`) — and Android with `--driver`**: reads the accessibility tree through the Appium session (`source`), and actions by ref go through that session. On iOS, leave `--app` out to work with whatever app is on the screen.
- **Web, Windows, and Linux (`web`, `windows`, `linux`)**: `snapshot` is not supported yet; use `source` instead.

Refs stay valid for the commands that follow; the last snapshot's table is saved under `<target.artifacts>/refs/`. An action looks at the screen again before it touches an element: one that moved is found where it is now, one under the keyboard is scrolled into the open, and one that is gone is an error that asks for a new snapshot. Pass `eN@<hash>` to accept only the refs of one particular snapshot. A ref names something already found, so `expect_visible`, `expect_absent`, and `expect_text` take a `text`, `id`, or `accessibility_id` instead.

## One document for whole journeys

The unit of composition is the [control document](https://leptoskit.dev/schemas/control.schema.json): a target and ordered steps, stopping at the first failure. `device run` reads it from a file or standard input:

```json
{
	"schema_version": 1,
	"target": {
		"kind": "ios_simulator",
		"device": "278DD3BE-CDCE-4D60-B5CE-A998A979A078",
		"application": { "kind": "identifier", "value": "dev.example.app" }
	},
	"steps": [
		{ "action": "boot" },
		{ "action": "start_app", "identifier": "dev.example.app" },
		{ "action": "tap", "locator": { "by": "text", "value": "Sign in" } },
		{
			"action": "expect_visible",
			"locator": { "by": "accessibility_id", "value": "email" }
		},
		{
			"action": "enter_text",
			"locator": { "by": "accessibility_id", "value": "email" },
			"text": "a@example.com"
		},
		{ "action": "screenshot", "label": "sign-in filled" },
		{ "action": "logs", "minutes": 2 }
	]
}
```

```sh
leptoskit device run journey.json
cat journey.json | leptoskit device run
```

A file can also hold only the steps, with the target as options, and both `application` and `locator` have a short form: `"@e3"` is a ref from the last snapshot, and any other string is visible text.

```sh
echo '[{"action": "tap", "locator": "Sign in"}, {"action": "snapshot"}]' |
	leptoskit device run --device emulator-5554 --app dev.example.app
```

The reply reports every step with its status, any text it read, and its artifact paths; screenshots are real pixels and sources are the real accessibility tree or DOM.

### The steps

Driver steps work through one W3C session per run: `tap`, `double_tap`, `hold`, `enter_text`, `type_text`, `press_key`, `scroll`, `scroll_to`, `back`, `rotate`, `swipe`, `drag`, `expect_visible`, `expect_absent`, `expect_text`, `alert_text`, `accept_alert`, `dismiss_alert`, `screenshot`, `source`, `native_command`, and `perform_actions` for raw W3C action sequences. `locator` picks controls by `accessibility_id`, `text`, `id`, `xpath` everywhere, `css` on websites, or `ref` (`e1` / `@e1` from the last `snapshot`) for `tap`, `double_tap`, `hold`, `enter_text`, `drag`, and the `within` of `scroll`. On Android these steps run through `adb`, without a session, unless the document needs one for something else.

`press_key` takes `enter`, `tab`, `escape`, `backspace`, `delete`, `space`, the arrows (`up`, `down`, `left`, `right`), `pageup`, `pagedown`, `home`, `end`, one character, or a combination such as `cmd+a`, and with `times` presses it several times. On phones it also presses their buttons: `home`, and on Android `back`, `recents`, `volume_up`, and `volume_down`. `scroll` moves 0.6 of a screen unless `pages` says otherwise, and reports when nothing moved. `scroll_to` stops when part of an element's text or its id is on the screen.

`swipe` moves at once from one point to another, which scrolls a page or turns it. `drag` picks something up first, such as an app's icon, a row of a list, or a card on a website: the finger rests (`hold_ms`), moves for 600 milliseconds (`duration_ms`), and rests again before it lets go. The first rest is 800 milliseconds. In an iPhone's apps it is 450, because a longer one opens a menu under the finger and the drag ends on one of its buttons; a web page there needs 700. Each end of a drag is a locator, or a point as `"200,640"`, `[200, 640]`, or `{"x": 200, "y": 640}`:

```json
{ "action": "drag", "start": "@e3", "end": "200,640" }
```

A row that is dropped on another one takes its place in some lists and ends up inside of it in others. To move a row in its list, end the drag between two rows with `before` or `after`, or on the command line with `--before` or `--after`:

```json
{ "action": "drag", "start": "Milk", "end": { "after": "Eggs" } }
```

On an iPhone's home screen, neither LeptosKit nor Apple's own UI tests could move an icon in the iOS 27 simulator: the finger opens the search or turns the page.

Device steps need no driver at all: `boot` and `shutdown` manage simulators and emulators, `start_emulator` starts Android in the background and waits for the serial, `start_app` and `stop_app` launch and terminate installed apps, `install_app` installs an `.apk`, `.ipa`, or `.app` (on the desktop it checks that the path exists), `open_app` launches that app, `snapshot` captures a compact accessibility tree with refs via `adb` on Android (or through the driver session on iOS, macOS, and when `driver: true`), `wait` sleeps up to 60,000 milliseconds, `open_url` opens a URL or deep link on Android and iOS simulators, `set_appearance` switches `light` or `dark` mode on Android and iOS simulators, `clear_app_data` runs `pm clear` on Android, `device_screenshot` captures the whole screen, `device_tap`, `device_swipe`, and `device_key` inject input on Android, and `logs` reads recent `logcat` or unified logs.

`tap_point`, `double_tap_point`, `long_press`, `pan`, and `pinch` are driver steps, and on Android they go through `adb` like the others. A tap does not move. A long press holds for 600 milliseconds when you leave the duration out, which is past a 500 millisecond long press. A pan drags from `start` to `end`. A pinch moves two pointers from `start_span` apart to `end_span` apart around one point. `inject_tap`, `inject_long_press`, `inject_pan`, and `inject_pinch` do the same without a UI session: `adb` on Android, including a two-finger pinch, and `xdotool` on Linux for the one-pointer gestures. `xdotool` cannot pinch.

## A sanity pass

`leptoskit device sanity` installs the package when you pass `--path`, opens `--app`, then runs the gestures that target can inject, and takes a screenshot when the injector can capture one.

| Target                      | Default injector | Gestures                    |
| --------------------------- | ---------------- | --------------------------- |
| Android, emulator or device | `adb`            | tap, long press, pan, pinch |
| iOS simulator, iOS device   | UI session       | tap, long press, pan, pinch |
| Linux                       | `xdotool`        | tap, long press, pan        |
| macOS, Windows              | UI session       | tap, long press, pan        |

`--driver` uses the UI session instead, which is how Linux pinches. A mouse session on macOS or Windows has one pointer, so pinch is reported as omitted rather than run. The reply is one JSON document: the step outcome, plus `gestures`, `omitted`, `arena`, and `notes`.

Android's widget backend and Linux feed those pointers into the [gesture arena](38-gestures.md#where-it-runs). A tap, a 600 millisecond hold, an 80 point drag, and a two-finger pinch are the same gestures `Gesture::tap`, `Gesture::long_press`, `Gesture::pan`, and `Gesture::pinch` recognize. On iOS, macOS, and Windows, and in the Android app that `leptoskit build` makes, the widgets still receive presses and clicks; the controller injects the other gestures for the operating system.

### What each target needs

| Target          | Id             | UI steps need                             | Device steps work                                                            |
| --------------- | -------------- | ----------------------------------------- | ---------------------------------------------------------------------------- |
| `ios_simulator` | simulator UDID | Appium with XCUITest                      | boot, shutdown, apps, open_url, set_appearance, screenshot, logs             |
| `ios_device`    | device UDID    | Appium with XCUITest                      | apps, (snapshot and screenshot via the UI session)                           |
| `android`       | adb serial     | nothing more than `adb`                   | everything, including snapshot, ref tap/text, open_url, appearance, and logs |
| `macos`         | —              | Appium with Mac2, `--app` bundle id       | none; drive the app through the session                                      |
| `windows`       | —              | Appium driver, `--app` or `--desktop`     | none; drive the app through the session                                      |
| `linux`         | —              | KDE AT-SPI driver, `--app` or `--desktop` | none; drive the app through the session                                      |
| `web`           | —              | the browser's own driver, spawned         | none; the session covers the page                                            |

Native UI sessions expect an Appium server at `LEPTOSKIT_APPIUM_ENDPOINT` (default `http://127.0.0.1:4723`) — the same provisioned drivers the native tests use. Website sessions spawn `chromedriver`, `geckodriver`, or `safaridriver` themselves (Safari needs "Allow remote automation" enabled once in Safari's Developer settings), run headless unless `headless` is `false`, and clean both the browser and the driver up when the run ends. Device steps shell out to the platform tools directly, so they work with no Appium server at all.

When no Appium server answers, the error says how to install and start one:

```sh
npm install --global appium
appium driver install xcuitest   # iPhones and iPads; mac2 for Mac apps
appium
```

HarmonyOS devices cannot be driven yet; the experimental ArkUI host has no automation driver.

### Mac apps

A Mac shows many apps at once, so open one first, by its name or its bundle id. The commands after it are for the same app:

```sh
leptoskit device apps --kind macos                             # what is installed, by name and id
leptoskit device open TextEdit --kind macos --show
leptoskit device enter-text @e1 "Dear Ada" --kind macos
leptoskit device press-key cmd+s --kind macos --show
```

`--app Preview` sends a command to another app, and the ones after it too. LeptosKit remembers the app where it keeps the refs, in `target/leptoskit-control` of the directory you are in, so name it again when you change directories.

The Mac needs two things first. Someone with an administrator's password runs `automationmodetool enable-automationmode-without-authentication` once, which lets tests control apps. And the screen has to be unlocked for as long as you use it.

A command works with the app as it is and leaves it open, so nothing that wasn't saved is lost between two commands. LeptosKit moves the real mouse and types on the real keyboard, so nobody else can use the Mac at that moment.

**Windows.** A snapshot lists the windows from front to back, each with what a person sees of it. One further back says `behind another window`: tap it to bring it to the front. A dialog that hangs from a window has to be answered first, so it is all that the snapshot shows of that window. A question from a web page is a `dialog` in the snapshot, and the page does nothing else until you answer it.

**Menus.** Tap a menu, then its item: `tap File`, `tap "Export as PDF"`. While a menu is open, the snapshot shows only the menu, because it takes every click. `escape` closes it. Some items show only while `option` is held, such as "Save As…" in place of "Duplicate". The snapshot lists both, and a tap on either holds the key if it has to. An item can't be tapped while its menu is closed, and the error then says which menu it is in. A shortcut such as `cmd+s` saves you the menu.

**Clicks.** `hold` without a time is a right click, which opens the menu of what is under the mouse. `double_tap` (`double-click` works too) is a double click: it opens a file in Finder and selects a word in a text.

**Controls.** `enter-text` picks from a pop-up menu too, by the name of the choice (`enter-text "File Format" "Plain Text"`), and moves a slider to a part of its length (`"70%"`). `back` presses `cmd+[`, which goes back in Finder, Safari, and System Settings.

**Saving a file.** `press-key cmd+s` asks a new document for its name. `enter-text "Save As" "/Users/ada/Notes/list"` goes to the folder and types the name. Then tap `Save`. In Apple's apps `cmd+shift+s` doesn't open this panel, but duplicates the document. In a panel that opens a file, `cmd+shift+g` opens a field for its path.

**Text.** `enter-text` looks at the input afterwards, and types the text again if letters are missing. Programs that listen to the keyboard, such as launchers and dictation tools, sometimes swallow one. `type-text` doesn't look, because it only types where the focus is.

macOS doesn't tell LeptosKit where a word in a text is, so you can't tap one by its name. Search for it to select it: `press-key cmd+f`, `type-text closed`, `press-key enter`, `press-key escape`.

A line with characters outside of plain English text, such as é, →, or 🎉, is pasted, because many apps get those wrong when they are typed. LeptosKit puts the line on the Mac's clipboard, waits until the app has taken it, and then puts back what you had copied. If the app hangs, LeptosKit doesn't put it back, because the app could still paste it. On a Mac that you reach over the network it can put back only one text, picture, or link. A field that forbids pasting doesn't take such a line.

**Scrolling.** `scroll` turns the wheel over the largest part of the front window that scrolls, or over the one that `--within` names. `scroll-to` looks through all of them.

**Links.** `open-url` opens a link in the default browser, or with `--app Safari` in the app you name.

**Screenshots.** A screenshot shows only the windows and open menus of the app that you named. What lies between them is grey, so other windows stay private. The picture has one pixel for each point, and LeptosKit says where it starts: `add 24 to its x and 136 to its y` turns a place in the picture into one for `tap --at`. You need that when the snapshot doesn't list what you want to click. On a Retina screen, a picture with all of its pixels is saved beside it, with `-2x` in its name. On a screen to the left of the first one, or above it, coordinates are negative, as in `tap --at -201,-730` or `swipe --from -200,40 --to -200,400`.

**Wrong places.** An app can tell others the wrong places of what it shows. Apple's Chess lists its squares upside down, so a tap on `e2` clicks `e7`. When nothing changes after a click, the snapshot ends with a line that says so: take a screenshot, and click the place that you see with `tap --at`.

## Devices on other machines

Your build machine is not always the machine with the phone plugged in. A Linux workstation may drive an iOS simulator or an Android phone attached to a Mac across the network, or a shared lab machine with several devices on USB. Registering that machine once as a named **remote** makes its devices appear beside local ones without installing anything extra on the remote machine.

```sh
leptoskit device remote add studio ssh://macbookpro
leptoskit device remote check studio
leptoskit device list
leptoskit device screenshot --device SM02E4060324957
leptoskit device logs --device SM02E4060324957 --tail 100
```

When `--device` matches a device on only one machine and every configured remote returned a complete listing, `leptoskit` picks that machine automatically. When the same id exists on more than one machine (such as `emulator-5554` or `host`), it lists those machines and asks for `--remote <name>` or `--local`. If any configured remote did not answer or returned an incomplete listing (for example, `adb devices` failed or timed out), a single match cannot prove uniqueness, so the command fails, names the affected remote(s) and failed listing(s), and asks you to pass `--remote <name>` or `--local`. Pass `--local` on any device command to target this machine only and skip remote discovery (conflicting with `--remote`), or pass `--kind` alongside `--remote` to skip remote discovery altogether.

`leptoskit device list` queries local tools and every configured remote concurrently. Pass `--local` to skip remotes, or `--remote <name>` (repeatable) to query only those remotes alongside local devices. Unreachable remotes and remotes with incomplete listings are printed after the table with the reason rather than failing the whole listing.

To find candidate SSH machines automatically from online non-mobile Tailscale peers and concrete `Host` entries in `~/.ssh/config`, run:

```sh
leptoskit device remote scan        # probe candidates and print what answered
leptoskit device remote scan --add  # register reachable hosts that have device tools
```

Manage registered remotes with `leptoskit device remote list`, `leptoskit device remote check [<name>]`, and `leptoskit device remote remove <name>`. Remotes are stored in one user-level file at `$XDG_CONFIG_HOME/leptoskit/devices.toml` (or `$HOME/.config/leptoskit/devices.toml`):

```toml
[remotes.studio]
url = "ssh://macbookpro"
# Optional: Appium's address on that machine (default http://127.0.0.1:4723)
appium = "http://127.0.0.1:4723"
# Optional: extra directories to search for platform tools on that machine
path = ["/opt/android/platform-tools"]
```

Control documents, CLI target flags, and MCP calls refer to a remote only by its registered name (never a URL), so a document or agent call cannot open connections to an unregistered machine:

```json
{
	"schema_version": 1,
	"target": {
		"kind": "android",
		"device": "SM02E4060324957",
		"remote": "studio"
	},
	"steps": [
		{ "action": "device_screenshot", "label": "home" },
		{ "action": "logs", "tail": 50 }
	]
}
```

### What each transport needs and what does not work

| Transport                  | What the remote needs                                                                               | What works                                                                                                                              |
| -------------------------- | --------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| `ssh://[user@]host[:port]` | Non-interactive SSH key login (`BatchMode=yes`) and the platform tools (`adb`, `xcrun`, `emulator`) | Simulators, iPhones, Android devices and emulators, AVDs, macOS/Linux desktop host, package uploads for `install_app`, and Appium steps |
| `adb://host[:port]` (5037) | A reachable `adb` server over TCP and a local `adb` binary                                          | Android devices and emulators through `adb -H host -P port`; driver steps need an explicit `target.endpoint`                            |

On `ssh://` remotes, driver steps open a local SSH port forward to the remote's `appium` address (`http://127.0.0.1:4723` by default; `remotes.<name>.appium` only accepts `http://`) unless `target.endpoint` is set, and close it when the run ends. An explicit `target.endpoint` (or `--endpoint`) is used **exactly as given** even when the target names a remote, without opening an SSH tunnel — so it must be an address reachable from this machine that reaches the Appium server on that remote (for example, a direct `https://` Appium server). Screenshots, sources, and logs are always saved locally in the run's artifacts directory.

Current limits for remotes:

- **Remote Windows machines** are not supported.
- **Remote browsers** are not listed or spawned through remotes; pass `--endpoint` (or `target.endpoint`) to drive a remote WebDriver server instead.
- **Remote Linux pointer injection and binary launch**: `inject_tap`, `inject_long_press`, `inject_pan` (which use `xdotool`), and `open_app` cannot drive a remote Linux desktop without a display session; use a UI driver session instead.
- **`adb://` remotes** handle Android devices only — they do not list or control iOS simulators, physical iPhones, AVDs, or desktop hosts, and cannot start or shut down emulators (use an `ssh://` remote for emulator lifecycle commands).

## Agents: MCP

`leptoskit mcp serve` speaks the Model Context Protocol on standard input and output, the way MCP clients launch servers:

```json
{
	"mcpServers": {
		"leptoskit": { "command": "leptoskit", "args": ["mcp", "serve"] }
	}
}
```

Five tools cover device control: `list_devices` reports the merged local and remote inventory (accepting optional `local` and `remotes` filters), `control` runs a whole document (its JSON Schema ships with the tool, so clients validate journeys before sending them), `snapshot` returns the compact screen tree with `@eN` refs for `tap` and `enter_text`, `screenshot` returns the capture as image content (scaled so its longest edge is at most `max_edge` pixels, default `1568`, `0` for original resolution) alongside the full-resolution artifact path, original and returned dimensions, and per-axis coordinate scale factors (`scale_x` and `scale_y`), and `read_logs` reads recent Android or iOS simulator logs (accepting an optional configured `remote` name).

`control`, `snapshot`, and `read_logs` answer in plain text, with a numbered line for each step and the screen as `snapshot` prints it. The first four screenshots of a run come along as pictures.

```text
1. open_app: done
2. tap: tapped button "General" at 201,406
3. snapshot:
screen 402x874 hash=a5f41b914255
navbar "General"
  @e1 button "Settings" id=BackButton
…
```

MCP clients give up on a tool that takes too long, often after a minute, while a first iPhone session can take several. A run that isn't finished after 50 seconds therefore answers "Not done yet" and carries on. The same call again returns its result, without running the steps twice.

`leptoskit mcp http --port 7331` accepts the identical JSON-RPC messages as POST bodies on loopback — no MCP client required. The first start generates a bearer token, prints it once, and keeps it in a private file under your configuration directory; every start after that reuses it. Point your client's HTTP entry at the server with that token in an `Authorization` header:

```json
{
	"mcpServers": {
		"leptoskit": {
			"type": "http",
			"url": "http://127.0.0.1:7331",
			"headers": { "Authorization": "Bearer <the token from the printed path>" }
		}
	}
}
```

Direct calls carry the same header:

```sh
curl -s http://127.0.0.1:7331/ -H 'authorization: Bearer <the token>' -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"tools/call",
  "params":{"name":"control","arguments":{"target":{"kind":"web","url":"https://example.com"},
  "steps":[{"action":"screenshot","label":"landing"}]}}}'
```

Send every message with `content-type: application/json`. The server refuses anything a web page could send, so a site open in your browser cannot drive your devices: requests that carry an `Origin` header, other content types, and `Host` names other than the address it listens on. The tools drive real devices and spend your stored cloud credential, so requests without the token are refused before any tool runs — another user on the machine or a sandboxed process cannot use them just because it can reach the port. It listens on loopback by default; `--address` can expose it to the network, where the token travels in plain-text headers, so only do that on a network you trust.

The same document reaches all three surfaces: flags build one for a single command, `device run` takes the file, and the MCP tools take it as tool arguments.

## Agents: debugging a running app

A screenshot shows what went wrong on screen, but not why: which node is too wide, which class it has, which line built it, or what the query cache holds. `leptoskit dev` starts a devtools hub, and apps running with leptoskit's devtools report their element tree, layout, queries, and named state to it. The same `leptoskit mcp` server reads them through ten more tools. `leptoskit debug` prints the same tree, errors, and commits in the terminal, and `leptoskit debug open` prints the hub address so you can open the inspector.

| Tool                | What it does                                                                                                 |
| ------------------- | ------------------------------------------------------------------------------------------------------------ |
| `devtools_sessions` | Lists the apps reporting to the hub: id, app, platform, device, and what each can show.                      |
| `inspect_tree`      | Prints the element tree one node per line, with kind, text, classes, frame, and source line, to a `depth`.   |
| `inspect_node`      | Returns one node as JSON, with its match key, parent, source, frame, classes, text, and children.            |
| `explain_styles`    | Returns a node's active classes, and the declarations they resolved to when the app sends them.              |
| `query_cache`       | Returns the query cache and mutations, or one `key`.                                                         |
| `navigate`          | Opens a route in the app, such as `/settings`.                                                               |
| `highlight`         | Highlights a node; with `all_sessions`, the same node on every platform the app is running on, by match key. |
| `set_state`         | Sets a piece of named state the app exposes to the devtools. On native, a hot reload resets it.              |
| `runtime_errors`    | Lists plugin calls that failed or were cancelled, and server attempts that recorded an error.                |
| `performance`       | Lists render commits, and layout and draw time while profiling is on.                                        |

For example, with the web page and the iOS simulator both running under `leptoskit dev`, an agent asks for the iOS tree and then highlights a row everywhere:

```json
{ "name": "inspect_tree", "arguments": { "session": "ios", "depth": 3 } }
{ "name": "highlight", "arguments": { "session": "ios", "node": 42, "all_sessions": true } }
```

`session` takes a session id or the start of one, a platform such as `web` or `ios`, or the app's name. Leave it out when only one app is reporting; when several are, the tool lists them. Run the MCP server from the project: the tools find the hub through `.leptoskit/devtools.json`, which `leptoskit dev` writes, and say "no hub is running — start `leptoskit dev`" when there is none.
