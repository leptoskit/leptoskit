# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Desktop CodePush, native auto-updater, and Cloud updates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1908](https://github.com/leptoskit/leptoskit/pull/1908)

- **Desktop CodePush (macOS, Windows, Linux)**: Generated macOS, Linux, and Windows hosts now support over-the-air Wasm updates, including seamless **in-app hot refresh** without restarting (`WasmHost::replace_guest` / `App::replace_guest` / `launch_staged_in_app`), background staging, startup crash rollback, and automatic old-bundle cleanup.
- **Native Desktop Auto-Updater (`leptoskit_plugin_updater`)**: Full Electron `autoUpdater`-class updates for macOS, Windows, and Linux supporting **LeptosKit Cloud** feeds (`/_leptoskit/updates/{org}/{project}/{env}`) and **self-hosted** update servers (`updater_router` / `lk updater serve`) or static CDNs. Supports user prompts (`Prompt`), **forced / mandatory background download, atomic binary/bundle swap, and runtime restart** (`ForceBackground` / `mandatory: true`), and `InstallOnQuit`. Enforces cryptographic Ed25519 + OS-native signatures by default on **macOS and Windows**, while keeping signatures **optional/configurable on Linux**. Includes automatic post-boot cleanup of old versions and caches (`RetentionPolicy` & `VersionStore::cleanup`).
- **LeptosKit Cloud & CLI**: Built-in CodePush (`/_leptoskit/codepush/...`) and native desktop auto-updater (`/_leptoskit/updates/...`) endpoints with O(1)-RAM streaming delivery, signed release enforcement, staged rollout controls, and automatic retention sweeping. New `lk updater` subcommands (`keygen`, `release`, `publish`, `serve`, `check`, `prune`, `rollout`, `retention`), plus `lk codepush publish --cloud`, `lk codepush release --binary-deltas`, and `lk codepush prune`.
- **Configuration & Schemas**: Added `[updater]` (and per-target `[targets.<name>.updater]`) plus desktop `[codepush]` `activation` (`in-app`, `next-launch`, `force-restart`) and `retain_previous_versions`, and regenerated the published JSON Schemas.
- **OTA Performance**: Gear rolling-hash delta generation with flat chained tables and L1 bucket bitset, compact `LKD2` binary delta wire format (`.lkdelta`), 64 KiB constant-memory streaming patching, header-only container reads, O(1) `ReleaseStore` lookups, SHA-256-keyed `VerifiedCache`, and shared `wasmi::Engine` pooling for fast in-app Wasm hot reload.

#### Guard app-wide recovery across mobile scenes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1519](https://github.com/leptoskit/leptoskit/pull/1519)

On iOS and Android, call `leptoskit::guest::rollout::capture_recovery` before saving or reconciling all scenes. Pass the captured receipt to `saved_or_recovered_with` only after the save is durable. A new grant invalidates the receipt even if the operation finishes during the save. Capture again and reconcile the newer work before acknowledging it.

An older host cannot acknowledge a guarded save. An explicitly disabled host returns `RecoveryCapture::Disabled`. Keep `saved_or_recovered` for single-owner flows that exclude new grants through acknowledgement.

### Fixes

#### One-step desktop updates and GitHub Releases forwarding

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1926](https://github.com/leptoskit/leptoskit/pull/1926)

Setting up native desktop auto-updates and CodePush now takes a single command, and LeptosKit Cloud can host signed desktop update feeds for free by forwarding downloads straight to GitHub Releases.

- **`lk updater init`**: generates Ed25519 signing keys outside the repository, writes `[cloud]`, `[updater]` (including optional `github_repo`), `[codepush]` (`--with-codepush`), and `native.plugins = ["updater"]` into `leptoskit.toml`, wires `leptoskit/updater` and `leptoskit_plugin_updater` across the app crate and macOS/Linux/Windows hosts, and scaffolds a desktop-only `UpdateBanner` component.
- **Free zero-egress LeptosKit Cloud forwarding to GitHub Releases**: pass `--github-release owner/repo@vX.Y.Z`, `--from-github` (reading `[updater].github_repo`), or `--external-base-url` with `--publish` to `lk updater release` or `lk updater publish`. LeptosKit Cloud serves the signed manifest, rollout cohorts, and kill switches while responding to artifact downloads with a `307 Temporary Redirect` directly to GitHub Releases — zero Cloud storage or egress, with full Ed25519, SHA-256, and OS signature verification on the client.
- **Desktop plugin & host fixes**: fixes `leptoskit_plugin_updater` runtime metadata (`tui` instead of unsupported `watchos`/`wearos`), makes `native.plugins = ["updater"]` skip mobile/non-desktop targets safely, fixes macOS `"in-app"` CodePush activation parsing, and forwards `auto_download` and `install_on_quit` from `[updater]` into desktop hosts.
- **End-to-end desktop OTA tests & advisory CI**: adds live Linux/macOS/Windows integration tests covering on-the-fly CodePush guest hot-swaps (with trap rollback and cleanup) and native auto-updater atomic swap + real process relaunch (direct `LKD2` deltas and `307` GitHub Releases forwarding), plus a non-required cross-OS workflow in `.github/workflows/desktop-ota-e2e.yml`.

- **Check the installed app before opening mobile updates.** Generated iOS and Android hosts now compare an enabled release track with the installed package identifier, version, build number and platform. If they differ or the host cannot read the identity, the app runs its bundled guest without checking for updates or activating a staged release. Rollout checks report that the service is unavailable so the app cannot mistake an identity failure for disabled protection. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1520](https://github.com/leptoskit/leptoskit/pull/1520)

#### HTTP/2, AsyncHost deadlock fix, and native host hot paths

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1896](https://github.com/leptoskit/leptoskit/pull/1896)

Eliminates native HTTP/1.1 connection stalls, AsyncHost reply-semaphore deadlocks behind idle WebSockets, quadratic filesystem writes, SQLite transaction overhead, and redundant host/bridge allocations:

- **`leptoskit_plugin_http`**: Enables `reqwest` `http2` multiplexing, advertises `Accept-Encoding: br, gzip, deflate`, caps and preallocates body buffers from `Content-Length`, preallocates bridge frame encoders, and yields cooperatively during large compressed chunk decoding.
- **`leptoskit_plugin_websocket`**: Shares a single `OnceLock<Arc<rustls::ClientConfig>>` across TLS connections, replaces `.write_buffer_size(0)` with a bounded 64 KiB write buffer, removes double-copying in `protocol::send`, preallocates frame encoders, and avoids per-tick `CancellationToken` allocations.
- **`leptoskit_plugin_filesystem`**: Caches per-root usage `(bytes, entries)` so writes and `mkdir` avoid `O(N)` full-directory walks unless a quota check triggers a rescan, skips `fsync` on evictable `StorageRoot::Cache`, removes double-stating in `read_in`, and fixes `encode_guest_write` buffer preallocation.
- **`leptoskit_plugin_sqlite`**: Raises `STEPS_PER_CHECK` from `100` to `1_000` (preserving the 1M-step limit), expands `prepare_cached` capacity to `128`, runs standalone `execute()` directly without unprepared `BEGIN IMMEDIATE`/`COMMIT` while preserving `ON CONFLICT FAIL` rollback semantics, and preallocates query/transaction encoders.
- **`leptoskit_bridge_ffi` and `leptoskit_wasm`**: Replaces pessimistic `2 * reply_limit` upfront semaphore reservations in `AsyncHost` with 1-byte headroom + exact completed-reply accounting (preventing idle WebSockets from deadlocking HTTP), batches consecutive `Complete`/`CompleteWorker` wakeups in `guest.rs`, eliminates full `NativeProps` deep-cloning in `binary::encode_rest`, and skips full-tree `resync_map()` walks on `Hover`.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

- **Android apps show ColorPicker.** A `ColorPicker` was blank in generated Android apps. It is now a button in the app's colour that opens a palette, with a field for any other `#rrggbb`. TalkBack says its label and its colour. Generated Android projects ship one more Kotlin file, `NativeColorButton.kt`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1632](https://github.com/leptoskit/leptoskit/pull/1632)

#### Tell TalkBack about roles and states

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1569](https://github.com/leptoskit/leptoskit/pull/1569)

In a generated Android app, TalkBack now hears each element's role, its place in a list, and whether it is checked, pressed, selected, expanded, required, invalid, or read-only. A person can expand and collapse a control with TalkBack's own actions. Dialogs announce themselves by name, and a named link or picture reads as one item.

Apps built on the `leptoskit_android` backend get the same. Before, that backend ignored every role, state, and live region, and swapped the expand and collapse actions.

`Status` and `Alert` announce their changes in generated apps without `aria_live`. HarmonyOS reads an element's description and value text, and a named link or picture as one item.

#### Tell VoiceOver about roles and states

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1578](https://github.com/leptoskit/leptoskit/pull/1578)

In a generated macOS or iOS app, VoiceOver now hears the role, states, description, and value text you declare with ARIA: headings, links, tabs, toggle buttons, custom checkboxes and switches, selected and expanded items, dialogs, lists, and landmarks. `Status` and `Alert` announce their changes.

A named view that holds other elements stays a group you can move into, so its contents are no longer hidden from VoiceOver. A named link or picture reads as one item. An `Image` with a description is found on iOS, and one without is skipped.

Apps built on the `leptoskit_appkit` and `leptoskit_uikit` backends get the same. A checkbox on iOS says "on" and "off" as a switch does, and a radio button says that it is selected.

#### Say which language a screen is in

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1634](https://github.com/leptoskit/leptoskit/pull/1634)

`Element::language` names the language of an element and everything inside it, so a screen reader speaks Arabic with an Arabic voice instead of an English one. Set it on the outermost element, beside the direction:

```rust
View().language(l10n.locale()).direction(l10n.locale().direction())
```

On the web it is HTML's `lang` attribute, and the outermost element's is also the `lang` of a server-rendered page. VoiceOver and TalkBack get it in generated iOS and Android apps. Words in another language can name their own.

- **Check mobile rollout decisions from a Wasm guest.** On iOS and Android, `leptoskit::guest::rollout` lets an app check for a signed deadline, protect an operation before it starts and acknowledge recovery after saving. An explicit disabled reply keeps the app's existing flow. A missing or failed host cannot grant new sensitive work. Cancelling a wait or closing the guest never clears the hold on updates. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1515](https://github.com/leptoskit/leptoskit/pull/1515)

#### Review the native app on a phone

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1643](https://github.com/leptoskit/leptoskit/pull/1643)

`lk review --phone` builds the native app of both versions for the LeptosKit app on your phone. Scan the code, and the app in your hand switches between before and after when you or the agent do so on the computer, and stays on the screen you were on.

The phone tells the review what it shows. The page follows it from screen to screen, lists what is different there, and outlines it in the native app. Press **Comment** on the computer and tap an element on the phone to say something about it.

Away from your network, `lk review --host my-mac.tail1234.ts.net` puts your computer's Tailscale name in the link. The LeptosKit app takes addresses of a Tailscale network now.

A server that offers development guests can name a DevTools hub with each one, in the `leptoskit-devtools` header (`leptoskit_codepush::dev::HUB_HEADER`). An app reports to it while it runs that guest, through `Reporter::source_to`. It has to be a path on the server the guest came from. Debug builds of an app with the `dev-client` plugin include the reporter.

#### Run app-owned Rust services on HarmonyOS

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1540](https://github.com/leptoskit/leptoskit/pull/1540)

HarmonyOS apps run app-owned Rust services (`rust-service-factory`), which the build used to leave out with a warning. The generated page starts the service before the guest, pumps when the service has an answer, and lets its work finish after the page closes. A project with its own `Index.ets` adds one line before `runtime.start`:

```ts
runtime.activate(() => this.wake());
```

`wake` is the current template's method that pumps and publishes. Starting the guest without it now fails with "the app's Rust service must be activated before the guest starts" on every platform, where the message used to blame the viewport.

- **Protect unfinished work across iOS and Android updates.** The generated controller and application view now expose `rollout` on enabled release tracks. Apps can record edits and operations before they start, see a signed grace deadline or store upgrade option, and defer optional interruptions. The host waits for the app to confirm it has saved or recovered all work before trying a staged release at a later cold start. A security deadline can restrict new sensitive operations while reading, saving, and recovery stay available. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1515](https://github.com/leptoskit/leptoskit/pull/1515)

#### Keyboard shortcuts and `on_key` on Mac, iPhone and Android

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1598](https://github.com/leptoskit/leptoskit/pull/1598)

Generated Mac, iPhone, iPad and Android apps now hear the keyboard. `on_key` gets each key press before the focused control acts on it, and `use_shortcut` runs wherever focus is, as on every other platform. The arrow keys work in `Tabs`, `RadioGroup` and `Menu`. iPhone, iPad and Android hear a connected keyboard, not the one on the screen.

A pressable on iPhone and iPad can now take the keys of a connected keyboard, and shows a ring while it has them. Space and Return press it.

`on_focus` and `on_blur` now also run when the app moves focus itself, such as with a `FocusRequest`.

`F1` to `F12` have the names browsers give them.

#### Drop a macOS app's interface down from the menu bar

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1543](https://github.com/leptoskit/leptoskit/pull/1543)

`[native.panel]` with `mode = "menu-bar"` shows a macOS app in a panel that slides down from its menu-bar item, instead of in a window opened from a menu:

```toml
[native]
mode = "menu-bar"

[native.panel]
width = 360
height = 480
symbol = "waveform"
```

A second click, a click elsewhere, Escape, or another app or Space puts it away. It takes the keyboard without bringing the app forward, stays inside the screen, and fades instead of sliding with Reduce Motion. An app with its own Swift host uses the same class, `MacStatusPanel`, with any view controller, and the build warns when such a host leaves `[native.panel]` unused.

`ConfigError` gains `InvalidPanel`.

#### Install iOS and Android updates at the next cold start

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1515](https://github.com/leptoskit/leptoskit/pull/1515)

When `codepush.json` carries a release `track` object, the generated iOS and Android hosts drop the update bar. Each launch picks one release and keeps it for the whole process, so rotating, reopening a scene, or resuming from the background never swaps the running code or loses what the user typed. After the first confirmed screen, the host checks once in the background and stores any newer release. It installs at the next cold start, as a trial that rolls back if its first screen fails.

While a release waits, a small dismissible card says it installs the next time the app opens. It follows the system's colours and text size, never takes focus, and offers no restart. Configurations without a `track` keep the update bar unchanged.

#### Native apps say which screen you came to

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1649](https://github.com/leptoskit/leptoskit/pull/1649)

Going to another screen, or back, said nothing to someone who doesn't see it. Now the new screen's level 1 heading is where a screen reader goes. On iOS and Android, VoiceOver and TalkBack move to it. On macOS, Windows and Linux the screen reader says it, and in a terminal the cursor waits on it. A press on a tab leaves the screen reader on the tab, as in a phone's own tab bars.

`Element::focus_on` does the same for any `Text` on a computer, where it did nothing before. A router of your own can provide `leptoskit_native::Arrival` as context for the same effect.

#### Outline every change in a native app

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1657](https://github.com/leptoskit/leptoskit/pull/1657)

A guided review on a phone outlined one element and said nothing about it. iOS, Android, and macOS apps now outline everything that changed on the screen, up to twelve elements, with the same colors and words as in the browser: "New", "Changed text, background", "Gone after".

A platform host reads what to draw with the new `lk_devtools_overlay`, next to `lk_devtools_highlight`.

#### Tooltips, hover styles and right-clicks in desktop windows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1533](https://github.com/leptoskit/leptoskit/pull/1533)

- `Element::tooltip("Rename")` shows the platform's own tooltip: `title` in a browser, and the system tooltip in macOS, Windows, and Linux windows.
- `hover:` classes now apply in macOS, Windows, and Linux windows, as they do on the web. The window restyles the element itself, so moving the pointer never runs the app. `NativeSurface::hover` and `NativeSurface::hovered` do the same for a custom host.
- `Element::on_hover` and `Element::on_context_menu` report from macOS, Windows, and Linux windows, which ignored them before. On Windows the menu key reports as well, and on a Mac so does a Control-click.
- `DirectHost` now applies `active:` and `hover:` classes too, and `WidgetTester` has `hover` and `leave`.
- Only elements that use one of these are tracked (`RareProps::tracks_hover`, `tracks_context_menu`, and `tooltip`), and phones and watches are never sent them.

#### Lead a guided review from the phone

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1664](https://github.com/leptoskit/leptoskit/pull/1664)

`leptoskit review --phone` now shows a card over the app on your phone, so you don't need the computer beside you. It says what changed at each step and what to try there, switches between **Before** and **After**, and takes comments: press **Comment**, tap an element, and write what should be different. After the last step you can approve the change or ask for more.

**Hide** folds the card away, and it can be dragged to the top of the screen. It follows dark mode and the text size of the phone.

The review decides what the card says and what its buttons do, with the new `Command::Panel` and `Event::Pressed`. The LeptosKit app on your phone needs to be built once with this version.

#### iOS: suggestions lie on the page, and fields say more

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1651](https://github.com/leptoskit/leptoskit/pull/1651)

In generated iOS apps, a popover that leaves the keyboard with its field, such as the list of a `ComboBox`, now lies on the page under the field. iOS showed it over the whole screen before: VoiceOver left the keyboard after each letter that opened it and couldn't go back to the field, and the list could sit behind the keyboard. It now takes the side of the field that has room, scrolls when it is longer than that, and follows the field when the page scrolls.

`Element::focus_on` takes VoiceOver along to a text field, so a form can lead a person to what is wrong in it. Only the keyboard went there before. A `ColorPicker` is called what the app calls it instead of "Color", and the placeholder of an empty `TextArea` is read with the field instead of after it.

After a press on a radio button, a tab or a segment, VoiceOver says that it is the selected one now, as it does in Apple's own apps.

An empty landmark, such as the place toasts appear in, no longer hides the page behind it from VoiceOver.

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

- **Say an empty suggestion field's name once on Android.** TalkBack read an empty `ComboBox` as "City, drop-down list, City". It now says the name once. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1722](https://github.com/leptoskit/leptoskit/pull/1722)

#### TalkBack skips empty texts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1741](https://github.com/leptoskit/leptoskit/pull/1741)

An empty `Text` in a labelled part of an Android app was a stop of its own: TalkBack said nothing there, and on Android 16 it read a guess at the whole screen. An app with a `ToastViewport` had two of them.

A radio button drawn by the app, as in `SegmentedControl`, now says "selected" as Android's own does, and not "checked".

#### Enter submits a field once, and TalkBack stays on it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1740](https://github.com/leptoskit/leptoskit/pull/1740)

In an Android app, pressing Enter in a text field moved focus to the whole page, and TalkBack read out everything on it. TalkBack now stays on the field. So does focus after Enter on a hardware keyboard, where the next Tab used to start from the top of the page.

On Android 15 and later, Enter on a hardware keyboard also submitted the field twice.

- **TalkBack returns to the field it was on.** When an Android app moved focus to a field, as a form does with the first one that is wrong, a password manager's suggestions opened over it. Once they closed, TalkBack went back to the button pressed before instead of the field and its error. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1748](https://github.com/leptoskit/leptoskit/pull/1748)
- **Say a form's error once on Android.** When a form is sent with a mistake in it, the app usually moves focus to the field that is wrong. TalkBack then read the error twice: once on the field, and once more because the field's description had changed. A changed `aria_description` is now announced only while TalkBack is on that element, as for a column that is sorted another way. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1711](https://github.com/leptoskit/leptoskit/pull/1711)

#### Close a hint with the button that opened it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1735](https://github.com/leptoskit/leptoskit/pull/1735)

On Android with TalkBack on, a second press on a button didn't close its hint: the hint went away and came back at once. Android doesn't tell an app where a double tap was, only that it was at 0, 0. The hint took that for a touch elsewhere and asked to close, and then the button opened it again. The place of TalkBack's cursor decides now. The same goes for a list of suggestions, which no longer asks to close when an option in it is pressed.

Without TalkBack, apps that use `leptoskit_android` directly had this too. A press on the control that a popover hangs from is left to that control there now, as in generated apps.

- **TalkBack says "Link" and "Tab".** Android has no word for a link or a tab, so in generated apps TalkBack called both a button. It now says "Link" and "Tab", or the app's own words: `ComponentLabels` has a `link` and a `tab` for `provide_component_labels`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1637](https://github.com/leptoskit/leptoskit/pull/1637)
- **Keep suggestions above the Android keyboard.** The first suggestions of a `ComboBox` could open behind the on-screen keyboard. Android moves a window that hangs from a field without counting how far the page has made room for the keyboard, and the list is now put back. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1721](https://github.com/leptoskit/leptoskit/pull/1721)
- **TalkBack says the page a "Next page" button led to.** On Android 14 the last press on "Next page" switched the button off, and TalkBack said the name of the control that got focus instead of "Page 2 of 2". Focus goes straight to the control beside it now, without a stop at the first one on the page, and a live region that changes while focus moves is read out after the control. The same goes for a page that moves focus with `Element::focus_on` and changes a `Status` at once. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1675](https://github.com/leptoskit/leptoskit/pull/1675)

#### TalkBack says suggestions, and only what is news

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1671](https://github.com/leptoskit/leptoskit/pull/1671)

The arrow keys in a `ComboBox` say the suggestion they are on. TalkBack repeated the number of suggestions instead, as it does for any live region with a name that also holds a text.

A polite live region, such as `Status`, no longer reads itself out just because its screen opens, as on the other platforms. An `Alert` that appears below the visible part of a page is announced too.

#### Enter goes to the next field on Android

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1755](https://github.com/leptoskit/leptoskit/pull/1755)

In a form on Android, Enter on a hardware keyboard goes to the next field again after typing. The app's answer to a letter named the return key "Done" once more, so Enter closed the keyboard and submitted the field instead.

`submit_label` now also names the return key in a form. The order of the fields replaced it with "Next" or "Done".

- **Android apps open a `Popover` again.** A generated Android app stopped when it opened a `Popover`, and so a `Menu` or `ComboBox`. The view the popover holds already had a parent, which Android's popup window refuses. It now opens. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1594](https://github.com/leptoskit/leptoskit/pull/1594)

#### Android popovers stay clear of the keyboard

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1642](https://github.com/leptoskit/leptoskit/pull/1642)

In generated Android apps, the list of a `ComboBox` stays beside its field and above the on-screen keyboard, which used to cover it. It moves along when the page scrolls or makes room for the keyboard, and stays on its side of the field when it gets shorter.

A press on the control that a `Tooltip`, a menu or a `ComboBox` list belongs to is left to that control. A button that opens and closes its own hint used to open it again at once, and a press on a field took its suggestions away.

When a menu inside a dialog closes, TalkBack goes back to the button that opened it.

- **Start dark on a dark Android phone.** An Android app that follows the system now starts in dark colours when the phone is dark. Before, it started light and turned dark only when the view changed size or the phone's settings changed. iOS already did this. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1533](https://github.com/leptoskit/leptoskit/pull/1533)

#### Android apps read right with TalkBack

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1625](https://github.com/leptoskit/leptoskit/pull/1625)

TalkBack was run on every page of a test app on Android 14 and 16, and generated Android apps now read what it missed:

- Headings, lists and their positions, which Android 14 left silent, and short texts that both versions skipped.
- The text inside a group or a tab panel that has a name. The name used to replace it.
- An `Alert`, whose second event cut off its own words.
- The label of a text field that holds a value or a placeholder, whether a toggle button is on, and how a table column is sorted, also at the moment it changes.
- An alert or a status whose text is further down the page than the screen reaches.
- The value of a `Slider` as "40" instead of "40.0". A swipe moves it by a whole step, also down.

TalkBack says the name of the menu or the list that a popover holds, and goes from a `ComboBox` into its suggestions. A `Tooltip` is read without taking focus. A dialog or menu moves TalkBack to its `initial_focus`. When a button turns off while it has focus, as "Next page" does on the last page, focus goes to the nearest control instead of the first on the page.

A `Select` no longer picks its first option by itself. It shows its placeholder until the app has a value, shows the headings of its groups, marks the chosen option in its list and starts there, does not let a disabled option be picked, and no longer loses a choice when the app draws at the same moment.

A `Modal` opens on the side of the screen the app puts it, so a bottom sheet is at the bottom. A text field without a height class no longer cuts its text off.

Right-to-left pages no longer stack their content against the right edge.

#### Give native controls the app's own light or dark look

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1575](https://github.com/leptoskit/leptoskit/pull/1575)

An app set to light on a dark Mac or iPhone kept dark native controls: a slider lost its track and a text box its hint. The controls now follow the choice made with `appearance::set`, also in a sheet or a popover.

A long hint in a `TextArea` on a Mac goes on to the next line. It was cut off at the right.

#### Select on iOS and macOS says and shows what is chosen

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1633](https://github.com/leptoskit/leptoskit/pull/1633)

VoiceOver on iOS said only the label of a `Select`, never the chosen option. It now says both. The menu names the groups of the options on iOS and macOS.

On macOS a `Select` without a value showed its first option as if the app had chosen it, let a person pick options that are off, and dropped the first of two options with the same label. It now shows the placeholder until the app has a value.

#### Fit text, switches and corners to their boxes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1533](https://github.com/leptoskit/leptoskit/pull/1533)

- **Padding on text:** padding and borders set directly on a `Text`, `TextInput`, `PasswordInput`, `NumberInput` or `TextArea` now move the text in from the edges on iOS, Android and macOS. Before, the box grew but the text stayed at its edge. `NativeSurface` passes the space to backends as the new `content_insets` property. Padding given as a percentage still takes its space in layout but does not move the text.
- **Cut-off text on iOS:** text no longer loses its top or bottom after a screen change. A reused label kept the line height of the text it showed before.
- **Switches on iOS:** generated apps scale a `Switch` to the space layout gives it, as `leptoskit_uikit` does, so the wider iOS 26 switch no longer runs past its row.
- **`rounded-full` on macOS:** generated apps limit a corner radius to half the view's shorter side. Before, a larger radius made the view disappear.
- **Text fields on macOS:** a field taller than its text centres the text and the placeholder.
- **Placeholders:** on iOS and macOS a placeholder is a faded version of the field's own text colour, so it stays readable on dark fields.
- **Pressables and VoiceOver:** generated iOS apps left every `Pressable` out of VoiceOver. It is now one button named by its label, on iOS and macOS, unless the app hides it with `aria_hidden`. One that the app stops hiding comes back, and `leptoskit_uikit` no longer shows VoiceOver a hidden one.
- **The `switch` role:** a `Pressable` with this role is reported as the system's own switch, on or off, on iOS and macOS. Before, iOS and generated Mac apps ignored the role, and `leptoskit_appkit` reported a group.
- **Popovers on macOS:** a popover opened again while it was still fading out now stays open.

#### Fit text for people who turned on bold text

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1586](https://github.com/leptoskit/leptoskit/pull/1586)

Someone can ask their device for bold text everywhere. iOS and Android 12 and later then draw every label heavier, which also makes it wider.

- An iOS app measures its text again when Bold Text is switched on or off while it runs. Before, the heavier labels were cut off until the app was started again.
- On iOS, a `TextArea` placeholder that is longer than its line continues on the next one in apps built on `leptoskit_uikit`. Before, it ran out of its box.
- An Android app measures its text as heavy as Android draws it. Before, long labels lost their end.

An iOS host you wrote around a `NativeSurface` yourself calls `leptoskit_uikit::fonts_changed()` and then `refresh_text_measurer` when `legibilityWeight` changes. `UIKitHost` does this by itself.

#### `ComboBox` works on every native platform

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1599](https://github.com/leptoskit/leptoskit/pull/1599)

An option of a `ComboBox` could not be picked with a mouse or a finger in a native app, only with the keyboard. It can now.

The list also took the keyboard away from its field on Windows and Android. On Windows it closed as soon as it opened, and on Android the field could not be typed in while it showed. On Linux the field selected its text when the list opened, so the second letter typed replaced the first. Typing now goes on while the list is open, and the arrow keys, Enter and Escape work, on iOS and Android with a keyboard connected.

This holds for any `Popover` whose `initial_focus` names an element outside it: focus stays with that element. A press elsewhere still asks to close it, and so does going to another app on Windows and the Back gesture on Android.

On Linux, under X11 without a compositing window manager, a press in any `Popover` could go to what was behind it, so menus could not be clicked either. That is fixed too.

In generated iPhone and iPad apps, an open `Popover` closed by itself when accessibility software read the screen. It now closes only after a touch outside. A list under a field low on the screen opens above it when the on-screen keyboard leaves no room below.

When a menu closes, focus goes back to its button in generated Mac, iPhone and iPad apps too, and a field that gets focus back on the Mac keeps its caret rather than selecting its text.

#### Shrink Element, NativeProps, WireNode, and VNode layouts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1483](https://github.com/leptoskit/leptoskit/pull/1483)

- Expose `leptoskit_yoga::Style::DEFAULT` and introduce `leptoskit_native::LayoutStyle` (`Option<Box<Style>>`, 1 word) for `Element.style` and `WireNode.style`, eliminating ~256 bytes of inline default-style traffic on every declarative node and making default checks/equality O(1).
- Move 9 cold/large fields (`source`, `accessibility_label`, `aria`, `id`, `border_width`, `border_color`, `opacity`, `line_height`, `font_family`) from `NativeProps` into `RareProps` (still accessible by name via `Deref`/`DerefMut` and serialized identically on the wire), preserving `LogBudget`'s O(1) fast path for ARIA rows.
- Box cold `Element` interactive metadata (`handlers`, `gesture`, `bindings`, `region`) into `ElementExtras` and simplify `Element::owns_nothing`, cutting `Element` by ~3.6× on 64-bit (~4.2× on `wasm32`) and cutting Wasmtime AOT guest instruction counts by ~50% and `native.build-1000` by 67% (3× faster).
- Box `VNode::Island(Box<VIsland>)` in `leptoskit_web` (cutting `VNode` from 112 B to 32 B on 64-bit), outline generic UI kit builders in `components/kit.rs`, and add unit tests locking in `Element`, `NativeProps`, `LayoutStyle`, and `VNode` size bounds.

#### Lay out right-to-left languages from the root

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1564](https://github.com/leptoskit/leptoskit/pull/1564)

Set the direction once, on the outermost element, and everything inside follows: `View().direction(l10n.locale().direction())`. Before, an Arabic or Hebrew screen had to set `Direction::Rtl` on every element. `Locale::direction` says which way a language runs.

Tailwind's logical utilities work on every platform: `ms-*`, `me-*`, `ps-*`, `pe-*`, `start-*`, `end-*`, `border-s`, `border-e`, and `rounded-s`, `-e`, `-ss`, `-se`, `-es`, `-ee`. The `ltr:` and `rtl:` variants apply a class in one direction only.

On the web, an element that sets its direction gets the HTML `dir` attribute instead of the CSS `direction` property.

`Direction` is in the prelude, and has a third value, `Inherit`, and it is the default. A `match` over it needs one more arm; `Direction::is_rtl` is usually shorter.

#### Keep typed text in fields without a value

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1581](https://github.com/leptoskit/leptoskit/pull/1581)

A text field that you give no `value` now keeps what the person types on every platform. Before, it lost each letter on the web, in the terminal, and on Linux and Windows as soon as the app redrew the screen, for example to show how many letters were typed. Generated iOS, Android, and macOS apps lost the text when anything else about the field changed.

A field with a `value` works as before: it goes back to the value you render. When you take the value away, the field empties once and then belongs to the person typing in it.

`NumberInput` now takes typed numbers in the terminal, where only the Up and Down keys worked, and it shows its value and reports changes on Windows, where it did neither. `NativeKind::is_text_field` tells a backend which kinds a person types into.

On HarmonyOS, submitting a field without a `value` now sends the text in it instead of nothing.

Backends can ask `NativeProps::field_text` and `NativeProps::field_text_after` what to write into a field.

#### Half-ticked checkboxes on every platform

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1630](https://github.com/leptoskit/leptoskit/pull/1630)

`Checkbox(false).indeterminate(true)` stands for several other boxes of which some are ticked. Only the web and Linux showed it. Now every platform does, and its screen reader says that the box is mixed. A press proposes the opposite of the box's own value, as on the web.

VoiceOver on iOS also says it in the user's language for a control you drew yourself with `aria_checked` or `aria_pressed`, where it read the English word "mixed".

TalkBack has no word of its own for such a box and called it "not checked". It now says "Partially checked", or what the app puts in the new `partially_checked` of `ComponentLabels`.

- **Let a field on iOS follow the app again.** On iOS 26, a text field with the keyboard could stop showing what the app gave it. A message the app cleared after sending it stayed in the field until the next letter. The keyboard sometimes reports an edit for text that the app has just put there, and the field then waited for an answer to it that never came. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1728](https://github.com/leptoskit/leptoskit/pull/1728)
- **Show a chosen radio button on iOS without a box.** A chosen `Radio` or `Checkbox` in a generated iOS app had a filled box behind its picture, because UIKit draws one for its own kind of button while it is selected. A chosen radio button is a circle with a dot now, and a ticked box is only the box, as in an app that uses `leptoskit_uikit` directly. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1726](https://github.com/leptoskit/leptoskit/pull/1726)
- **Keep VoiceOver inside a dialog the app draws.** An element with `aria_modal(true)` now holds VoiceOver on iOS while it is in sight, and VoiceOver goes to it when it opens. Before, the page behind it could still be read and pressed. On macOS the element now says that it is modal. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1558](https://github.com/leptoskit/leptoskit/pull/1558)

#### Open a modal from a menu on iPhone and iPad

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1601](https://github.com/leptoskit/leptoskit/pull/1601)

On iOS a `Modal` that opened as a `Popover` closed could stay off the screen, as when a menu's item asks "Delete this note?". UIKit shows nothing over a presentation that is on its way out, and takes down whatever is over it. An overlay now waits until the other one is gone, and one that was taken down along with another comes back.

A popover that is opened again while it is still closing comes back too, and one removed from the page while it is still opening no longer stays on screen.

- **Stop a finished pulse from playing on in later iOS screens.** On iOS, a view or label that wore a repeating animation kept it after it left the screen, and passed it to the next element that got the same view. After one pulsing loading line, unrelated buttons, cards and sheets faded in and out for as long as the app ran. A view now leaves its animations behind. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1553](https://github.com/leptoskit/leptoskit/pull/1553)
- **Read a labelled row whose parts are hidden on iOS.** A row with an `aria_label` whose parts are all `aria_hidden` was silent in VoiceOver. It is now read once, by its label. A labelled group with parts to read stays a group. A scroll view also moves back when what it holds gets shorter than where it had scrolled to. It used to count its own scroll bar as content, so a page that got shorter kept empty space below it, or went out of sight. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1556](https://github.com/leptoskit/leptoskit/pull/1556)
- **VoiceOver says a table's new order.** On iOS a press on the header of a sortable column says how the table is sorted now. VoiceOver kept quiet, and the order was heard only on coming back to the header. The same goes for every control but a text field: when a press gives it another `Element::aria_description`, VoiceOver reads that out. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1674](https://github.com/leptoskit/leptoskit/pull/1674)
- **VoiceOver goes through a scrolled page in order.** On iOS, swiping through a page that was scrolled part of the way jumped to the tab bar in the middle of it, and stuck at the page's last element. VoiceOver now goes through all of a `ScrollView` before what is around it. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1742](https://github.com/leptoskit/leptoskit/pull/1742)
- **Show an iOS switch's knob on a white track.** In a generated iOS app, a `Switch` takes the text colour for its track. On a dark screen with white text, a switch that is on had a white knob on a white track. The knob is now black while the track is nearly white. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1589](https://github.com/leptoskit/leptoskit/pull/1589)

#### Tables for VoiceOver on iOS

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1670](https://github.com/leptoskit/leptoskit/pull/1670)

VoiceOver knows a `DataTable`, and any view with the role of a table, as one on iOS: it says the row and the column a cell is in with the column's header, and a cell is one stop for all the text in it. Each text was a stop of its own that said nothing of its column.

A `Slider` whose page turns to a right-to-left language while it is open fills its track from the right side.

- **Survive a Mac field that gets the keyboard off screen.** AppKit's password autofill looks at a text field a moment after it got the keyboard. When the field's window was closed by then, or not shown yet, AppKit could raise an exception that ended the app. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1719](https://github.com/leptoskit/leptoskit/pull/1719)
- **Tab passes over the scroll bars on a Mac.** With Keyboard Navigation on, AppKit counts a scroll view's bars among the controls that Tab goes to. In a LeptosKit app the way from the last control of a page to the tabs below it went over "vertical scroll bar" and "horizontal scroll bar". They no longer take the keyboard. A page still scrolls to the control that does. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1714](https://github.com/leptoskit/leptoskit/pull/1714)

#### The caret stays while typing on a Mac

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1604](https://github.com/leptoskit/leptoskit/pull/1604)

On macOS the caret of a `TextArea` jumped to the end when the app replaced its text, and that of a `TextInput` kept its old distance from the start, so typing 12345 into a field that shows 12,345 gave 12,354. It now stays before the same text as it was, or as far along as the new text reaches, as on every other platform.

In a Rust app that hosts `leptoskit_appkit` itself, the keyboard also goes back to what had it when a `Popover` closes, and a text field gets its caret back with it.

#### Say what a described control is on a Mac

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1715](https://github.com/leptoskit/leptoskit/pull/1715)

VoiceOver said only the name of a button, field, drop-down or radio button in a generated Mac app once the app said anything more about it, such as a description, an error, or that it is required. "Country" came without "pop up button", and "Seats" without "edit text" or its value. It now says what the control is, as it does for one without a description.

`aria_hidden` had no effect on most of AppKit's controls and on pictures: VoiceOver stopped at a decorative picture without a word. They are left out now, in direct AppKit hosts too.

A `TextArea` gives its name, description and placeholder to the text that takes the keyboard. They were on the scroll view around it, so VoiceOver didn't say them when Tab came to the text.

- **Say a sortable column's name once per cell on the Mac.** VoiceOver reads a column's header before each cell, and one with a button in it came out as "Name, button, Name". In a generated Mac app it is now "Name". _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1724](https://github.com/leptoskit/leptoskit/pull/1724)
- **Read a hint out on macOS when it opens.** A `Tooltip` that opened on macOS was silent for a person with VoiceOver: nothing in a hint takes focus, so VoiceOver never came to its words. It now says them when the hint opens, as the screen readers on iOS, Android, Windows and Linux do. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1707](https://github.com/leptoskit/leptoskit/pull/1707)
- **Open a link with VoiceOver on a Mac.** In an app on macOS, opening a link with VoiceOver's own keys (Control, Option and Space) brought up an empty VoiceOver menu called "Jump" over the new page, which stayed until Escape. VoiceOver opens it when the page changes before it has finished pressing the link, so the link now follows a fifth of a second later. A click, Space and Return open it at once, as before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1759](https://github.com/leptoskit/leptoskit/pull/1759)
- **Open context menus in Mac windows behind another.** Up to macOS 26, a right click on a widget with `on_context_menu` did nothing while its window didn't have the keyboard, such as when another app was in front. Other apps open their menus there, and LeptosKit apps do now. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1717](https://github.com/leptoskit/leptoskit/pull/1717)
- **Take VoiceOver to a new page on the Mac.** When a page asked for focus on its heading, a generated Mac app only said the heading. VoiceOver stayed where the pressed link had been, and its next step went past the page. The heading now takes the keyboard until the person moves on, so VoiceOver reads on from there and so does Tab. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1723](https://github.com/leptoskit/leptoskit/pull/1723)
- **Open the Mac's password menu under the field.** The menu macOS offers in a password field, with 1Password and Passwords in it, opened on top of what was typed. It now opens just below the field. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1575](https://github.com/leptoskit/leptoskit/pull/1575)

#### Leave room for scroll bars on a Mac with a mouse

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1713](https://github.com/leptoskit/leptoskit/pull/1713)

With a mouse, or with "Show scroll bars: Always" in System Settings, macOS puts a bar beside the content instead of over it. A page was laid out as if the bar weren't there, so it covered the right edge, and a second bar came up below for what was hidden. Generated Mac apps also showed empty bars around everything that could scroll.

The layout now leaves the bar's width free while there is more content than fits, as a browser does. A generated app follows the setting while it runs, such as when a mouse is plugged in. A bar without anything to scroll is hidden.

`HeadlessBackend::set_scroll_bar_width`, `NativeSurface::scroll_bars_changed` and `lk_app_set_scroll_bar_width` are new, for hosts that draw the widgets themselves.

- **Scroll a page to the control with focus on macOS.** In a generated Mac app, Tab could move the keyboard to a control further down a `ScrollView` while the page stayed where it was, so the person couldn't see what they were about to press. AppKit doesn't scroll for this by itself. The page now moves as little as it takes to show the control and its focus ring, and so does every `ScrollView` around it. A mouse press scrolls nothing. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1708](https://github.com/leptoskit/leptoskit/pull/1708)
- **Say a slider's number on the Mac.** VoiceOver said how far along a slider was, such as "25%" for 3 days of 1 to 9. It now says the number, as on every other platform, or the words of `aria_value_text`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1725](https://github.com/leptoskit/leptoskit/pull/1725)
- **Say which tab of how many on a Mac.** VoiceOver says "1 of 6" for a tab in a generated Mac app: a view with `Role::TabList` now names the tabs inside it, however deep they are. Before, VoiceOver said only that it was a tab. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1716](https://github.com/leptoskit/leptoskit/pull/1716)
- **Reach views that come later with Tab on macOS.** AppKit works out where the Tab key goes once, as a window opens. In a Mac app everything the app showed after that, such as the next page, a field that a choice brings up, or a dialog's changed content, could be out of the keyboard's reach. The order now follows what the window shows. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1709](https://github.com/leptoskit/leptoskit/pull/1709)
- **Read tables with VoiceOver on macOS.** A `Table` in a generated Mac app was a table by name only: VoiceOver found neither its rows and columns nor the header over a cell. It now tells how large the table is, where each cell is, and which column and row headers belong to it, as it already does on iOS. A `grid` or `treegrid` counts as a table too. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1706](https://github.com/leptoskit/leptoskit/pull/1706)
- **Leave a text area with Tab on macOS.** Tab in a `TextArea` of a Mac app typed a tab character, so the keyboard couldn't get past the field with the keys that work everywhere else. Tab now goes to the next control and Shift+Tab to the one before, as on the web, Linux and Windows. Option+Tab still types a tab. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1710](https://github.com/leptoskit/leptoskit/pull/1710)
- **Reach macOS pressables with the keyboard.** With Keyboard Navigation on in System Settings, Tab now stops at a `Pressable` in a macOS app with a Swift host, as it does at a `Button`. Space or Return presses it, a focus ring shows where the keyboard is, and it reports `NativeEvent::Focus` and `NativeEvent::Blur`. Before, Tab passed it by. A click still leaves the keyboard where it was. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1543](https://github.com/leptoskit/leptoskit/pull/1543)

#### Expand binary render wire and optimize native renderers

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1481](https://github.com/leptoskit/leptoskit/pull/1481)

- Switch the macOS host controller from `lk_app_render` JSON decoding to `lk_app_render_pending` and `lk_app_render_binary`, matching iOS and Android.
- Expand the `LKB1` binary render transaction (bits 27–30) with typed encodings for `id`, `scroll_offset`, `focused`, `focus_request`, `overlay`, `slider`, `progress`, text-input props (`read_only`, `max_length`, `autocorrect`, `autocomplete`, `keyboard`, `capitalize`, `submit_label`), and all 21 platform-rendered `aria` fields across Rust, Swift, and Kotlin, eliminating `NativeProps::clone()` and JSON serialization on virtualized lists, scroll views, overlays, inputs, and ARIA widgets.
- Avoid O(N) per-child `NSView.subviews` copies on macOS append (`MacWidgetRenderer`) and track active overlays, scroll views, editors, and Rive nodes in sets on macOS, iOS, and Android so post-commit sweeps are O(1) when absent.
- Skip redundant release-mode Wasm guest `Element::validate()` (the host validates every assembled tree natively), reuse leaf elements by value without constructing dummy `Element::view()` placeholders, and add `font_family` to `LogBudget`'s O(1) prop-size fast path.

#### Let native apps show as much as they have memory for

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1580](https://github.com/leptoskit/leptoskit/pull/1580)

A native app no longer stops with a render limit error because a screen holds a lot. These limits are gone:

- 4,096 elements on the screen
- 64 KiB of text and other properties in one element, and 4 MiB in all of them
- 32 MiB of changes waiting to be drawn, and 64 MiB in one update
- 16 MiB of copied screen reader text. Labels past that are now cut short, and the app keeps running.

An app may now use 512 MiB of memory instead of 64 MiB, and run five times as many instructions in one turn. It still stops if it passes either of them, for example when it changes its interface in a loop that never ends.

When Rust plugins answer many calls in a row and each answer changes much of the screen, the platform now draws in between.

A text with more than 65,535 styled spans, or an animation with more than 255 keyframes, no longer stops the app either. On Android, spans with an underline, a link, or a size of their own now keep their colors and weights.

In `leptoskit_wasm`, `MAX_RENDER_ALLOCATED_NODES`, `MAX_NODE_PROPERTY_BYTES`, and `MAX_RENDER_COMMIT_BYTES` are removed, and `MAX_RENDER_WORK` is a `u64`.

- **Show digits for a number field on phones.** A `NumberInput` brought up the keyboard with letters on iOS and Android unless the app chose another. It now shows digits, a decimal separator and a minus sign, as `<input type="number">` does in a phone's browser. On Android, letters of a hardware keyboard no longer get into it, and `Keyboard::Date` and `Keyboard::Time` bring up digits too. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1720](https://github.com/leptoskit/leptoskit/pull/1720)

#### One rule for what screen readers announce

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1660](https://github.com/leptoskit/leptoskit/pull/1660)

A polite live region, such as `Status`, no longer reads itself out on iOS and macOS just because its screen opens. It speaks when its text changes, as it already did on Linux and the web. To announce something new, keep the region on the screen and change its text.

An `Alert` is announced as soon as it appears. In apps that use `leptoskit_appkit` or `leptoskit_windows`, which includes generated Windows apps, it was silent until its text changed.

#### Keep every letter typed into a text field on a phone

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1533](https://github.com/leptoskit/leptoskit/pull/1533)

Text fields on Android and iOS keep what a person types while the app works out its answer. Before, Android put the old text back after each letter and moved the cursor to the start, so "hello" came out as "olleh". iOS dropped letters typed quickly.

A field still shows the app's own value once the app has answered, so an app can refuse or rewrite what was typed. The cursor then stays where the person was typing. A field without a value keeps its text on Android too.

- **Let plugin calls made at once wait their turn.** An app that allowed large HTTP replies could only have two requests running on a device: a third made at the same time failed at once, although each reply was small. Calls to async plugins now wait for room, in the order they were made, and four of the largest replies fit at a time instead of two. A finished reply keeps only its own size reserved. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1534](https://github.com/leptoskit/leptoskit/pull/1534)
- **Menus open beside their button on phones and Macs.** In a generated iOS, Android or macOS app, a `Popover` inside a container with padding or a place of its own opened too far down and to the right, by as much as the container was from the corner of the screen. That is every `Menu` and `ComboBox`, whose button and list share a container. On Android the list could end up below the screen. `Flattener::for_backend` now picks the flattener that suits how a backend shows overlays. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1620](https://github.com/leptoskit/leptoskit/pull/1620)
- **Show a download notice only while an update is eligible.** The iOS and Android hosts recheck a staged release without consuming the app's one-time rollout prompts. The notice stays hidden during protected work and snoozes. Dismissing a download hides the same bundle across windows and restarts. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1515](https://github.com/leptoskit/leptoskit/pull/1515)

#### Readable plain controls on the Mac

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1607](https://github.com/leptoskit/leptoskit/pull/1607)

A `TextInput`, `TextArea` or `Button` without a background of its own took the text color of the page but kept the fill of the system's theme. On a dark page under the light theme that was white text on white. On macOS such a control now takes the theme that suits its text: the dark one for light text, and the light one for dark text. A color that shows on either changes nothing. The color of selected text follows too, also in a field that has a background. A plain `Button` of a generated Mac app now shows its title in the app's text color.

In a Rust app that hosts `leptoskit_android` itself, the fill of a plain `Button` suits its text in the same way.

On iPhone and iPad the text cursor now stays in place when the app replaces a letter and its separate accent with one accented letter, or the other way round.

#### Slim native host features, linker flags, and size profiles

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1480](https://github.com/leptoskit/leptoskit/pull/1480)

- Generate native host manifests with `leptoskit_bridge_ffi`'s slim `app-core` feature and enable `updates`, `codepush-http`, `dev-reload`, `detailed-errors`, and `rive` only when the app or build mode requires them.
- Gate desktop runner `dev-reload` and `rive` hooks behind optional features and drop unused `codepush-http` from TUI runners; apply `bundle.optimize` release profiles to Linux, Windows, and TUI desktop runners too.
- Disable default `wat` and `detailed-errors` features on `leptoskit_wasm` in the `leptoskit` facade crate.
- Gate the full Rust widget backends in `leptoskit_appkit` and `leptoskit_uikit` behind a default `backend` feature so `leptoskit_bridge_ffi` only compiles `AppKitTextMeasurer` and `UIKitTextMeasurer` for generated macOS and iOS apps.
- Add `strip = "symbols"` and `opt-level = 3` overrides for hot runtime crates (`wasmi`, `wasmi_core`, `wasmi_ir`, `leptoskit_yoga`, `leptoskit_native`) in `HOST_SMALLEST_PROFILE`.
- Add `-fvisibility=hidden -fvisibility-inlines-hidden -Wl,--exclude-libs,ALL -Wl,--icf=safe` to Android CMake builds and Swift `-Osize` + whole-module optimization + Clang `-Os` to Apple Release builds.

#### Say why an app stopped

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1733](https://github.com/leptoskit/leptoskit/pull/1733)

An app that can't go on shows the reason instead of its page, or "This app could not open. Close it and try again." On Android, TalkBack said only "leptoskit-error", a name meant for tests: it was the view's `contentDescription`, which TalkBack says instead of the text. The name is the view's resource id now, so tests find it with `By.res("leptoskit-error")` instead of `By.desc("leptoskit-error")`, and TalkBack says the message.

On iOS, VoiceOver goes to the message when it appears, and on macOS it says it. Until now it stayed on what was no longer there.

#### Tables say more to screen readers

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1600](https://github.com/leptoskit/leptoskit/pull/1600)

The button of a sorted column in a `DataTable` now says which way it sorts, on every platform. Before, only `aria-sort` did, which reaches the web alone and not every browser's screen reader. The words are `ascending` and `descending` in `TableLabels`. An app that names every field of `TableLabels` has to add the two, or end with `..TableLabels::default()`.

In a generated Android app TalkBack knows how many rows and columns a table or grid has, and where each cell is.

The rows of a `VirtualizedDataTable` were items of a list to a screen reader, not rows of the table. They are rows now, and each says which one it is with `aria-rowindex`.

#### TalkBack reads the heading after Back, and counts tabs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1652](https://github.com/leptoskit/leptoskit/pull/1652)

In generated Android apps, TalkBack moved to the heading of the screen someone came back to but often said nothing: it ignores a view that gets its cursor back within a second, and the renderer used the text that had it again for the heading. That text is no longer used again.

A `Role::TabList` counts its tabs: "Notes, tab, 2 of 3".

- **Keep roles on Android when a page follows another.** An Android app makes the texts of a new page from those of the last one. Such a text lost what the app says of it, so after the first change of page TalkBack no longer called a heading a heading, and didn't stop there when a person moved from heading to heading. The same went for every other role and state on a text. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1654](https://github.com/leptoskit/leptoskit/pull/1654)
- **Have TalkBack say every change it is told about.** TalkBack may leave out what a view has to say for half a minute after it last spoke, so that a clock or a download doesn't talk all the time. That also took the number of suggestions after the first letter, and what a button did when a person pressed it again. Live regions, buttons and sliders ask to be heard every time now. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1662](https://github.com/leptoskit/leptoskit/pull/1662)
- **Android: TalkBack stays on a new screen's heading.** For someone with a keyboard, a braille display or a remote, TalkBack left the heading of a new screen at once for the first control, on the way in and after going back. The heading, or any other text that `Element::focus_on` leads to, now holds input focus until the person moves on, and the next Tab goes on from there. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1653](https://github.com/leptoskit/leptoskit/pull/1653)

#### An unreadable picture no longer stops a released app

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1616](https://github.com/leptoskit/leptoskit/pull/1616)

An `Image` whose file was gone, or whose source was a web address, a `data:` URL or a bad `asset://` path, replaced a whole iOS, Android or macOS app with the error screen, in release builds too. A release build now logs the source and leaves the image empty, as it did for a missing asset. A debug build still stops and names the source.

The generated iOS, Android and macOS apps also load a picture by its plain path, and Android by an `android.resource://` URI, as the guide says.

#### Lead VoiceOver back when an overlay closes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1666](https://github.com/leptoskit/leptoskit/pull/1666)

On iOS VoiceOver started again at the top of the page after a dialog, a sheet, a menu or a popover had closed. It goes back to the control that opened it now, unless the app sends it somewhere else, as it does with a new page or `Element::focus_on`.

- In a dialog that opens on one of its buttons VoiceOver starts at the title, as in the alerts of the system. It said the name of the button and nothing of the question.
- A `Tooltip` lies on the page and is read out once. It was a popover that VoiceOver moved into, with the rest of the page out of reach.
- A sheet keeps clear of a camera on one side of the screen, as on a folded iPhone Duo.
- An overlay that opens again starts where it did the first time, and not where VoiceOver was when it closed.

- **VoiceOver finds what a press just opened.** After a press opened a part of a page on iOS, VoiceOver's next swipe passed over it, because it still knew the page as it was. It is told now when something comes or goes. A slider says "40" and no longer "40.0". In a generated app, pages also stay clear of the camera on a phone held sideways, and of the clock on a folded iPhone Duo. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1648](https://github.com/leptoskit/leptoskit/pull/1648)

#### Optional wasmi host feature, cached wasm-opt, fast imports

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1482](https://github.com/leptoskit/leptoskit/pull/1482)

- Make `wasmi` optional behind the default `interpreted` feature on `leptoskit_wasm` and add `compiled-only` features on `leptoskit` and `leptoskit_bridge_ffi` so precompiled Wasmtime AOT hosts without OTA Wasm fallback can omit `wasmi` (~647 KB / 30% smaller stripped host shared library).
- Cut `leptoskit_wasm` `node_insert` hot-path map lookups from 11 to 4, avoid allocating in `budget::commit_bytes` when no node sets `id` or `aria`, and cache the host `wasmtime::Engine` in a `OnceLock` across precompiled guest loads.
- Add content-addressed caching (`optimize_guest_cached`) for native guest `wasm-opt` runs under `<target_dir>/leptoskit/cache/guest-opt/`.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Features

#### Opt-in host features and wasm32 parking_lot removal

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1465](https://github.com/leptoskit/leptoskit/pull/1465)

- **`leptoskit_bridge_ffi`**: Split the `app` feature into `app-core` plus opt-in `updates`, `codepush-http`, `dev-reload`, `rive`, `detailed-errors`, and `wat` features. Existing callers enabling `features = ["app"]` keep identical behavior, while slim native hosts can enable `app-core` (and combine it with `async-host` or `compiled`) without pulling in `leptoskit_codepush`, `ureq`/`rustls`, the native C++ Rive runtime, `wasmi/wat`, or `serde_path_to_error`. Disabled `lk_updates_*`, `lk_bundle_entry`, and `lk_dev_*` C ABI functions still export stubs returning clear diagnostics so Swift and Kotlin hosts link unchanged.
- **`leptoskit_wasm`**: Gate `serde_path_to_error` (`detailed-errors`) and `wasmi/wat` (`wat`) behind default features so callers using `default-features = false` can omit both in release hosts that only load binary `.wasm` guests.
- **`leptoskit_reactive` and `leptoskit_web`**: Scope `parking_lot` to non-single-threaded-`wasm32` targets and use a lightweight `std::sync::Mutex` wrapper on single-threaded `wasm32`, removing `parking_lot` and its transitive crates from single-threaded Wasm guest and browser builds.

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

- **Run release Android apps as machine code.** `leptoskit native build android --release` (and the other Android targets: `android-x86_64`, Wear OS and Quest) compiles the guest to machine code for the phone, `.leptoskit/<host>/app.cwasm`, with `leptoskit_wasm::package`, and the generated registrant embeds it and creates the app through the new `leptoskit_bridge_ffi::app::create_packaged_with_context`. The host builds with the bridge's new `compiled` feature, which runs that machine code on Wasmtime's runtime. A guest code push delivered after the store build doesn't match the package's fingerprint, so the app interprets it, as it does every guest in a debug build or with a bridge that lacks the feature. `App::packaged` loads a guest the same way from Rust, and app creation logs whether the guest runs as machine code. `WasmHost::packaged` now logs a package from another guest at info rather than as a warning, since code push makes it routine. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1172](https://github.com/leptoskit/leptoskit/pull/1172)

#### Auto-install [theme] tokens across web and native hosts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1317](https://github.com/leptoskit/leptoskit/pull/1317) · _Closed issues:_ [#638](https://github.com/leptoskit/leptoskit/issues/638), [#647](https://github.com/leptoskit/leptoskit/issues/647)

- Add a process-wide fallback store and `Theme::install_global_json` in `leptoskit_native` so theme tokens installed by a host on startup are visible across guest/worker threads.
- Export `lk_theme_install` (C ABI + JNI) in `leptoskit_bridge_ffi` and automatically install bundled `theme.json` during iOS, macOS, and Android host startup before the first guest render.
- Emit and auto-link `leptoskit-theme.css` during web and browser extension builds and write `theme.json` beside `fonts.json` for native builds, eliminating manual Rust token duplication.

#### Cross-platform pointer, layout, gesture, and boundary APIs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1371](https://github.com/leptoskit/leptoskit/pull/1371)

`Element` gains unified `on_pointer`, `on_hover`, `on_wheel`, `on_context_menu`, and `on_layout` listeners across web and native platforms, with bubbling for pointer/wheel/context-menu events and target-only delivery for hover and layout notifications.

`Gesture` trees now serialize across the Wasm guest boundary via `GestureSpec` with bounded nesting depth and node counts so the host gesture arena drives guest gesture callbacks deterministically without requiring closures in Wasm host code. `WasmHost::pointer` and `WasmHost::advance_gestures` feed the arena and forward recognized callbacks to the guest, and `on_layout` notifications flow back to guests with bounded recursion depth.

`leptoskit_native` and `leptoskit::prelude` add fallible `Result`-based `ErrorBoundary` and `Suspense` builders that recover reactively on both web (`wasm32` with `panic = "abort"`) and native surfaces. The generated macOS, iOS, and Android native renderers now forward keyboard events through the bridge FFI (`kind = 11`) with normalized W3C key names and modifiers, and the bridge FFI event decoder supports append-only kinds `11..=16` (`Key`, `Pointer`, `Hover`, `Wheel`, `ContextMenu`, `Layout`).

#### Give Linux apps the display frame clock

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1188](https://github.com/leptoskit/leptoskit/pull/1188)

`leptoskit::guest::next_frame` answered `Unavailable` on Linux, because the GTK runner offered no frame clock, so an app animating there could only follow a timer. `PluginHost` now offers one: `enable_frames` registers it, `wants_frame` says whether the guest waits for a frame, and `frame` resolves every wait and lets the guest render inside the same callback. `Frame` is re-exported from `leptoskit_bridge_ffi::app`.

The Linux runner that `leptoskit new` writes turns it on and drives it from the window's GTK frame clock, only while the guest waits, so an idle app draws no frames. An existing Linux runner gets it by calling `plugins.enable_frames(&mut host)?` after `generated::plugins` and running `PluginHost::frame` from a tick callback while `wants_frame` holds; see the runner template's `GuestWake`.

- **Accept files dropped on a Mac app window.** The native document picker can report file drag enter, leave, and drop events. Apps can read several dropped files using the picker's byte limits, without receiving their paths or granting lasting access to them. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1182](https://github.com/leptoskit/leptoskit/pull/1182)

#### Retained Canvas element, LK2D protocol & WebGL2 portability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1383](https://github.com/leptoskit/leptoskit/pull/1383)

- Add `NativeKind::Canvas`, `Element::canvas(CanvasId)`, and the `Canvas(CanvasId)` component builder (rendering `<canvas data-lk-canvas="id">` on web with accessible `role="img"` / `aria-label` or `aria-hidden` semantics), plus the `canvas` and `canvas-renderer` features on `leptoskit`.
- Add the compact binary `LK2D` retained display-list protocol (`CanvasId`, `PathId`, `ImageId`, `PictureId`, `CanvasOp`, `RetainedCanvas`, `encode_ops`/`decode_ops`) and `CanvasHub` sharing `leptoskit_gpu::GpuHub::global()`.
- Replace storage buffers in `leptoskit_canvas/src/shader.wgsl` with a universal `Rgba32Float` 2D paint texture, switch stencil attachments to `Depth24PlusStencil8` with dynamic `1×`/`4×` MSAA probing, and validate shader translation across MSL, SPIR-V, HLSL, and GLSL ES 3.0 (WebGL2) via `naga`.
- Add a reusable `TessellatorPool` with a collision-free bounded LRU path tessellation cache, hardware `set_scissor_rect` fast-path and culling for axis-aligned rectangular clips, clip-bounded layer texture allocation and compositing, final-pass `StoreOp::Discard` for TBDR GPUs, and render-pass state deduplication.

#### Shared leptoskit_gpu substrate & 120 Hz ProMotion surfaces

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1381](https://github.com/leptoskit/leptoskit/pull/1381)

- Added `crates/leptoskit_gpu`: process-wide `GpuHub`/`GpuDevice` singleton, automatic `RenderTier::{Modern, Compat}` capability probing, opportunistic modern feature negotiation (compute, timestamps, HDR `Rgba16Float`, multiview, BC/ASTC/ETC2, indirect draw), runtime MSAA probing, unified surface configuration and frame acquisition, and device-lost generation tracking + automatic recovery.
- Rewired `leptoskit_3d` and `leptoskit_canvas` onto `leptoskit_gpu`, deleting duplicated platform `wgpu` feature tables, device initialization, and surface alpha-mode logic so 2D canvases and 3D scenes share one GPU device and queue per process.
- Upgraded `NativeScene3d.swift` to prefer 120 Hz ProMotion (`CAFrameRateRange(minimum: 30, maximum: 120, preferred: 120)`) with adaptive `presentsWithTransaction` during live resize for tear-free resizing without steady-state stalls.

### Fixes

- **Binary props expansion and native platform parity.** Extended the `LKB1` binary render transaction with typed fields for `direction`, `italic`, `line_height`, `font_family`, `checked`, `running`, `border_widths`, and `spans`, eliminating JSON fallback on hot widgets and cutting wire size by >3x. Updated macOS, iOS, and Android renderers with full WAI-ARIA roles/states/live announcements, RTL layout and text alignment, system-font italic, per-edge borders, rich `TextSpan` rendering, controlled text input rollback, OS reduced-motion support, and native `Select`/`ColorPicker` controls, and wired OS dark-mode propagation in Linux, Windows, and TUI hosts. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1367](https://github.com/leptoskit/leptoskit/pull/1367)
- **Keep editors visible above the iOS keyboard.** Generated iOS apps resize their main screen above the docked keyboard. If a focused editor sits low in a scroll view, the app scrolls it into view when the screen shrinks. Scrolling stays under the person's control between viewport changes. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1180](https://github.com/leptoskit/leptoskit/pull/1180)

#### Add native Form, HiddenInput, and named form controls

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1254](https://github.com/leptoskit/leptoskit/pull/1254) · _Closed issues:_ [#763](https://github.com/leptoskit/leptoskit/issues/763)

Adds first-class cross-platform form primitives and HTML form attributes so forms round-trip cleanly through web SSR/CSR (including progressive enhancement without JavaScript) and coordinate submission natively:

- `Form()` (`NativeKind::Form`) renders `<form>` on web with safe `action`, `method` (`FormMethod`), `enctype` (`FormEnctype`), `novalidate`, and `on_submit` (preventing default only when handled). On native surfaces, pressing a descendant `Button::submit()` dispatches `NativeEvent::Submit` to the enclosing `Form`.
- `HiddenInput(name, value)` (`NativeKind::HiddenInput`) renders `<input type="hidden">` on web and stays non-visual on native hosts.
- `Button::submit()` / `Button::button_type(ButtonType::{Button, Submit, Reset})` and `name`/`value` support on `Button`.
- `.name(...)`, `.required(...)`, `.pattern(...)`, `.value(...)` (for `Checkbox`, `Radio`, `Switch`, `HiddenInput`, `Button`, including checkbox groups like `repositories[]`), and `.indeterminate(...)` on `Checkbox` (`aria-checked="mixed"` + live DOM `.indeterminate`).
- Upgrades `leptoskit_form` (`input`, `submit_button`, and new `form_element`) to emit named, required inputs, `<button type="submit">`, and `<form>`.

#### Add NumberInput, FileInput, ColorPicker, and date pickers

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1304](https://github.com/leptoskit/leptoskit/pull/1304)

Adds first-class cross-platform HTML input controls and builder helpers:

- New primitives: `NumberInput()` (`NativeKind::NumberInput`), `FileInput()` (`NativeKind::FileInput`), and `ColorPicker()` (`NativeKind::ColorPicker`), plus `.step(...)` and `.accept(...)` builders.
- Ergonomic date/time builders: `DatePicker()`, `TimePicker()`, and `DateTimePicker()`.
- Web (`leptoskit_web`): renders native `<input type="number|file|color|date|time|datetime-local">` with `<label for>`, bounds/step/accept/multiple attributes, controlled listeners, and browser-safe `FileList` filename reading.
- Native & TUI: wired across wire ABI (codes 29–31), terminal keyboard/mouse stepping, and desktop/mobile backends and bridge renderers.

#### Keep rarely set props behind one pointer

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)

`NativeProps` now holds the props most widgets set (text, source, colors, borders, opacity, fonts, alignment, direction, ARIA, and id) and keeps the rest in `RareProps`, behind one pointer in its `rare` field that stays unset until one of them is set. The props shrink from 640 to 192 bytes and an element from 1,000 to 552, so comparing, copying, and dropping a common widget touches about half the memory it did. In the native benchmark's screen guest, each scenario costs 6–12% fewer host CPU instructions: drag scrolling 9.9%, fling scrolling 9.5%, a ticker frame 12.2%, creating 1,000 cards 9.9%, and updating them 11.5%.

Reading and assigning a rarely set prop is unchanged: `props.checked` reads `props.rare.checked` through `Deref`, and `props.checked = Some(true)` sets it through `DerefMut`. Serialized props keep the same flat keys. Code that names rarely set props in a `NativeProps` struct literal or pattern moves them into `RareProps`:

```rust
let props = NativeProps {
	text: Some("Search".into()),
	rare: RareProps {
		placeholder: Some("Type to search".into()),
		..RareProps::default()
	}
	.into(),
	..NativeProps::default()
};
```

Moving a rarely set prop out of owned props takes it from `props.rare.into_props()`, or clones it. To clear one without allocating, check `props.rare.get_mut_if_set()` first.

#### Add RichText sanitized HTML and Link target/rel support

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1306](https://github.com/leptoskit/leptoskit/pull/1306) · _Closed issues:_ [#766](https://github.com/leptoskit/leptoskit/issues/766), [#767](https://github.com/leptoskit/leptoskit/issues/767)

Resolves #766 and #767:

- `RichText(html)` / `SanitizedHtml(html)` (`NativeKind::RichText`, wire code 32): sanitizes HTML fragments via a built-in allow-list sanitizer (stripping `<script>`, `<iframe>`, `on*` handlers, and unsafe URLs), renders sanitized HTML on web SSR & CSR, and automatically extracts clean, entity-decoded plain text on native desktop, mobile, and terminal backends.
- Link `target` & `rel`: adds `Element::rel(...)`, `Element::target_name(...)`, `LinkTarget::{Parent, Top}`, and ergonomic `Link(label, href)` while always preserving `noopener noreferrer` on `target="_blank"` anchors.

#### Harden worker sandboxes, desktop plugins, and releases

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1411](https://github.com/leptoskit/leptoskit/pull/1411)

Completed Track D runtime and release hardening across cloud workers, desktop/terminal hosts, Android builds, and infrastructure graph releases:

- **Fail-closed build worker sandboxing (`leptoskit_cloud_worker`, `leptoskit_cloud_platform`)**: `leptoskit-cloud-worker run` for `build` workers now requires an explicit sandbox (`--build-sandbox`, `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`, or a hardened built-in profile) unless `--allow-unsandboxed-builds` is explicitly passed. `external-microvm` fails closed without a sandbox runner in both the worker and `build-app`, hyphen-prefixed sandbox arguments (`--build-sandbox --unshare-pid`) are accepted by clap, and `leptoskit_cloud_platform` emits `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE=rootless-buildkit` on rootless build-worker pods.
- **Windows & terminal `PluginHost` wiring (`leptoskit_cli`, `leptoskit_bridge_ffi`)**: Enabled Sync, Worker, and Async Rust plugins on Windows and terminal runners (`HostCapabilities`, `rust_desktop.rs`, `WindowsMain.rs`, `TuiMain.rs`, and `new_project.rs`), removed the obsolete `without_plugins` workaround, and added `PluginHost::has_running` and `PluginHost::pump_changed` for poll-driven runners.
- **Android Studio JBR auto-detection (`leptoskit_cli`)**: `gradle_build` and `gradle_release` automatically detect Android Studio's bundled JetBrains Runtime (macOS, Linux, Windows) when `JAVA_HOME` is unset or invalid without overriding a valid user `JAVA_HOME`.
- **Strict graph approvals & ordered dependency activation (`leptoskit_cli`)**: Implemented `--policy strict` Ed25519 quorum verification (`--approval`, `--approval-trust`, independent pins, TOCTOU recheck before activation) and deterministic topological host/unit dependency activation (`ordering.rs` + `unit_order` enforcement in `instances.py`).

#### Add cross-platform `Select` component with optgroups

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1255](https://github.com/leptoskit/leptoskit/pull/1255) · _Closed issues:_ [#763](https://github.com/leptoskit/leptoskit/issues/763)

Adds a first-class `Select()` (`NativeKind::Select`) dropdown/picker control and `SelectOption`:

- Builders: `Select()`, `.option(value, label)`, `.option_item(SelectOption::new(v, l).group(...).disabled(...))`, `.options(...)`, `.multiple(bool)`, alongside `.name(...)`, `.value(...)`, `.placeholder(...)`, `.required(...)`, and `.on_change(...)`.
- Web (`leptoskit_web`): renders native `<select>` with `<option>`, `<optgroup>`, `<label for>` auto-wiring, live `HtmlSelectElement.value` syncing, and controlled `"change"` event dispatch (supporting both JS-enhanced reactive selection and no-JS SSR form submission).
- Terminal (`leptoskit_tui`): keyboard-focusable selector rendering `[ selected v ]` with Up/Down/Left/Right/Enter/Space and click option cycling.
- Wired across wire ABI (code 28), native backends, and Swift/Kotlin bridge renderers.

#### Draw focus by hand on Skribble controls

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1187](https://github.com/leptoskit/leptoskit/pull/1187)

A focused Skribble control now shows focus by redrawing its own hand-drawn outline in the focus colour with a heavier stroke, and no platform focus ring appears on it. Before, a focused `WiredInput` on macOS showed AppKit's crisp blue rounded ring around the real text field, inset inside the pen-drawn frame and over a bezelled fill of its own, so the field read as a box inside a box; browsers drew their outline the same way.

- `WiredInput` redraws its frame while the field holds focus. `WiredButton`, `WiredCheckbox`, `WiredRadio`, `WiredSwitch`, the map's zoom buttons and pressable pins redraw their outline after keyboard navigation and not after a click, as the web's `:focus-visible` does. Each takes a `focus` tone; the default, `focus::FOCUS`, is a blue ballpoint that keeps 3:1 against the paper in light and dark, drawn at twice the theme's line (at least 3 points). On a filled control the outline is drawn over a band of paper, so it stands apart from a fill close to the pen. The outline covers the control like its border does, so focus moves nothing.
- `leptoskit_skribble::focus` holds the rule and `FocusOutline`, which a control you draw yourself uses to follow it: put `indicator()` after the border and pass the focusable element through `control()`.
- `Element::draws_own_focus` says the app draws a control's focus indicator, so the platform draws none: the web sets `outline: none`, macOS turns off the field's or button's focus ring, iOS sets a focus effect that draws nothing, and Android turns off the default focus highlight. `Element::focus_indicator` marks the drawn indicator; the web shows it only while focus is inside its frame (`FocusIndicator::WhileFocused`) or the control has keyboard focus (`FocusIndicator::WhileFocusVisible`).
- The generated macOS app draws no bezel or fill of its own inside a text field the app paints (a background, border, or corners), as the AppKit backend and text areas already did, and reports focus when a field gains it rather than at the first keystroke.
- The AppKit backend turns a painted field's focus ring off only when the app draws its own, so a painted field without a drawn indicator keeps the system ring.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Android alarms that run app code

_Owner:_ Ifiok Jr. · _Introduced in:_ [24d6fbc](https://github.com/leptoskit/leptoskit/commit/24d6fbcae5293e9d397cd1d06938ce3ced7f6b54) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_plugin_android_alarm_manager` ports Flutter's `android_alarm_manager_plus`. Guests schedule one-shot and repeating Android `AlarmManager` alarms by integer ID, with exact, wakeup, allow-while-idle, alarm-clock and reschedule-on-reboot options, check and request the Android 12+ exact-alarm permission (or fall back to inexact timing), cancel and list alarms, and receive fired alarms through a bounded on-device queue that survives process death: `next()` waits for one, `drain()` takes the ones that fired while the app wasn't running. An alarm marked `headless` starts the app's guest without a window when no guest is running, so `handle_launch` can run app code for it within an eight-second budget. iOS, macOS, Windows, Linux, HarmonyOS and the browser return `Unavailable`.

The plugin declares its alarm and boot receivers with the `android-receivers` runtime metadata, which the host-project docs now describe. The Android host gains `NativeHeadlessGuest`, which runs the bundled guest with no window for a receiver or job and discards what it draws.

#### Android Back goes back a route

_Owner:_ Ifiok Jr. · _Introduced in:_ [a93214e](https://github.com/leptoskit/leptoskit/commit/a93214edc8e5f6c7999c628285093f15cf188639) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The Back gesture and Back button in an Android app now go back one route through the file router, and leave the app only from the first route. Before, Back always left the app: Android 16 delivers Back to an app that targets it only through an `OnBackInvokedCallback`, which the generated activity never registered, and on every Android version the host's question to the router went nowhere.

- `leptoskit_wasm`: `WasmHost::system_back` offers Back to the guest's optional `leptoskit_system_back` export, then flushes and commits what changed. A guest without the export answers `EventOutcome::Unhandled`, and the platform leaves.
- `leptoskit_bridge_ffi`: `lk_guest_system_back` offers Back on the guest thread, and `lk_guest_take_system_back` takes the answers in order. `LeptosKitApplicationView.offerSystemBack` now takes a callback, `(Boolean) -> Unit`, that runs on the main thread with `true` when the router went back.
- `leptoskit_cli`: the generated `MainActivity.kt` registers an `OnBackInvokedCallback` on Android 13 and later and keeps `onBackPressed` for earlier versions; the generated manifest sets `android:enableOnBackInvokedCallback="true"`.

Apps scaffolded before this keep leaving on Back until they copy the new `MainActivity.kt` Back code and the manifest attribute from a new project; [the Android page](https://leptoskit.dev/docs/platforms/android.html#the-back-gesture) lists them.

#### Draw Android text whole, on the lines layout measured

_Owner:_ Ifiok Jr. · _Introduced in:_ [a805cc5](https://github.com/leptoskit/leptoskit/commit/a805cc539548d835751e641de1153f09da085c67)

Android labels and buttons now take every setting that decides where text breaks from the same place layout measures with, so a word whose ink is wider than its advances no longer loses its last letter on Android 15 and later. Ink that reaches past a line box, such as a descender under a tight `leading-*` or an overhang left of the first glyph, is drawn as it is on the web, and only `overflow-hidden` and scroll views cut what their children draw.

In apps the CLI generates, line heights grow with the user's font scale exactly as font sizes do, in layout and in drawing. With larger text set in the device's settings, labels with a line height become taller; children that overflow a view without `overflow-hidden` now show. A host that calls `lk_app_set_text_measurer` receives the line height as a new argument before the output and returns the height of the lines at it.

#### CanvistEditor: a place for a canvist text editor

_Owner:_ Ifiok Jr. · _Introduced in:_ [5c71502](https://github.com/leptoskit/leptoskit/commit/5c71502b830239c1bcbf9301497142aa2003aa9a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`CanvistEditor(id)` is a new element, with its own `NativeKind::CanvistEditor`, that marks where a [canvist](https://github.com/canvist/canvist) text editor shows. The app owns the editor through a state handle and gives the element the handle's id, so the document never travels through props. `placeholder`, `read_only`, and an accessible label work as on a `TextArea`, and the element must have a name like any text field.

This change adds only the place. On the web the element renders an empty `<div data-lk-canvist-editor="id">` that the editor's host looks for, and a server-rendered page names the browser's own editor on it when it hydrates; the host is the experimental, unpublished `leptoskit_canvist` crate, and the `leptoskit` component that joins the two comes next. macOS, iOS, Android, Linux, and Windows show an empty view, the terminal a dim block, and the watch surfaces refuse the element. The Swift and Kotlin renderers that generated apps use show an empty view too; the Swift ones used to stop on a kind they did not know.

The wire name is `canvist_editor`, appended last in the wire kind table, so existing codes keep their meaning.

#### Date and time fields on `TextInput`

_Owner:_ Ifiok Jr. · _Introduced in:_ [bbc40cd](https://github.com/leptoskit/leptoskit/commit/bbc40cd01577edbdf282bacbda927be4835fdcd2)

`Keyboard` gains `Date`, `Time`, and `DateTime`, which make a `TextInput` a date or time field without hand-written JavaScript. Its value is the ISO 8601 text a browser's own picker produces: `YYYY-MM-DD`, `HH:MM`, or `YYYY-MM-DDTHH:MM`, with no offset or time zone. `Element::min` and `Element::max` bound it in the same format, `NativeProps::min` and `NativeProps::max` read the bounds back, and `Keyboard::check` checks a value against the format, the calendar, and the bounds, answering a `DateTimeError` (`Empty`, `Malformed`, `BeforeMin`, or `AfterMax`).

The web renders `<input type="date">`, `type="time"`, or `type="datetime-local"` with `min` and `max`. Every other platform has no picker yet and shows a text field with the format as its placeholder, which `Element::keyboard` sets when the field has none: iOS (UIKit and the Swift renderer) offers its numbers-and-punctuation keyboard, the terminal takes only digits and the format's separators up to its length, and Android, macOS, Windows, and GTK take any text. No native platform enforces the bounds. Matching on `Keyboard` now needs arms for the three new kinds.

#### Move keyboard focus once with `FocusRequest`

_Owner:_ Ifiok Jr. · _Introduced in:_ [f9752b8](https://github.com/leptoskit/leptoskit/commit/f9752b87d178230e24d89cb8df527e6f7e9518b6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`FocusRequest::new()` makes a `Copy` handle. Give it to a widget with `focus_on(request)` and call `request()` from any handler: focus moves to that widget once, after the screen next updates, and later updates leave focus where the person has since put it. Use it to land in the code field after a code is sent, to return to the button that opened a menu, or to put a screen reader on an error summary. `focused(true)` is unchanged and still suits a widget that should always hold focus.

It works on every backend: `focus()` on the web (text and containers get `tabindex="-1"` so they can take it), the focus ring in the terminal, `grab_focus` on GTK, first responder on macOS and iOS, `SetFocus` on Windows and `requestFocus` on Android. Where a platform has no keyboard focus for a widget, iOS and Android move the VoiceOver or TalkBack cursor instead, and macOS and Windows leave focus alone. On macOS, Windows, iOS and Android the widget does not hear a `Focus` event for a requested move.

Renderer authors: `NativeProps` gains `focus_request`. `NativeSurface` sends it only with the commit that makes a new request, so a backend focuses `MutationList::focus_target()` after applying a batch and keeps no state.

#### Versioned native capability contracts

_Owner:_ Ifiok Jr. · _Introduced in:_ [442b38b](https://github.com/leptoskit/leptoskit/commit/442b38b81352231ebb9810f646247bd548ed353c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Native builds now resolve a typed host capability descriptor from the destination flavour, the plugin registrations they actually generated, and the non-secret plugin options. `native bundle` writes `capabilities.json` beside the bundle with a stable SHA-256 digest, and the mobile host embeds the same descriptor in `codepush.json`.

`[native]` gains `required-plugins`, `optional-plugins`, `required-capabilities`, and `optional-capabilities`. A required plugin or capability the selected host cannot run fails the build before packaging, regardless of `missing-plugins`; an optional omission warns with the platform and reason. Existing `plugins` and `missing-plugins` keep their behavior when no requirement lists are set, and a capability declaration never grants access.

Signed releases carry versioned required/optional requirements in `runtime.json`. The installed host checks them against its own descriptor before staging or activating an update; unsupported, unknown, or experimental-without-opt-in requirements are refused. Releases built before this format still pass the legacy ABI, shell, and plugin checks and are reported as legacy, never as verified-compatible. Unknown contract versions and conflicting or duplicate entries are rejected.

Guest requirements bind the bridge protocol as well as the rendering ABI. Explicitly optional plugins no longer enter the legacy required-plugin list. Watch preparation checks requirements before writing its stubs and emits a descriptor; standalone bundles place host evidence beside the output directory.

Updates whose older-style plugin grants have no available implementation report `incomplete` while preserving the existing missing-plugin fallback. Explicit required entries still reject unavailable plugins; explicit optional entries may be omitted. A versioned host descriptor must agree with its own grant list before it can check a release.

Generated iOS and Android update controls show whether host requirements were checked, plugin availability remains incomplete, or only legacy checks ran. A missing report from an older runtime is shown as unreported. None of these states claims that the updated app passed device tests.

The descriptor also names `host.timer` where the generated host enables the reserved `leptoskit.timer` plugin, so `required-capabilities = ["host.timer"]` fails before packaging on hosts that run no guest and is checked by code push on older store builds.

#### An app's own fonts on every platform

_Owner:_ Ifiok Jr. · _Introduced in:_ [b4744bd](https://github.com/leptoskit/leptoskit/commit/b4744bd432011c953a8a1a932f3306b270eed0ef) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Declare the typefaces an app bundles once, in `leptoskit.toml`, and choose one with the class the web already uses:

```toml
[theme.fonts.hand]
family = "Skribble Noto Sketch"
faces = [
	{ file = "fonts/NotoSketch-Regular.ttf" },
	{ file = "fonts/NotoSketch-Bold.ttf", weight = 700 },
	{ file = "fonts/NotoSketch-Italic.ttf", style = "italic" },
]

[theme.fonts.display]
faces = [{ file = "fonts/Recursive.ttf", weight = [300, 1000] }]
```

`font-[var(--hand)]` now draws the family on the web, iOS, Android, and macOS, and every text inside the element inherits it. Faces are matched by weight and style as `@font-face` rules are, a variable face draws the weight asked for on its `wght` axis, and layout measures each label in the face that draws it.

- The build checks every declared file and stops with an error naming the `[theme.fonts]` entry and the path it looked at when a file is missing or isn't a TrueType or OpenType font.
- Native builds write `fonts.json` beside the app bundle; the generated iOS, Android, and macOS hosts register the files before their first layout. The web build writes and links `leptoskit-fonts.css`.
- `leptoskit_native::fonts` holds the manifest, the face selection, and `install` for hosts written in Rust; `NativeProps::font_family` and `TextStyle::{italic, face}` carry the choice to measurement and drawing. `font-sans`, `font-serif`, and `font-mono` now return to the system font on native platforms.
- The AppKit and UIKit backends draw and measure declared faces once installed. The host text measurer's C ABI gains the face to measure in, and `lk_fonts_install` and `lk_fonts_select` let Swift and Kotlin hosts install the manifest and choose faces exactly as layout does.
- Windows, Linux, HarmonyOS, watchOS, the terminal, and the Rust `leptoskit_android` backend still draw the system font.

#### Android presents Modal as a dialog and Popover as a popup

_Owner:_ Ifiok Jr. · _Introduced in:_ [f740aa1](https://github.com/leptoskit/leptoskit/commit/f740aa1e5c264305477d17f75c66296993833da2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

On Android a `Modal` is now a dialog in a window of its own: it dims the screen, keeps touches, the keyboard and TalkBack to itself, and is as large as what the modal holds. A `Popover` is a popup window placed beside its anchor where `placement` says. The Back gesture, Escape and a touch outside ask to dismiss. A dialog stays until your `open` signal closes it. The Back gesture closes a popup window before your app hears of it, so a popover your app keeps open is shown again. `initial_focus` moves focus to the named element when the overlay opens. This holds for generated Android apps (the Kotlin renderer) and for Rust hosts on `AndroidBackend`.

What differs from the web: the modal's own background is not drawn, because the dialog dims the screen, and a dialog needs an Activity behind the view the tree is mounted in.

`WidgetHost` gains `overlayShown`, `overlayDialog` and `overlayPopup`. Generated Android projects ship one more Kotlin file, `NativeOverlayView.kt`.

This also restores two things the Android host needed to compile: an import in `WidgetHost.kt` and the `Dismiss` case in the probe.

#### iOS presents Modal as a sheet and Popover as a popover

_Owner:_ Ifiok Jr. · _Introduced in:_ [9055533](https://github.com/leptoskit/leptoskit/commit/905553347de313983dc7fadd12b419d286dabe38) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

On iOS a `Modal` is now a form sheet: it dims the screen, keeps touches and VoiceOver to itself, and gives focus back when it closes. A `Popover` is a system popover pointing at its anchor, on an iPhone as well as an iPad. A swipe down on the sheet, a press outside the popover, Escape on a hardware keyboard and the VoiceOver escape gesture all ask to dismiss, and the overlay stays until your `open` signal closes it. `initial_focus` raises the keyboard for a field and moves the VoiceOver cursor for anything else. This holds for generated iOS apps (the Swift renderer) and for Rust hosts on `UIKitBackend`.

What differs from the web: a sheet is as large as what the modal holds on an iPad and as wide as the screen on an iPhone, and the modal's own background is not drawn; and a popover is centred on its anchor, so `placement` picks above or below only.

`UIKitBackend` gains `overlay_shown`, `overlay_controller`, `perform_dismiss` and `present_overlays`. A controller that mounts the tree itself calls `present_overlays` from `viewDidAppear:`; `UIKitHost` does so already. Generated iOS projects ship one more Swift file, `MobileOverlayView.swift`.

#### macOS shows Modal as a sheet and Popover as NSPopover

_Owner:_ Ifiok Jr. · _Introduced in:_ [4cba9d4](https://github.com/leptoskit/leptoskit/commit/4cba9d4cc9bafbfdd824dfca3ce310b3ad3cda0d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

On macOS a `Modal` is now a sheet on the app's window: it dims the window, keeps clicks and the keyboard to itself, and gives focus back when it closes. A `Popover` is an `NSPopover` pointing at its anchor. Escape asks to dismiss either one, and a press outside asks to dismiss a popover. `initial_focus` moves focus into the overlay when it opens. This holds for generated macOS apps (the Swift renderer) and for Rust hosts on `AppKitBackend`.

What differs from the web: a sheet is as large as what the modal holds and the modal's own background is not drawn; a sheet has no outside to press; and a popover is centred on its anchor, so `placement` picks above or below only.

`AppKitBackend` gains `overlay_shown`, `overlay_window` and `perform_dismiss`, and `open_window` shows overlays that were already open. Generated macOS projects ship one more Swift file, `MacOverlayView.swift`.

#### Modal and Popover show content above the screen

_Owner:_ Ifiok Jr. · _Introduced in:_ [08a70cb](https://github.com/leptoskit/leptoskit/commit/08a70cb0dbd8a153b2b8eb285099920fb6d2252c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`Modal(open)` blocks the screen until it is answered, and `Popover(anchor, open)` hangs from the element with that `id`. Both stay in the tree while closed. `.on_dismiss(...)` hears Escape and a press outside as a request to close, and the overlay closes when the next build says so. `.initial_focus(id)` names what takes focus on opening, and `.placement(Placement::BelowEnd)` picks a popover's side. In `view!` they are `<Modal open=…>` and `<Popover anchor=… open=…>`.

On the web a `Modal` is a `<dialog>` opened with `showModal()` and a `Popover` uses the `popover` attribute, so the browser supplies the top layer, the inert page, the focus trap and focus restore. The terminal draws overlays last, keeps Tab inside an open modal, and gives focus back on close.

macOS, iOS, Android, Linux and Windows draw an overlay as a layer in the right place for now. Nothing asks to dismiss it there, focus is not moved or kept inside, and a parent that clips or scrolls cuts it off.

For backend authors: `NativeKind` gains `Modal` and `Popover`, `NativeEvent` gains `Dismiss`, and `NativeProps` gains `overlay`. A backend that returns `true` from the new `NativeBackend::presents_overlays` is told the real kinds and given open overlays' frames in viewport coordinates. Every other backend is given a `View` with a frame relative to its parent. The guest event ABI gains kind 9 (dismiss), and the bridge event codes gain 10.

- **Add `leptoskit_plugin_live_photo` with create/start/stop/status/release and a `LivePhoto` surface bound by session id (`PHLivePhotoView`).** Android and browser remain Unavailable; editing remains later scope. _Owner:_ Ifiok Jr. · _Introduced in:_ [13da9d6](https://github.com/leptoskit/leptoskit/commit/13da9d61f3252c056816f1da31516fd4e5040f9c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `leptoskit_plugin_maps` with create/camera/markers/status/release and a `Map` surface bound by session id (MapKit / Google Maps).** User location and shapes remain later scope. _Owner:_ Ifiok Jr. · _Introduced in:_ [10ddb6f](https://github.com/leptoskit/leptoskit/commit/10ddb6fef86dc107d73054a9e2f2542f6e922da8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### TextArea: a field for several lines of text

_Owner:_ Ifiok Jr. · _Introduced in:_ [ce9d470](https://github.com/leptoskit/leptoskit/commit/ce9d470863cd327cdd87a36a12738c0fd356986c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`TextArea()` is a new component, with its own `NativeKind::TextArea`, for notes, comments and messages. Enter adds a line instead of submitting, long lines wrap, and the field scrolls its own content. It is controlled like `TextInput`: `on_change` receives the proposed text with lines separated by `\n`, and `placeholder`, `read_only`, `max_length`, `capitalize`, `autocorrect` and `autocomplete` apply. It never raises `Submit`.

The web renders a `<textarea>`; macOS an `NSTextView` in an `NSScrollView`; iOS a `UITextView`; Android a multi-line `EditText`; Linux a `gtk::TextView` in a `gtk::ScrolledWindow`; Windows a multi-line `EDIT` control; the terminal a wrapping editor with line-wise arrow keys. The Swift and Kotlin renderers that generated apps use draw it too. GTK and Windows show no placeholder, and HarmonyOS and the watch surfaces do not draw the component.

`aria_multiline(true)` on a `TextInput` or `PasswordInput` now fails validation, because a single-line field that calls itself multi-line misreports itself to assistive technology. Use `TextArea` instead.

- **Typed text-input hints.** `TextInput` now carries the keyboard and text-editing hints that hand-written JavaScript used to provide, so every interface stays in leptoskit's own Wasm tree: `keyboard` (Text, Email, Number, Decimal, Phone, Url, Search), `read_only`, `max_length`, `capitalize` (None, Words, Sentences, Characters), `autocorrect`, and `submit_label` (Done, Go, Next, Search, Send). Each platform maps them to its own controls: the web to `type`, `inputmode`, `readonly`, `maxlength`, `autocapitalize`, `autocorrect`, `spellcheck`, and `enterkeyhint`; iOS to `keyboardType`, `autocapitalizationType`, `autocorrectionType`, `spellCheckingType`, and `returnKeyType`; Android to `inputType`, `imeOptions`, `InputFilter.LengthFilter`, and a cleared key listener for read-only fields; GTK to `set_input_purpose`, `set_editable`, `set_max_length`, and `InputHints`; macOS to `isEditable` and delegate truncation plus the field editor's correction and spell checking; Windows to `EM_SETREADONLY` and `EM_LIMITTEXT`. `read_only` implies `aria-readonly`. The Swift and Kotlin bridge renderers and the terminal backend honour the same props. _Owner:_ Ifiok Jr. · _Introduced in:_ [6d42b06](https://github.com/leptoskit/leptoskit/commit/6d42b068273560b572fa4c7f5f4475b33a03563b) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### The camera is off while the app is out of sight

_Owner:_ Ifiok Jr. · _Introduced in:_ [4d0921b](https://github.com/leptoskit/leptoskit/commit/4d0921b29b073143d13c18226ecee964b02ba06a)

On iOS and Android, an `xr` session on a phone now uses the camera and the sensors only while the app is on screen. Before, an app could open the camera from behind another app, such as behind Settings when the person allowed it there, and kept it open when they switched away. A session is suspended when the app leaves the screen and runs again, with the configuration it was last given, when it comes back. A session started or changed out of sight opens nothing until then, and the call answers with the features it got. A permission dialog over the app, the app switcher, and split screen suspend nothing. Headset sessions are left to their own runtime.

On Android phones without ARCore, a session whose camera another app took closes it, goes on without the picture, and opens it again when it can.

Apps can follow the same signal. `leptoskit::lifecycle::app_state` answers `AppState::Active`, `Inactive`, or `Background`, and `app_state_change(from)` waits for it to be something else, on iOS, Android, and in the browser, where it follows `document.visibilityState`. Other platforms, and apps built before this, answer `Unavailable`.

On Android, `next_frame` no longer resolves while the app is out of sight; the wait lasts until it is back, as it already did on iOS and in a browser.

For hosts, the bridge adds `lk_app_enable_lifecycle` and `lk_guest_set_lifecycle`; `AppContext::lifecycle` gives Rust plugins the app's state. For backends, `leptoskit_xr` adds `Backend::{pause, resume}`, `CameraSource::running`, and `XrRuntime::{with_lifecycle, sync_lifecycle, settled}`, each with a default or beside what was there.

#### 3D scenes over the live camera on iOS and Android

_Owner:_ Ifiok Jr. · _Introduced in:_ [c215d24](https://github.com/leptoskit/leptoskit/commit/c215d24d84051613fef7bf2171094a72208dabce) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A `Scene3d` whose backdrop is `Backdrop::Camera` now draws over the camera while an `xr` session runs on a phone. The generated iOS and Android apps hand the scene the session's newest frame: the camera picture behind the models, turned upright for the screen's rotation and cropped to fill the view, the session's own viewpoint in place of the scene's camera, and the room's measured depth hiding the parts of the scene behind real things. Start the session with `Features::CAMERA_IMAGE` (and `Features::DEPTH` for occlusion). Without a session the scene draws as before, transparent behind its models.

Android phones without ARCore, such as the Solana Seeker, now show the back camera in `Orientation` sessions too, through Camera2, with the rotation sensor turning the view and the camera's own field of view keeping the scene to the picture's scale. Such a session leaves the picture out, rather than failing, until the user allows the camera, unless it requires `CAMERA_IMAGE`.

On Android a `Scene3d` showing the camera moves below the window's own views, so the interface laid over it stays visible.

For hosts that draw scenes themselves, `leptoskit_3d::host::Hub::set_camera_feed` takes the picture a camera backdrop draws over, `View::set_rotation` the interface's rotation, and the bridge adds `lk_scene3d_view_set_rotation` and `lk_scene3d_view_shows_camera`. `leptoskit_xr`'s new `scene3d` feature makes the plugin's sessions that feed, and `leptoskit build` turns it on, with any other async plugin's `scene3d` feature, when the app shows 3D scenes. `leptoskit_xr::host::install_depth_estimator` (or `XrRuntime::set_depth_estimator`) takes a `DepthEstimator`, which turns small CPU copies of the camera picture (`CameraFrame`, with the camera's `Intrinsics`) into depth for phones that measure none.

#### Immersive sessions from Meta Quest panel apps

_Owner:_ Ifiok Jr. · _Introduced in:_ [e897f31](https://github.com/leptoskit/leptoskit/commit/e897f31c27dbc9cb0c39378f56f705e9ef8e83f8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A Quest app now draws its 3D scene into the headset. Start an `ImmersiveVr` or `ImmersiveAr` session and choose the scene with the new `Session::present(Some(scene_id))`: each eye sees the scene from the player's eye, over passthrough in `ImmersiveAr`. An app built with `[native.quest] immersive = false`, a 2D panel, opens an immersive activity over the panel for the session and comes back to the panel in Horizon Home when the session ends, while its code keeps running and receiving frames.

`leptoskit build --platform quest` declares that activity in every Quest app, marks a panel app's launcher with Horizon OS's 2D category and targets Horizon OS v69, and turns on `leptoskit_xr`'s new `quest` feature (or any async plugin's `quest` feature). For hosts that draw scenes themselves, `leptoskit_3d::host::Hub::draw_scene` draws a scene on another device, such as a headset's, and `Hub::forget_device` moves scenes off it again.

None of this has run on a headset yet.

### Fixes

- **An unknown or custom widget is an empty container on Android, in both the backend and the generated app.** It used to stop the host, which closed the app. GTK already drew one as an empty view. _Owner:_ Ifiok Jr. · _Introduced in:_ [a7b4d40](https://github.com/leptoskit/leptoskit/commit/a7b4d400154fef9c3dcc13e434766a66240c90b2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **A drawing-scaled vector stroke follows the layout frame, not the view after it has been snapped out to whole pixels.** At 420 dpi a 10dp edge becomes 27px, and the stroke was a little wider than the layout asked for. `parse_and_launch` no longer opens an `intent:` URI that has no scheme. API 35's Settings activity is browsable, so an action-only Settings URI used to start it. The activity it does open still has to declare `CATEGORY_BROWSABLE` on the filter that matched. _Owner:_ Ifiok Jr. · _Introduced in:_ [8128505](https://github.com/leptoskit/leptoskit/commit/81285051e628dada5bf9819978e4d608c53b1fb5) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Respect fractional Android text width constraints.** Android text measurements now stay within the requested logical width after pixel rounding. This fixes labels reporting a width larger than their layout constraint by part of a physical pixel. _Owner:_ Ifiok Jr. · _Introduced in:_ [d9a66d1](https://github.com/leptoskit/leptoskit/commit/d9a66d1e73141c14be24d3e57bcd4f1cf600bdca) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Composite Android 3D scenes with the interface.** Android `Scene3d` views draw into transparent `TextureView` surfaces in the normal view hierarchy. Page backgrounds no longer cover the models, and controls remain above the scene and its camera picture. Changing between the camera and a transparent backdrop no longer removes and recreates the view's GPU surface. Rust releases the native window before Android releases its surface texture. _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Keep Android builds warning-free: omit the unused stderr fallback on Logcat, simplify pointer decisions, and account for Clippy's Android TLS false positive while retaining const initialization.** _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Android text wraps to the lines it needs

_Owner:_ Ifiok Jr. · _Introduced in:_ [978e9c5](https://github.com/leptoskit/leptoskit/commit/978e9c59a606318d3ac2e9fe3f203b46cd417d91) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Android measured any plain one-paragraph text with `BoringLayout`, which always lays out exactly one line, even when the text was wider than its box. Layout then gave a paragraph one line's height, and the `TextView` drew only its first line: every paragraph of Reapers on a Solana Seeker was clipped. Text now takes `BoringLayout` only when it fits, and wraps through `StaticLayout` otherwise, as `TextView` does. The narrowest box a text can take is its widest word, with one word to a line.

Text views now also break lines with the measurer's strategy (simple, no hyphenation) instead of Android's balanced default, so a view never needs a line more than its frame was measured to.

- **Expose the Apple development-session callback from the shared bridge so the development-client plugin can compile independently of the app host.** _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Generated Apple apps follow light and dark.** The generated macOS and iOS apps now tell your screens when the system switches between light and dark, so `dark:` classes update without a resize. A screen that first lays out while the system is dark also starts dark; before, it stayed light until its window changed size, which a menu-bar app or a fixed-size window never does. _Owner:_ Ifiok Jr. · _Introduced in:_ [d16db79](https://github.com/leptoskit/leptoskit/commit/d16db794e0f05db8079965a183badd4ed3ba3644) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Apple plugin and JNI builds on current toolchains

_Owner:_ Ifiok Jr. · _Introduced in:_ [fdf5868](https://github.com/leptoskit/leptoskit/commit/fdf586892a1411704c419bfd5069014d4ce5aaa2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The Apple plugin packages now build and test against the current Xcode SDK. Wire readers no longer declare a `bytes` method that shadows their storage, wire-case helpers have distinct names, calendar validation is shared, EventKit events with no identifier fail honestly, camera photo delegates are retained behind a lock, Security keys use the CF bridge, print uses the current AppKit HTML and PDF APIs, and ActivityKit code is iOS-only. Delegate conformances are main-actor isolated, and the tests import internal wire types with `@testable` and supply a real presentation owner.

The JNI smoke test now finds the JDK through `JAVA_HOME`, invokes the macOS SDK compiler through `xcrun`, and stubs the 3D, timer, and DevTools entry points that the application bridge links.

- **A `Vector` commits after it paints.** An Apple `Vector` now commits its implicit-animation transaction after its shape layers are updated, rather than from inside the state mutation. Committing can flush a pending layout, which asks the view to paint again; that second paint used to overlap the first paint's exclusive access to the shape layers and trap with "Simultaneous accesses to …, but modification requires exclusive access" on iOS. The layers, their geometry cache, paint order, accessibility, and macOS drawing are unchanged. _Owner:_ Ifiok Jr. · _Introduced in:_ [8382c91](https://github.com/leptoskit/leptoskit/commit/8382c91aa1546dfe2344f16206048e14f774ae5c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### File-route navigators, deep links, and system Back

_Owner:_ Ifiok Jr. · _Introduced in:_ [bbc358b](https://github.com/leptoskit/leptoskit/commit/bbc358babf47a0c482e74527c7011408f620dfe8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Layouts can export `navigator()` returning a typed `Stack`, `Tabs`, or `Drawer`. Folder groups like `(tabs)/` stay URL-less; the navigator return value chooses the chrome. Tab and drawer roots are `impl Into<Route>`, not string names. Stacks can present matched routes as a sheet or modal above the previous screen, and optionally offer an edge hit target for Back.

`Navigation::open_url` / `open_url_with` turn incoming URLs into typed routes (custom schemes and `http(s)`). `apply_activations` drains a host deep-link queue into the router. `bind_system_back` and `leptoskit_system_back` let Android system Back pop router history when the host offers it. Generated Android activities call into that path before finishing.

[`examples/file_routes`](https://github.com/leptoskit/leptoskit/tree/main/examples/file_routes) shows Stack + Tabs + Drawer, deep links, and Back. True UIKit interactive-pop and AppKit history swipe still need host presentation; the guide names those gaps.

- **Fix wearable wire codecs, watch plugins, and host builds.** Fixes cross-platform wire mismatches in Health (`ABSENT_LENGTH`, `ANDROID_TYPES` / `HARMONY_TYPES` bitmask preserving `HRV_RMSSD`, and exercise `Activity` codes 8..14), HarmonyOS Pedometer (`bounded_reply` 36-byte framing) and Battery charge state mapping, and BLE 16-bit/128-bit UUID normalization. Fixes Apple/Android runtime bugs across `ble`, `watch-sync`, `wearable`, and watchOS `haptics`, adds `Reading::Ecg` for `SensorMask::ECG`, fixes `RotaryState` wrap-around detent math, adds watchOS 10 support to `LeptosKitBridge` and wearable SwiftPM manifests, enables native plugin resolution and unified output paths for `wearos`, `watchos`, and `harmonyos` in `leptoskit_cli`, and adds the wearable crates to CI unit tests. _Owner:_ Ifiok Jr. · _Introduced in:_ [21a5f55](https://github.com/leptoskit/leptoskit/commit/21a5f55fea25e9c1f043da51aae77bcc6296aeb3) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Deliver primary-pointer drags, taps and cancellations from Android, iOS and macOS scene views through `Scene::next_pointer`.** Movement uses layout units and a bounded queue coalesces drags independently of model-loading events. _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Compact layouts, fast Yoga, streaming diff & O(log N) hit

_Owner:_ Ifiok Jr. · _Introduced in:_ [3677b62](https://github.com/leptoskit/leptoskit/commit/3677b6245db20cc2387b3f547855364c319db735) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Box cold `Style.grid`, `Element.gesture`, and `Element.bindings` fields, pack `Tailwind` into a single `Option<Arc<TailwindInner>>`, gate DevTools-only `#[track_caller]` behind `devtools`, and fuse `Element::validate()` into a single pass.
- Optimize `leptoskit_yoga` with contiguous flex-line ranges, empty/measured leaf fast paths, direct in-flow child iteration, inline `LayoutCache`, and `subtree_pass` dirty pruning.
- Stream `NativeSurface` reconciliation directly without cloning a resolved intermediate tree, prune clean subtrees in `collect_frames`/`place`, binary-search monotonic hit-test siblings in O(log N), switch `Flattener` to a dense zero-clone arena, and encode FFI mutation props by reference without cloning `NativeProps`.

#### Plugin options the app would crash on stop the build instead

_Owner:_ Ifiok Jr. · _Introduced in:_ [da4763e](https://github.com/leptoskit/leptoskit/commit/da4763e983262b2144684984245a2bf27b5a61f5) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

An Android app whose `leptoskit.toml` had an empty `[native.plugin-options.websocket]` built, installed, and then stopped at launch with `NativeApplicationInitializationFailure: register plugin: InvalidArgument`. The WebSocket plugin can't start without `origins`, the build only checked that the table was there, and the error didn't say which plugin had failed.

`leptoskit build` now stops with the plugin and the option it needs:

```
plugin `websocket` needs `origins` in [native.plugin-options.websocket]: without it, the app stops at launch when the plugin starts
```

An async plugin lists the options its factory can't start without in its runtime metadata, and an empty string, list, or table counts as left out:

```toml
[package.metadata.leptoskit.runtime]
name = "websocket"
rust-factory = "from_config"
rust-async = true
required-options = ["origins"]
```

`http` and `websocket` require `origins`, `shell` requires `commands`, and `xr` requires nothing. Each crate's tests hold its factory to its list.

When a plugin still fails to start, the error names it: ``register plugin `websocket`: InvalidArgument``. Generated registrants install every plugin through the new `App::register`, and a host directory that can't be used is reported as `app context: …` rather than as a plugin's failure.

The `shell` plugin is now left out of iOS, Android, and HarmonyOS builds, where it can't start processes and its factory always failed, which also stopped the app at launch.

#### Native scenes load models on the first launch

_Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Android, iOS and macOS install the scene asset reader before starting the guest. Models queued before the first native scene view exists now load from the app bundle on a cold launch.

Generated Axum route lists also return their owned paths directly, keeping generated apps free of redundant conversion warnings.

#### Handed-back calls reach the Rust plugin that serves them

_Owner:_ Ifiok Jr. · _Introduced in:_ [5445246](https://github.com/leptoskit/leptoskit/commit/54452466966f79486f975a84eb139e11a5b0e8ae) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

An `AppService` such as Solana Kit's wallet service drains the bridge itself and hands back every call it does not own. Those calls skipped the interpreter's timer and went to the platform, which has no timer plugin: on Android every guest `sleep` failed as `Unavailable` in any app with such a service, so nothing that waited on a timer ever ran. A handed-back call now passes the interpreter first, as a queued one always did.

`WasmHost::serve` and `WasmHost::served_plugins` name what the interpreter answers itself, and `App::rust_plugins` lists every plugin answered in Rust: the timer, the frame clock, inline, worker and async plugins. Tests on the guest thread's own step find every registered plugin by id and fail when a call for a Rust plugin reaches the platform's router, so a Rust plugin added later is held to the same rule.

#### A stopped Android app says why, readably

_Owner:_ Ifiok Jr. · _Introduced in:_ [068178d](https://github.com/leptoskit/leptoskit/commit/068178ddea3abda61c2b0733410dccdd704efa47) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

When an Android app's guest stopped, leptoskit replaced it with a plain `TextView` holding the error. That view took the theme's text color, which in a light system theme is dark, so on an app with a dark background the message was nearly invisible: Reapers looked like a black screen on a Solana Seeker. An app whose plugins failed to start didn't get even that: its activity closed at launch.

Both now show `NativeFailureView`: white text on near-black (17:1), centred and selectable, covering the whole app, the same in either theme. An app that cannot start shows it instead of closing.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_bridge_ffi: the native half of the app host

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_bridge_ffi` is the C ABI, plus the Swift, Kotlin, and C++ code, that lets a native app shell host a leptoskit Wasm guest: it runs the guest, forwards its plugin calls, and draws its tree with the platform's own views.

The macOS, iOS, and Android apps `leptoskit new` generates link it, and HarmonyOS links its experimental N-API layer; app authors never add it themselves. Its Swift and Kotlin renderers draw ten components so far, including password fields, and stop on any other with an "unsupported widget" error. The generated Linux and Windows apps use the GTK and Win32 backend crates instead.

### Features

#### Try native plugins written only in Rust

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #506](https://github.com/leptoskit/leptoskit/pull/506)

Set `native.experimental-rust-plugins = true` in `leptoskit.toml` to use the experimental pure-Rust `clipboard` and `haptics` plugins on iOS, macOS, and Android in place of their Swift and Kotlin versions. Without the setting, builds keep the Swift and Kotlin versions.

A plugin of your own can do the same in its `[package.metadata.leptoskit.runtime]` tables. With `rust-context = true`, its factory receives a `leptoskit_bridge::AppContext`, whose `platform()` lends the host's native handles: the `JavaVM` and app `Context` on Android, and the on-screen view controller on iOS and macOS. With `rust-main-thread = true`, its calls run on the platform's UI thread, which UIKit, AppKit, and most Android UI APIs require (`App::install_main` installs such a plugin by hand). Mark a platform's registration `experimental = true` to use it only when the setting is on.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
