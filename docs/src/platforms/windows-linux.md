# Windows and Linux

On Windows, your screens are drawn with Win32 common controls: `BUTTON`, `EDIT`, `STATIC`, trackbar, and progress bar windows. On Linux, they are drawn with GTK 4 widgets. Both use leptoskit's layout engine and the platform's own font measurement, and neither embeds a browser.

The [shell plugin](plugin-inventory.md) cleans up command descendants before another invocation can take their capacity slot. Windows uses a Job Object attached before execution starts and retains capacity if any member's termination cannot be confirmed. Linux uses a process group; commands that deliberately leave it need additional containment from the host, such as a cgroup. The native [`updater` plugin](plugin-inventory.md) auto-registers on Windows and Linux when `[updater].enabled = true` and `"updater"` is in `native.plugins`; other desktop lifecycle plugins (`power_monitor`, `deep_link`, single-instance handoff) are host-constructed; see [Electron concepts](electron.md).

[3D scenes](../guide/33-3d-scenes.md) are not drawn on Windows and Linux yet: a `Scene3d` leaves an empty space the size of the view.

[Rive vector animations](../guide/20-rive.md) use a reusable Win32 bitmap or a GTK memory texture. Generated hosts stop frame work when idle or inactive and follow Windows client-area animation settings or GTK's animation preference. Native playback rejects text, images, layout, scripts, audio, view models, and drawing features it cannot reproduce. Native builds require a C++17 compiler in addition to the platform tools.

## Build and run

Each desktop app builds on its own operating system.

<Tabs>
<Tab label="Windows">

You need the MSVC Rust toolchain and the Windows SDK.

```sh
rustup target add wasm32-unknown-unknown
leptoskit build --platform windows
```

The build prints the path of the executable. The app embeds the common-controls manifest, so controls get the current Windows look, and it lays the screen out again when the window is resized or moved to a display with a different DPI.

</Tab>
<Tab label="Linux">

You need GTK 4.6 or newer, its development files, and `pkg-config`. On Debian and Ubuntu:

```sh
sudo apt install libgtk-4-dev pkg-config
rustup target add wasm32-unknown-unknown
leptoskit build --platform linux
```

The build prints the path of the executable. The app runs in the GTK event loop and passes control events to your screens. The GTK backend also feeds pointer motion into the shared [gesture arena](../guide/38-gestures.md), the same recognizers the Android widget backend uses. The generated Linux app's guest does not receive that stream yet, so a gesture in a `leptoskit new` Linux app does not run until the host forwards samples.

</Tab>
</Tabs>

A release build (`--release`) also compiles your app to machine code for the machine it builds on, `assets/app.cwasm` beside `app.wasm`, and the app runs that instead of interpreting `app.wasm`. In the native benchmark, scrolling and updates take about half the CPU instructions, and the first screen 70% fewer. A machine that can't run the compiled code runs `app.wasm` as before, and debug builds always do. `app.cwasm` records which `app.wasm` it was compiled from, so if `app.wasm` is replaced, the app runs the new wasm rather than the old machine code.

While you work, run `leptoskit dev` on that machine: it builds and opens the app, and replaces its interface in the same window each time you save. See [building and serving](../guide/04-building.md#leptoskit-dev).

The `windows/` and `linux/` folders are yours: each holds a small Rust program that opens the window and runs your app, plus its `Cargo.toml` for native dependencies. `leptoskit native prepare windows` or `leptoskit native prepare linux` regenerates the build inputs without producing the executable. See [host projects](host-projects.md) for what else lives where.

## How they differ from macOS

- **Windows:** `Switch` is drawn as a checkbox. Rounded corners are cut with a window region, so their edges aren't smoothed, and borders stay rectangular inside them. `ActivityIndicator` is drawn by leptoskit rather than a system control. Narrator and other screen readers get names, roles, states, and live regions through UI Automation, and can press, expand, collapse, and select. A `Vector` with no background takes clicks only where it has ink; clicks on its empty parts reach whatever is underneath. Text draws at the font's own line height: `leading-*` utilities are ignored, and layout reserves that natural height. Segoe UI draws the nearest weight it has to each `font-*` weight.
- **Linux:** live regions are announced where GTK is 4.14 or newer. Apps still start on GTK 4.6, where a screen reader reads the new text only when it gets there. Italic text, all nine font weights, `leading-*` line heights on labels, and per-edge borders (`border-t`, `border-l-2`, …) paint through GTK the same way they do on the web.
- **Windows:** a [`Modal`](../guide/shared/overlays.md#show-a-dialog-or-a-menu-above-the-screen) and a `Popover` are popup windows owned by your app's window. A modal disables the window behind until it closes, and Escape and Alt+F4 ask to close it. A popover asks to close on Escape and whenever it stops being the active window. One that leaves the keyboard in a field, as a `ComboBox`'s list does, asks when the person presses elsewhere or goes to another app. Neither moves with your window, which cannot be moved while a modal is up and which closes a popover by being pressed. An app that runs its own message loop passes each message through `IsDialogMessageW` for the popup it belongs to, as `WindowsWindow` does, for Tab and Escape to work inside.
- **Linux:** a [`Modal`](../guide/shared/overlays.md#show-a-dialog-or-a-menu-above-the-screen) is a modal window with no title bar, above your app's window, and a `Popover` is a GTK popover beside its anchor. Escape asks either to close, and so does a press outside a popover. GTK does not dim the window behind a modal, and the window manager decides where the modal goes.
- **Keyboard:** `on_key` hears each key before the focused control acts on it, and [`use_shortcut`](../guide/15-accessibility.md#keyboard-shortcuts-for-the-whole-app) runs wherever focus is. An app made before both worked here keeps its own `main.rs` in `linux/` and `windows/`: compare them with those of a new app and add the `set_key_listener` call.
- **Controlled text views (Windows):** custom Windows hosts that own an exact UTF-16 document model can attach an opt-in `TextView` to a `TextArea` via `WindowsBackend::attach_text_view`. The native edit control stays read-only, line endings are preserved verbatim, edits arrive as revision-bound intents with bounded deferred clipboard/IME payloads, and stale intents are discarded whenever the binding, revision, selection, or focus changes. `WindowsWindow` also lets hosts veto `WM_CLOSE` with `set_close_listener` and confirm deterministic listener release via `callbacks_retired`.
- **Sign-in:** the generated Linux app auto-registers `web-auth` and `secure-store`, so it [signs in](../guide/auth/native.md) with providers in the default browser on a loopback address and keeps the session in Secret Service (GNOME Keyring / KWallet). On Windows, the generated runner auto-registers shared Rust plugins such as `http`, while `web-auth` and `secure-store` do not yet declare `[package.metadata.leptoskit.runtime.windows]` auto-registration (register `leptoskit_plugin_web_auth::desktop::WebAuth` and `leptoskit_plugin_secure_store` explicitly in a custom Windows host when using browser OAuth / Credential Manager). Neither Windows nor Linux has native passkeys, so passkey calls answer `unsupported` there; people sign in with an emailed code, password, TOTP, or a provider instead.
- On both, text draws in your app's own [fonts](../guide/42-fonts.md). Windows draws a variable font at a single weight, so declare a file for each weight there.
- On both, transforms and [animations](../guide/32-animations.md) are ignored: values jump to their new state, and a removed widget disappears at once.
- On both, `Image` loads [`asset://` pictures](../guide/36-assets.md) from the `assets` folder beside the executable and local files, not URLs (Linux needs the system's WebP loader for WebP). Both generated Windows and Linux apps support [code push](../guide/05-code-push.md) updates (including in-app hot refresh without restarting, rollback, and automatic bundle cleanup) as well as full native binary auto-updates via [`[updater]`](../guide/05-code-push.md#native-desktop-auto-updater) (signed updates required by default on Windows; optional/configurable on Linux).
- **Menus:** the same `leptoskit_plugin_menu` builders (`MenuBar`, `Submenu`, `Command`, `Check`, `Radio`, `Role`, `ContextMenu`) compile on every desktop target. On Windows, a host that owns an HWND can attach with `windows::WindowMenu::install` when every root entry is a submenu (the same shape as macOS / `MenuBar`), and must forward accelerators through `translate_accelerator` in its message loop. On Linux, standalone application or window menu bars are unavailable (`supports_menu_bar()` is false); menu trees still feed a KSNI tray through `leptoskit_plugin_tray`. Menu icons and generated Windows/Linux runner wiring remain open.

## Plugins

The generated Linux, Windows, and terminal apps all register [runtime plugins](plugins.md) written in Rust (`Sync`, `Worker`, and `Async` flavours) that declare support for that target. Add the plugin crate to `linux/Cargo.toml` or `windows/Cargo.toml` and list it in `native.plugins`, as on the other platforms:

```toml
[native]
plugins = ["os", "crypto", "store", "http"]

[native.plugin-options.http]
origins = ["https://api.example.com"]
```

The build registers each plugin the target supports. Plugins that answer at once run on the UI thread, blocking ones on a small pool of worker threads, and async ones, such as `http` and `shell`, on a background runtime. Plugins that only have a Swift or Kotlin implementation, Linux-only metadata tables on Windows, and app-owned `Service` plugins are left out with a warning; calls to them fail with `Unavailable`. The [plugin support matrix](plugin-inventory.md) lists which plugins auto-register on each desktop OS.

Plugins that keep files, such as `store` and `filesystem`, keep them in the app's own folders, named by `native.package_id`: on Linux, `~/.local/share/<package id>` for data and `~/.cache/<package id>` for caches (or `$XDG_DATA_HOME` / `$XDG_CACHE_HOME`); on Windows, under `%LOCALAPPDATA%\<package id>`.

Build and test on the operating system you ship to. A build that compiles on another OS says nothing about how the widgets render or respond.
