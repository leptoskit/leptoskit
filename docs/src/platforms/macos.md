# macOS

On macOS, your screens are drawn with AppKit: layer-backed `NSView` objects for containers, `NSTextField` for inputs, `NSButton`, `NSImageView`, and `NSScrollView`. Text is measured with the same metrics AppKit draws with, so the layout reserves exactly the space each label needs.

In the generated app, a label is a lightweight view that draws its text with AppKit's text system rather than an `NSTextField`: it sets the same lines in the same place for a fraction of the cost per update. Nothing runs in a web view.

macOS is leptoskit's reference backend: every screenshot on this site is a leptoskit screen committed as real AppKit views.

The [shell plugin](plugin-inventory.md) groups each permitted command with its descendants and terminates that group when the invocation ends. Commands that deliberately leave the group need additional containment from the host. The native [`updater` plugin](plugin-inventory.md) auto-registers on macOS when `[updater].enabled = true` and `"updater"` is in `native.plugins`; other desktop lifecycle plugins (`power_monitor`, `deep_link`, single-instance handoff) are host-constructed; see [Electron concepts](electron.md).

## Build and run

You need a Mac with Xcode or the Xcode command line tools, and the WebAssembly target:

```bash
rustup target add wasm32-unknown-unknown
leptoskit build --platform macos
open .leptoskit/macos/App.app
```

The build compiles your app to WebAssembly, builds the AppKit host for your Mac's architecture, and assembles `.leptoskit/macos/App.app`. It signs the app ad hoc, which is enough to run it on your own Mac. To distribute it, `leptoskit publish macos` signs it with your Developer ID, notarizes it, and makes a `.dmg` and a `.zip`; see [Publishing to the stores](../guide/24-publishing.md#a-notarized-macos-download).

A release build (`--release`) also compiles your app to machine code for the Mac it builds on, and the app runs that instead of interpreting its wasm. Debug builds always interpret. Under the hardened runtime that a notarized app runs with, machine code needs the `com.apple.security.cs.allow-unsigned-executable-memory` entitlement, so `leptoskit publish macos` signs the app with it.

While you work, `leptoskit dev --platform macos` builds and opens the app, and replaces its interface in the same window each time you save. See [building and serving](../guide/04-building.md#leptoskit-dev).

The `macos/` folder is yours: `App.swift` starts the app and owns its window, `Info.plist` holds its name and version, and `Cargo.toml` lists native Rust dependencies such as [runtime plugins](plugins.md). A plugin's third-party Swift dependencies come through Swift Package Manager and resolve automatically; CocoaPods libraries are iOS-only, because the macOS host builds with Swift packages.

## Package a single app for the Mac App Store

To prepare a signed installer for a separate App Store Connect upload, run both commands on a Mac with the two distribution certificates installed. This example builds version `app.version` of `com.example.notes` and installs it as `Notes.app`.

```bash
lk native build macos --release --unsigned --build-number 42
lk native package-mac-app-store \
  --app .leptoskit/macos/App.app --build-number 42 \
  --approved-entitlements Store.entitlements \
  --provisioning-profile "$HOME/Profiles/Notes.provisionprofile" \
  --team-id ABCDE12345 \
  --app-identity "Apple Distribution: Example (ABCDE12345)" \
  --installer-identity "3rd Party Mac Developer Installer: Example (ABCDE12345)" \
  --out Notes.pkg
```

Set `native.package_id` to your bundle ID, disable CodePush, and set `LSApplicationCategoryType` in the host's `Info.plist` to your [app category](https://developer.apple.com/library/archive/documentation/General/Reference/InfoPlistKeyReference/Articles/LaunchServicesKeys.html), such as `public.app-category.productivity`. Use a numeric three-part version. With a fixed build number the unsigned build stamps the version and build in the assembled copy. If you keep a `build.json` counter, its `build` must match.

In the same plist, set `CFBundleSupportedPlatforms` to an array containing only `MacOSX`. Supply your app's approved export declaration as the Boolean `ITSAppUsesNonExemptEncryption`. Packaging stops if the declaration is absent or stored as a string.

Review the sandbox permissions for your app before supplying `Store.entitlements`. The example above needs just these entries.

```xml
<plist version="1.0"><dict>
  <key>com.apple.security.app-sandbox</key><true/>
  <key>com.apple.application-identifier</key><string>ABCDE12345.com.example.notes</string>
  <key>com.apple.developer.team-identifier</key><string>ABCDE12345</string>
</dict></plist>
```

Only add `com.apple.security.network.client` with a boolean value of `true` if the app needs outbound connections. Other permissions, push, extensions, helpers and daemons require separate sandbox and signing review. Test the sandboxed app's behavior, including any plugin that launches another process, before distribution.

Use the full certificate names for your team and an unexpired [Mac App Store profile](https://developer.apple.com/documentation/technotes/tn3125-inside-code-signing-provisioning-profiles) for the exact app ID and signing certificate. The app identity can also start with `3rd Party Mac Developer Application`. Packaging signs a temporary copy and writes a new `.pkg` in an existing directory. It refuses to overwrite a package. Upload the verified package separately. For Developer ID downloads, keep using `leptoskit publish macos`.

## How it differs from the other platforms

- The generated app draws the common controls: `View`, `Text`, `Button`, `Pressable`, `TextInput`, `PasswordInput`, `TextArea`, `ScrollView`, `Image`, `Vector`, and `Rive`, plus `Switch`, `Checkbox`, `Radio`, `Slider`, `LinearProgressIndicator`, and `ActivityIndicator`. Switches use `NSSwitch`, choices use `NSButton`, sliders use `NSSlider`, and indicators use `NSProgressIndicator`. Update checked or slider state in your handler to accept a change; otherwise the control restores the previous value. Custom widgets remain unsupported. See [generated apps and backend crates](readme.md#generated-apps-and-backend-crates).
- [3D scenes](../guide/33-3d-scenes.md) draw with Metal into a `CAMetalLayer`, on the view's display link, only while the scene changes or animates. The app bundle carries the app's `assets/` folder when the app uses `leptoskit`'s `3d` feature. Native scene views send primary-pointer input through `Scene::next_pointer`: positions are fractions of the view and movement uses layout units, so drag sensitivity stays the same across display densities.
- [Rive](../guide/20-rive.md) displays native vector frames in an `NSImageView`. The generated host uses a display link and follows the system reduced-motion preference. Native Rive rejects text, image, layout, script, and audio assets.
- A [`Modal`](../guide/shared/overlays.md#show-a-dialog-or-a-menu-above-the-screen) is a sheet on the window and a `Popover` is an `NSPopover`. A sheet is sized to what the modal holds and has no outside to press, so only Escape asks to close it. A popover is centred on its anchor with an arrow, so `placement` picks above or below and nothing more.
- Pressing a button with the keyboard (Space, with Full Keyboard Access on) or through VoiceOver activates it without showing its [pressed style](../guide/07-shared-components.md#style-the-pressed-state). A mouse press shows it.
- Transforms and [animations](../guide/32-animations.md) run on Core Animation, as on iOS, with the same limits: a widget animating out is drawn above its former siblings until it is gone, and text color changes don't animate.
- `Image` loads [`asset://` pictures](../guide/36-assets.md) from the app's resources, local paths, and `file://` URLs, not web URLs.
- The app's own [fonts](../guide/42-fonts.md) ship as `Contents/Resources/fonts.json` and files under `Contents/Resources/assets`, and draw as on iOS. The `leptoskit_appkit` backend crate draws and measures them too once its host [installs them](../guide/42-fonts.md#hosts-you-write-yourself).
- [Sign-in](../guide/auth/native.md) works as on iOS: the system's passkey sheet and Sign in with Apple's own sheet once the app has its associated domain, which the generated project doesn't add yet, and other providers in an `ASWebAuthenticationSession`.
- Labels in the generated app can't be selected, as on iOS and Android. AppKit's own labels also darken glyph edges slightly with private font dilation that no public API offers, so text there is a shade lighter than in an `NSTextField`.
- The generated macOS app checks for [code push](../guide/05-code-push.md) updates (supporting seamless in-app hot refresh without restarting, rollback, and old-version cleanup) and auto-registers the native [`[updater]`](../guide/05-code-push.md#native-desktop-auto-updater) plugin when enabled. Signed updates (`codesign` + Ed25519) are required by default on macOS. Keep code push disabled for Mac App Store builds.
- AppKit follows the system's light or dark appearance until the app calls `NativeSurface::set_dark_mode`. An app with a fixed light theme should call `set_dark_mode(false)` before it shows its first screen, and an app that lets people choose calls [`appearance::set`](../guide/07-shared-components.md#let-people-choose-light-or-dark).

## Application menus

The generated Swift host still ships a small hardcoded Edit menu. A Rust desktop host that owns AppKit itself builds a menu bar with `leptoskit_plugin_menu` and installs it on the main thread. Prefer the chained builders (`MenuBar`, `Submenu`, `Command`, `Check`) so the tree matches leptoskit's usual call style; validation still runs before any `NSMenu` is allocated. Root entries must be submenus, which is AppKit's rule.

```rust
use leptoskit_plugin_menu::{Command, MenuBar, Submenu, macos};

let definition = MenuBar()
	.submenu(
		Submenu("file")
			.label("File")
			.item(Command("save").label("Save").accelerator("CmdOrCtrl+S")),
	)
	.build()?;
let application = macos::application(main_thread);
let lease = macos::ApplicationMenu::install(definition, &application)?;
```

Keep the lease for as long as the menu should stay installed; dropping it restores the previous menu when nothing else replaced the slot. Duplicate accelerator chords in one tree are rejected before any native allocation; hosts can still call `DesktopMenu::set_accelerator` later to change or clear a row. Status-item / tray menus reuse the same `DesktopMenu` through `leptoskit_plugin_tray::TrayHost::set_menu` and do not take this lease. Menu is a host-owned desktop API, not a guest plugin: list it as a host dependency, not under `native.plugins`. See the [plugin inventory](plugin-inventory.md) for Windows and Linux parity.

## A panel under the menu bar

An app can live in the menu bar and drop its interface down under its item, with no window and nothing in the Dock:

```toml
[native]
mode = "menu-bar"

[native.panel]
width = 360
height = 480
symbol = "waveform"
```

A click on the item opens the panel and another puts it away. So does a click anywhere else, Escape, Command-W, or going to another app or Space. A right click opens a menu with Quit. The panel takes the keyboard without bringing the app forward, so the person's own window stays where it was, and with Reduce Motion it fades instead of sliding.

- `width` and `height` are in points. A screen too short for the panel gets a shorter one, so let the content scroll.
- `symbol` is an [SF Symbol](https://developer.apple.com/sf-symbols/) name. Without one, the item shows the app's name.
- The system's popover material shows wherever your root view has no background. Give the root a background colour for a solid panel.
- The interface starts with the first click and keeps running while the panel is away, so later openings are immediate.

The table changes the stock host only, and the build warns when an app's own `App.swift` leaves it unused. An app with its own `App.swift` uses the same class, `MacStatusPanel`, which is part of every generated macOS project:

```swift
private lazy var panel = MacStatusPanel(size: NSSize(width: 360, height: 480)) { [weak self] in
    self?.makeController()
}

@objc private func click(_ button: NSStatusBarButton) {
    panel.toggle(from: button)
}
```

It holds any `NSViewController`, says when it opens and closes through `onOpenChange`, and lets go of its content with `discard()`. Windows and Linux have no such panel yet: `[native.panel]` is ignored there. Their tray icons come from `leptoskit_plugin_tray`.

## Desktop widgets

Put a status and its main buttons on the desktop or in Notification Center, on macOS 14 and later. Describe the widget in Rust, declare it under `[[native.widgets]]`, and the build generates the WidgetKit extension inside your app. A press on one of its buttons reaches your running app, which suits an app that stays in the menu bar. [Home-screen and desktop widgets](../guide/44-widgets.md) shows how.

Widgets are for apps you ship with your Developer ID. Build with `--without-widgets` for the [Mac App Store](#package-a-single-app-for-the-mac-app-store).

## Receive dropped files

Let someone drag a statement, receipt, or other file directly onto a generated Mac app window. Enable the native `document-picker` plugin and wait for `leptoskit_plugin_document_picker::file_drop::next().await` in a guest task.

- `Entered` reports the file names and available MIME types so the app can show a drop hint. `Left` clears the hint. Text, links, and drags without files are ignored.
- `Dropped` contains the regular files in source order, with their sizes. Read each one with `file.read(options).await`. The result is the same `Document` returned by the picker, so both sources can share an import handler. Use `Options::new(max_bytes)` to cap a read at up to 4 MiB.
- `set_accepting(false)` refuses a copy while still reporting enter and leave. This lets a signed-out screen explain what to do.

The window accepts up to 32 files per drag. Read them in sequence before the next drop replaces their handles. File paths and persistent grants stay out of the guest. A sandboxed app uses the User Selected File read-only entitlement. Generated iOS, Android, Linux, and Windows hosts do not expose drop events yet.

## See more screens

The [examples](../examples.md) page shows seven screens rendered with AppKit. To open them yourself, clone the leptoskit repository and run the gallery:

```bash
cargo run -p gallery -- window counter            # a live, clickable window
cargo run -p gallery -- snapshot target/gallery   # one 2x PNG per screen
```

Snapshots draw the views offscreen, so they need no window and no Screen Recording permission.
