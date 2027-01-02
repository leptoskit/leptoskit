# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Breaking changes

#### Run local Android apps with apksim

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2007](https://github.com/leptoskit/leptoskit/pull/2007)

With Google’s Android CLI on an Apple Silicon Mac or x86-64 Linux, `lk dev --platform android` and `lk device boot` can start one APK without a VM. Screenshots, input, snapshots, hot reload and DevTools use the running instance. Use `--android-runtime emulator` for a full Android virtual device.

You can switch projects without shutting down apksim. Starting a different app stops the previous one. Debug Android builds for arm64 on Apple Silicon Macs use mio’s pipe waker so DevTools can finish a hot reload.

`lk test run` runs self-terminating test APKs in apksim. Standalone test programs still need a device or emulator with a shell.

**Breaking Rust API change.** Add `android_runtime: None` to `cli::Command::Dev`, `dev::Options`, `testing::RunArgs`, `device::DeviceCommand::Boot` and `control::Step::StartEmulator`. Wrap an existing boot ID in `Some`, or use `None` for local Android. Handle `inventory::DeviceKind::AndroidApksim` in exhaustive matches.

#### Record a mobile screen on demand

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1983](https://github.com/leptoskit/leptoskit/pull/1983)

Run `lk device record clip.mp4 --device emulator-5554 --seconds 5` to capture a local Android phone or emulator. For an iOS simulator, use its UDID and a `.mov` path. Both work without a window. The `device_record` step saves the clip as an artifact in JSON and MCP control runs.

**Breaking Rust API change.** If you match these enums exhaustively, add an arm for `leptoskit_cli::device::DeviceCommand::Record { target, path, seconds }` or `leptoskit_testing::control::Step::DeviceRecord { seconds }` in the corresponding match.

### Features

#### Commands on a Mac go to the app you used last

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1811](https://github.com/leptoskit/leptoskit/pull/1811)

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

- **Agents can double-click.** `lk device double-tap "Report"`, or `double-click`, taps an element twice in a row: on a Mac it opens a file in Finder or selects a word in a text, on a phone it zooms in on a map or a photo, and a web page gets a `dblclick`. `--at 120,300` does it at a place. In documents and for the MCP tools the steps are `double_tap` and `double_tap_point`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1811](https://github.com/leptoskit/leptoskit/pull/1811)

#### Start mobile devices in the background

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1983](https://github.com/leptoskit/leptoskit/pull/1983)

`leptoskit dev` and `leptoskit device boot` now start Android emulators and iOS simulators without opening a window. Screenshots still work. Pass `--headful` to see a new device, or set `target.headless` to `false` in a control document. On SSH the window opens on the remote host.

`dev` prints the device ID and the command to shut it down. Running devices stay as they are. Android tests also skip the boot animation when they start an emulator.

On Apple Silicon Macs, new local headless Android emulators use the host GPU at 30 Hz. Set `LEPTOSKIT_EMULATOR_PROFILE=full` to keep the usual renderer and refresh rate without opening a window.

**Breaking Rust API change.** When constructing `leptoskit_cli`'s `dev::Options`, `cli::Command::Dev` or `device::DeviceCommand::Boot`, add `headful: false` for the new default. Use `headful: true` to keep the previous visible `dev` launches. In exhaustive patterns, bind `headful` or use `..` to ignore it.

- **Drag an icon or a row somewhere else.** `lk device drag "@e3" 200,640` picks something up and puts it down elsewhere: an app's icon, a row of a list, or a card on a website. Each end is a ref, visible text, or a point, and `--before` or `--after` puts a row between two others in its list. `swipe` can't do that, because it moves at once and the page scrolls instead. On a website the pointer moves in small steps, so pages that follow it themselves notice the drag too. Agents have the same step as `drag` in `lk mcp serve`. On Android the finger keeps still long enough at the end for the newest Chrome to drop a card. A slow `swipe` through a driver, as on an iPhone, no longer takes twice the time it was given. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)

### Fixes

- **Find a heading that its page or section is named after.** `lk device tap "Making tea"` said that two elements matched when a web page had the same title as its heading, and `"Done"` did when a section was named after the heading in it. The heading counts now, and a second one beside it is still a question. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)

#### A Mac app stays open between commands

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1778](https://github.com/leptoskit/leptoskit/pull/1778)

Every `lk device` command with `--kind macos` started the app anew and quit it afterwards, and what wasn't saved went with it. Now a command works with the app as it is, and leaves it open.

On a Mac whose screen is locked, a command says so after ten seconds. It had tried for a minute and then said that the driver's process had probably crashed.

#### Read and use web pages in the newest Chrome on Android

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)

Since version 158, Chrome on Android keeps what is on a web page from every program but a screen reader. `lk device snapshot` showed only its toolbar there, and no step found a button or an input on the page. LeptosKit now asks the page itself, over the connection that `chrome://inspect` uses: it reads headings, texts, buttons, inputs, drop-downs, boxes, and sliders, and types into the page in any language. A page's own question, such as "Delete this project?", stays open meanwhile, and what a form says about a wrong input is there to read as well.

Before version 158, a page that was opened five seconds after the first look could show its title and nothing else. It is read the same way now, without a trip to the home screen. Where an app's web view has no such connection, LeptosKit still makes that trip, and it no longer fails on Android 10 to 13.

In the Chrome of 2021 that the emulators of Android 11 and 12 come with, an input went missing from the snapshot once it was tapped, and text such as "Zoë" could not be typed into one. Both work now, there and in the versions since.

- **Any character can be typed into a Mac app.** `lk device enter-text` and `type-text` with `--kind macos` got most characters outside of ASCII wrong: "Zoë" could become "Zoe" in Safari, and "→", Russian, Japanese, and emoji became other characters in every app. A line with such characters is now pasted. What you had copied before is on the clipboard again as soon as the app has taken the text. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1781](https://github.com/leptoskit/leptoskit/pull/1781)

#### Faster apksim control, view trees, and emulator fallback

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2008](https://github.com/leptoskit/leptoskit/pull/2008)

Driving an Android app on `apksim` now reads the same labels, controls, popups, and scroll bounds as the Android Emulator, runs significantly faster, and falls back cleanly to the Android Emulator if automatic startup fails.

- `apksim` snapshots now read droidsim's `desc` content descriptions, normalize LeptosKit Android widget classes (`NativeLabel`, `PressButton`, `PressFrame`, `NativeTextArea`, `NativeNumberField`, `NativeCheckBox`, `NativeSlider`, `NativeScrollView`, `NativeSelectSpinner`), emit display dimensions on `<hierarchy>`, show only focused popup/dialog windows with clickable `ListView` rows, and clip `ScrollView` descendants to the visible viewport so partially scrolled fields do not tap behind bottom bars.
- Multi-step `lk device` journeys cache the resolved `apksim` instance and display size seeded from snapshots, combine `CTRL+A` + `DEL` into a single clear call (skipping clearing when a field is already empty), support multiline `\n` text entry, preserve Unicode/emoji on headless Linux hosts with non-UTF-8 locales, clean up ephemeral `lk-*` sandboxes on shutdown, and return a clear message pointing to `lk device open` when no app is running yet.
- Automatic Android launches (`lk dev` and `lk device boot` without `--android-runtime`) now fall back to the default Android Emulator if `apksim` fails to boot, `ANDROID_HOME` no longer shadows `ANDROID_SDK_ROOT` or `PATH` when stale, and `lk doctor` reports emulator fallback status when the Android CLI or `apksim` is unavailable.

- **Notice when a command fails on a Mac behind Tailscale SSH.** Tailscale's own SSH server on a Mac reports that every command succeeded. On such a remote, `lk device` took a failure for an empty answer: an Android device's first snapshot ended with "accessibility tree XML was empty", because LeptosKit never learnt that its helper wasn't there yet. The exit code now comes back in words as well, so failures on every `ssh://` remote are noticed and explained. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)
- **An interactive snapshot says that there are texts.** `lk device snapshot --interactive` prints only what can be acted on. It now ends with a line that says so when there are texts as well, and its hash changes when one of them does. Before, a page that answered a tap with a text looked unchanged, and an agent tapped a second time. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)

#### Fields under an iPhone's keyboard stay reachable

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)

A tap on a field that the keyboard hides could press the page's own "Done" instead, which saved a new contact half filled in. It happened while the keyboard was still below the screen, sliding in or with a hardware keyboard attached: a bar as large as the page then counted as the bar on top of the keys. LeptosKit now ignores such a keyboard and such a bar, and closes the keyboard only with a "Done" that belongs to it.

`lk device snapshot` also left out what the keyboard hides on a page that lies over another one. It shows it again, marked `under-keyboard`.

#### Text typed into a Mac app keeps all its letters

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1811](https://github.com/leptoskit/leptoskit/pull/1811)

Programs that listen to the keyboard, such as launchers and dictation tools, can swallow a letter while LeptosKit types: "Dear Ada" arrived as "DearAda". `lk device enter-text` now compares what the input shows with the text, and types it again if letters are missing. If the input leaves them out itself, as one for numbers does with spaces, the answer says what it shows.

`--device host`, as `lk device list` calls the computer, and no `--device` at all now share their refs. The error of a command that names no app says to add `--app`.

- **Mac apps are found by name on another Mac too.** `--app TextEdit` and `lk device open TextEdit` now also work on a Mac that you reach with `--remote`, where only the bundle id did. `lk device apps --kind macos` lists the apps of a Mac. A name that no app has is an error that lists the choices. Before, macOS asked the person at the Mac to pick an app, and the command waited for that. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1782](https://github.com/leptoskit/leptoskit/pull/1782)

#### Control a Mac's apps the way a person does

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1778](https://github.com/leptoskit/leptoskit/pull/1778)

`lk device` and the MCP server now work with Apple's own Mac apps, such as TextEdit, Finder, Preview, Calculator, and System Settings:

- A snapshot shows what a person sees: windows from front to back, rows by their names, inputs by the words in front of them, and a menu only while it is open. It used to list every item of every closed menu, and most controls had no name.
- `hold` is a right click, `enter-text` picks from pop-up menus and moves sliders, `scroll` turns the wheel, `back` presses `cmd+[`, and `delete` deletes backwards, as the key on a Mac does.
- An error about an item of a closed menu says which menu it is in, and a menu that is longer than the screen scrolls to the item you tap.
- `lk device open-url` opens links on a Mac, with `--app Safari` in the app you name.
- A screenshot shows only the app that you named. The rest of the screen is grey, so other windows stay private.

The guide has a section on [Mac apps](https://leptoskit.dev/docs/controlling-devices#mac-apps).

- **See whether a box on an Android page is ticked.** Chrome on Android tells only a screen reader whether a checkbox, a radio button, or a switch on a web page is on, and how far a slider goes. `lk device snapshot` therefore showed a ticked box as an empty one, and an agent ticked it again and again. LeptosKit now asks the page itself. Where that isn't possible, as in the web view of most apps, the box says `state unknown`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

#### Agents find device control, and what is off the screen

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1752](https://github.com/leptoskit/leptoskit/pull/1752)

Agents that use the CLI or its MCP server are now told that LeptosKit controls devices: any app on simulators, emulators, phones, and desktops, and websites. `lk skill show device-control` has it on one page, `lk mcp serve` explains it when an agent connects, and `lk device --help` begins with the loop to follow and the commands used most.

```sh
lk skill show device-control
```

A step that names something beside the screen, further down the page or on another page of an iPhone's home screen, now scrolls to it first. `scroll-to "Settings"` on the home screen goes to the page with Settings instead of opening the search.

#### Android screens are read five times faster

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1756](https://github.com/leptoskit/leptoskit/pull/1756)

`lk device snapshot` and the steps that look for an element take about half a second on Android where they took three, and they also read a screen that never stands still, such as a running timer or the "About phone" page, where `uiautomator` gives up. The snapshot now tells where a slider is, what is a heading, whether a menu is expanded, the suggestions that lie over an app, and what the keyboard covers.

Text in any language and emoji, `source`, and the names of the apps need no driver on Android any more: `lk device open "YT Music" --device <ID>` opens the app that has this name under its icon. LeptosKit puts a small helper in the device's `/data/local/tmp` for this, and installs nothing.

The first start of an app on a slow emulator no longer fails after two seconds, and neither does one that begins by asking for a permission. When an app really doesn't come to the front, the error says what is there instead.

#### Drive phones with refs that stay valid

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1746](https://github.com/leptoskit/leptoskit/pull/1746)

`lk device snapshot` prints refs such as `@e3`, and every later command takes them, on iPhones as on Android:

```sh
lk device snapshot --device "$ID" --app com.example.app
lk device tap @e3 --device "$ID" --show
lk device enter-text @e5 "ada@example.com" --device "$ID"
```

Before it touches an element, a command finds where that element is now. It scrolls it out from under the keyboard, and it taps a wide settings row on its switch. `--show` prints the screen afterwards.

- An app, a text, a URL, and a colour mode are plain arguments: `open com.example.app`, `type-text "Ada"`, `open-url https://example.com`, `appearance dark`. The options still work.
- New commands and steps: `press-key`, `scroll`, `scroll-to`, `hold`, `back`, `rotate`, and `swipe`; `tap --at X,Y`; `screenshot --out PATH`.
- `lk device run` takes the file as its argument, a file with only the steps, and the target as options. A locator can be `"@e3"` or `"Save"`, and an application `"com.example.app"`.
- `enter_text` by ref replaces the text of the input. It used to add to it.
- Android finds elements by text and id, types, and presses keys without Appium.
- Snapshots leave out scroll bars, keyboard keys, and what a sheet covers, and say what is further down the page.

#### Control phones faster, by app name, in plain words

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1751](https://github.com/leptoskit/leptoskit/pull/1751)

An action that prints the new screen takes 3 to 5 seconds on an iPhone simulator, where it took 8 to 22. The accessibility tree is read as JSON, which WebDriverAgent writes much faster than XML, and a session opens without collecting the device's log.

```sh
lk device apps --device "$ID"
lk device open Settings --device "$ID" --show
lk device enter-text Volume "70%" --device "$ID"
```

- `lk device apps` (`list_apps` in a document) lists the installed apps. Every command that takes an app also takes its name.
- `enter-text` sets sliders, and the wheels of an iPhone's date and time pickers.
- `snapshot` lines up everything on one level, calls headings `heading`, keeps the name of a card that is partly scrolled away, and gives a web page's drop-down a ref.
- `swipe 200,600 200,200` and `screenshot home.png` work without options.
- The MCP tools `control`, `snapshot`, and `read_logs` answer in plain text in place of JSON, with up to four screenshots as pictures. A run that takes longer than 50 seconds answers "Not done yet", and the same call again returns its result.
- When no Appium server answers, the error comes after 10 seconds and says how to install and start one. When a Mac asks for a password before its apps may be controlled, the error says so.
- `rotate` turns the phone back and says why when the app on the screen has only one orientation.

#### Tooltips, hover styles and right-clicks in desktop windows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1533](https://github.com/leptoskit/leptoskit/pull/1533)

- `Element::tooltip("Rename")` shows the platform's own tooltip: `title` in a browser, and the system tooltip in macOS, Windows, and Linux windows.
- `hover:` classes now apply in macOS, Windows, and Linux windows, as they do on the web. The window restyles the element itself, so moving the pointer never runs the app. `NativeSurface::hover` and `NativeSurface::hovered` do the same for a custom host.
- `Element::on_hover` and `Element::on_context_menu` report from macOS, Windows, and Linux windows, which ignored them before. On Windows the menu key reports as well, and on a Mac so does a Control-click.
- `DirectHost` now applies `active:` and `hover:` classes too, and `WidgetTester` has `hover` and `leave`.
- Only elements that use one of these are tracked (`RareProps::tracks_hover`, `tracks_context_menu`, and `tooltip`), and phones and watches are never sent them.

#### Mirror controls, grids, and sideways scrolling

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1567](https://github.com/leptoskit/leptoskit/pull/1567)

In a right-to-left language, sliders and progress bars fill from the right on every platform, the web's `Switch` turns on towards the left, and the left arrow key raises a slider. Grids place their columns from the right on native platforms, as they do in a browser.

A sideways `ScrollView` starts at its right end and reaches everything in it. Its `scroll_offset` and its scroll events count from there too, so a sideways `VirtualList`, `DynamicVirtualList`, or `VirtualGrid` works in either direction without changes.

Generated Android apps declare `android:supportsRtl="true"`, without which Android ignores an app's direction. Set it to `false` in your own manifest to opt out. HarmonyOS apps align and shape right-to-left text.

The terminal now scrolls to a `ScrollView`'s `scroll_offset` and to a revealed element, and so do apps built on the `leptoskit_android` backend.

#### `lk device` finds what is further down a page

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1756](https://github.com/leptoskit/leptoskit/pull/1756)

- On an iPhone, a snapshot tells what is further down a page that ends above a tab bar or a keyboard, as every LeptosKit app with tabs does. `lk device tap "Place order"` scrolls there. Before, such elements were missing from the snapshot, or were touched through the tab bar.
- `enter-text Donation 35%` sets an iPhone's slider to within a percent. It stopped a few percent off before.
- With words and a control of one name on the screen, such as "Media volume" over its slider, commands use the control.
- `tap --at`, `hold --at`, `swipe`, `pan`, `pinch`, and `screenshot` steps work on Android through `adb` alone. They asked for an Appium driver.
- Commands can be written the way the steps are: `lk device enter_text` and `scroll_to`, and also `type` and `press`.
- `lk skill show device-control` prints the page about all this. The installed skill pointed to it without having it.
- An input's value shows where its lines end, as in `value="First\nSecond"`. A line break looked like a space, so an agent took the input for a single line.

#### Follow the text size people set on their device

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1582](https://github.com/leptoskit/leptoskit/pull/1582)

Text in an iOS, Windows, or Linux app now grows with the text size the person chose in their device's settings, as it already did in a generated Android app. The app measures the larger text and lays the screen out again, also when the setting changes while it runs.

A new iOS, Windows, or Linux app does this by itself, and so does an existing iOS app after its next build. In an existing Windows or Linux app, add a line to your host program before it calls `start`:

```rust
// linux/src/main.rs
if let Some(settings) = gtk::Settings::default() {
	host.set_text_scale(leptoskit::gtk::text_scale(&settings));
}

// windows/src/main.rs
app.set_text_scale(WindowsWindow::text_scale());
```

To follow a change while the app runs, call it again from `connect_gtk_xft_dpi_notify` on Linux, or when `WindowsWindow::take_settings_change` returns true on Windows.

`NativeSurface`, `WasmHost`, and `DirectHost` have `set_text_scale`, and `leptoskit_gtk::text_scale`, `WindowsWindow::text_scale`, `AndroidBackend::text_scale`, and `leptoskit_uikit::text_scale` read the setting. `UIKitHost` follows it by itself. `WidgetTester::set_text_scale(2.0)` shows a test what someone with text twice as large sees.

### Fixes

#### Web pages in Android's Chrome stay readable

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1757](https://github.com/leptoskit/leptoskit/pull/1757)

Chrome stops telling what is on a web page five seconds after the first look at it, unless a screen reader is on. `lk device snapshot` then showed the toolbar and an empty page. LeptosKit now notices, takes Chrome to the background and back, and reads the page. What was typed and which input has the focus stay as they were.

An Android slider that isn't "clickable" gets a ref too, and its name means the slider even with the same words beside it. When a step does need an Appium driver on Android and none can start, the error says which steps don't.

- **Typing on an iPhone no longer presses the page's Done.** For a moment after typing, iOS reports the keyboard's input view as large as the screen. A command that ran right then took the whole page for covered by the keyboard and pressed "Done" in the navigation bar to close it. In a new contact that saved it half filled in. LeptosKit now goes by the keys. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1757](https://github.com/leptoskit/leptoskit/pull/1757)
- **Screenshots of an iPhone that folds.** `leptoskit device screenshot` failed on a simulated iPhone Duo: it has two displays, and `simctl` takes no picture until it is told which. It now returns the picture of the display that is on, folded or open. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1656](https://github.com/leptoskit/leptoskit/pull/1656)
- **Long web pages on an iPhone stay readable while scrolled.** `snapshot` and `scroll_to` no longer lose the content of a long page in Safari after its first screen has been scrolled away. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1756](https://github.com/leptoskit/leptoskit/pull/1756)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_testing` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Control devices on other machines with named remotes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1357](https://github.com/leptoskit/leptoskit/pull/1357)

`leptoskit device` and `leptoskit mcp` can now discover and control simulators, phones, emulators, AVDs, and macOS/Linux desktops attached to other machines without installing anything on those machines.

Register a remote once in `$XDG_CONFIG_HOME/leptoskit/devices.toml` using `leptoskit device remote add <name> ssh://[user@]host[:port]` or `adb://host[:port]`, inspect configured remotes with `remote list` and `remote check`, or discover Tailscale and `~/.ssh/config` candidates with `remote scan [--add]`. `leptoskit device list` merges local and remote devices concurrently (with `--local` and repeatable `--remote <name>` filters) and reports unreachable remotes instead of failing. Passing a unique `--device <id>` automatically routes commands to the machine holding that device, while control documents and MCP tools (`list_devices`, `control`, `screenshot`, `read_logs`) accept configured remote names only and automatically tunnel Appium traffic over SSH when needed.

#### Compact device snapshots with refs and four device steps

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1380](https://github.com/leptoskit/leptoskit/pull/1380)

`leptoskit device` and `leptoskit mcp` can now read the screen as a compact accessibility tree with short refs (`@e1`, `@e2`, …) and act on those refs without opening an Appium session on Android.

- Add the `snapshot` step (CLI `leptoskit device snapshot` with `--interactive`, `--depth`, `--unchanged-since`, `--driver`, and `--json`; MCP `snapshot` tool), reading Android screens directly via `adb exec-out uiautomator dump /dev/tty` and iOS/macOS screens through the driver session.
- Add `Locator::Ref` (`{"by":"ref","value":"e3"}` or pinned `"e3@<hash>"`, CLI `--locator-ref`) so `tap` and `enter_text` target elements from the last snapshot (`adb` ref tables persist under `<target.artifacts>/refs/`; driver snapshot refs live in memory for a single `device run`).
- Add `wait` (up to 60,000 ms), `open_url` (CLI `device open-url`), `set_appearance` (CLI `device appearance`), and `clear_app_data` (CLI `device clear-app-data`), all routed through configured remotes with proper Android device-shell quoting.
- Scale inline MCP `screenshot` PNGs to at most `max_edge` pixels on the longest edge (default 1568, `0` for original resolution, never upscaling) while keeping the saved artifact at full resolution and reporting original size, returned size, and per-axis coordinate scale factors (`scale_x`, `scale_y`).
- **Behavior change (`start_app` on Android):** every Android `adb shell` invocation now quotes each element of `start_app` `arguments` as a single literal device-shell argument. Control documents that previously packed multiple words into one element (such as `["--es greeting hello"]`) must now pass each token as its own element (`["--es", "greeting", "hello"]`).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

- **`leptoskit debug` prints a running app's element tree, runtime errors, and render commits from the devtools hub, and `leptoskit debug open` prints the hub address for the inspector.** `leptoskit mcp` adds `runtime_errors`, `performance`, and `read_logs`, so an agent can see the tree, the errors, the logs, and the commits of an app that `leptoskit dev` is running, and can still capture a screenshot where the platform allows it. `leptoskit device install` installs an Android package, an iOS app, or checks a desktop path. `leptoskit device open` launches it. `leptoskit device sanity` does both and then injects tap, long press, pan, and pinch on the targets that can produce them: every gesture on Android and on an iOS simulator or device, tap and long press and pan on macOS, Windows, and Linux. Linux pinches through `--driver`. A mouse session cannot pinch, and the reply says so. _Owner:_ Ifiok Jr. · _Introduced in:_ [d161fdf](https://github.com/leptoskit/leptoskit/commit/d161fdf435c8f5e64cfb09f2ff53feec5619c921) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Arrow keys move through tabs and radio cards

_Owner:_ Ifiok Jr. · _Introduced in:_ [bc7c851](https://github.com/leptoskit/leptoskit/commit/bc7c8510366147ca4e256b1a1f3896717f4c50d4) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_aria::Tabs` is now one stop for the Tab key. Only the selected tab is in the Tab order; Left and Right (Up and Down after `.orientation(Orientation::Vertical)`), Home and End move to another tab, select it, and take focus with it.

**Breaking:** the selection callback moved from each tab to the list. Write `tabs.list(move |index| …)` and `tabs.tab(index, label)` where you wrote `tabs.list()` and `tabs.tab(index, label, move |index| …)`. `Tabs` no longer implements `PartialEq`.

`leptoskit_aria::RadioGroup` is new: a choice of one option among several where each option shows any content, such as a card. `RadioGroup::new(id, labels, selected).option(index, content).on_change(…)` becomes an element with `Element::from`. Options carry the `radio` role, their checked state and their position; the group is one Tab stop, and the arrow keys, Home and End move, choose and take focus along.

The arrow keys work on the web and in the terminal. macOS, iOS, Android, Windows and GTK do not deliver key presses to the app yet, so every tab and option stays reachable with Tab there, as before.

`leptoskit_testing::WidgetTester::press_key(finder, key)` presses a key on a widget and bubbles it to the nearest `on_key` handler.

#### TextArea: a field for several lines of text

_Owner:_ Ifiok Jr. · _Introduced in:_ [ce9d470](https://github.com/leptoskit/leptoskit/commit/ce9d470863cd327cdd87a36a12738c0fd356986c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`TextArea()` is a new component, with its own `NativeKind::TextArea`, for notes, comments and messages. Enter adds a line instead of submitting, long lines wrap, and the field scrolls its own content. It is controlled like `TextInput`: `on_change` receives the proposed text with lines separated by `\n`, and `placeholder`, `read_only`, `max_length`, `capitalize`, `autocorrect` and `autocomplete` apply. It never raises `Submit`.

The web renders a `<textarea>`; macOS an `NSTextView` in an `NSScrollView`; iOS a `UITextView`; Android a multi-line `EditText`; Linux a `gtk::TextView` in a `gtk::ScrolledWindow`; Windows a multi-line `EDIT` control; the terminal a wrapping editor with line-wise arrow keys. The Swift and Kotlin renderers that generated apps use draw it too. GTK and Windows show no placeholder, and HarmonyOS and the watch surfaces do not draw the component.

`aria_multiline(true)` on a `TextInput` or `PasswordInput` now fails validation, because a single-line field that calls itself multi-line misreports itself to assistive technology. Use `TextArea` instead.

### Fixes

- **`leptoskit device open` fails when the app never takes the screen, instead of reporting success while the launcher is still in front.** A tap, long press, or pan past the display fails too: `input` exits 0 for those points and delivers nothing. An Android pinch still waits for its touchscreen to attach, but that wait is no longer part of the gesture clock, so a 300 ms pinch is 300 ms of contact with both pointers. `device list` marks an AVD as running when that emulator is already up. `leptoskit mcp http` answers `application/json`, and the screenshot tool's schema resolves. _Owner:_ Ifiok Jr. · _Introduced in:_ [a9678a5](https://github.com/leptoskit/leptoskit/commit/a9678a57ec571f2318342fd1f04d68c9666b072d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **An Android pinch from `leptoskit device` is two pointers again.** Two `input swipe`s each own one pointer, and on API 35 the activity received only one of them while the step still reported success. The pinch now registers one touchscreen with `uinput` and moves both fingers in the same report. _Owner:_ Ifiok Jr. · _Introduced in:_ [b969920](https://github.com/leptoskit/leptoskit/commit/b9699202035dc9c7245236c7d5e8750e816f3e2c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Boot iOS for sanity checks and use a mouse on macOS

_Owner:_ Ifiok Jr. · _Introduced in:_ [c5db144](https://github.com/leptoskit/leptoskit/commit/c5db144b468b11cafed744ffb4ac59356e8488d9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit device sanity` on an iOS simulator now boots that simulator before `simctl install`. A shut-down simulator refuses the install. One that is already booted stays up: the boot step treats that state as success. A sanity run that does not install, and a run on a real iPhone, still do not boot.

Pointer actions sent to a macOS session use a mouse. Mac2 does not accept a touch pointer. iOS, Android, Linux, Windows, and the web still send touch.

- **Connected iPhones show up in `device list`.** `leptoskit device list` asked `devicectl` for `--json` and parsed a `devices` array at the top of that output. devicectl does not print JSON that way. It writes a file for `--json-output`, and the phones are under `result.devices`. The id an install, a launch, and an XCUITest session need is the hardware UDID, not the Core Device identifier. A plugged-in iPhone never appeared. Watches and simulators in the same file stay out of the iPhone list. _Owner:_ Ifiok Jr. · _Introduced in:_ [2ce47e0](https://github.com/leptoskit/leptoskit/commit/2ce47e01eedb1af4bc45cb05bca2d01b10c886ad) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Linux pointer gestures from `leptoskit device` no longer pause for about fifteen seconds when the pointer is already on the point.

`xdotool mousemove --sync` waits for a motion event that never arrives in that case, so a tap followed by a long press or a pan at the same point stalled. The move is sent without that wait.

_Owner:_ Ifiok Jr. · _Introduced in:_ [86bb058](https://github.com/leptoskit/leptoskit/commit/86bb058f3c5c948f444fe75099ec639b02e7933d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Opening a Linux app also waits until one of its windows is visible, the process exits, or two seconds pass. Gestures used to be injected the moment the process was spawned, which is before the window is mapped, so the tap and the long press landed on the desktop.

Opening an Android app waits until that package is the focused window, then a little longer, or two seconds pass. `am start` was returning while the launcher was still focused, and the focus line itself updates before the activity accepts a tap, so the sanity tap and long press never reached the activity.

`leptoskit device boot` of an AVD that is already running fails immediately and names the emulator serial, instead of starting a second emulator and waiting out the boot deadline. If the emulator process exits before the device is online, the boot fails then, instead of blocking on `adb wait-for-device`.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_testing: native widget tests

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_testing` runs Flutter-style widget tests over the production renderer and Yoga layout, so a screen can be tested without a device or simulator.

`WidgetTester` renders a screen, finds elements by text, label, role, or test id with Testing Library-style queries (`get_by_text`, `query_by_label`, and the rest), acts on them, and pumps the renderer a bounded number of times while waiting for a result. The `native-ui` feature goes further and drives the real app through each platform's own automation: XCUITest on iOS, UI Automator on Android, XCTest on macOS, UI Automation on Windows, and AT-SPI on Linux.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
