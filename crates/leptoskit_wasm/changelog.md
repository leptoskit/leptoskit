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

#### Add enforced native/desktop host verification, containerized reproducible Wasm guest builds, and out-of-page browser extension verification:

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1801](https://github.com/leptoskit/leptoskit/pull/1801)

- Explicit fail-closed `GuestVerificationMachine`, immutable `HostVerificationStatus`, `AllowedPluginsPolicy`, and `wasm32`-compatible `BrowserVerifier` in `leptoskit_codepush::verify`.
- Host-owned `PluginPolicy` allowlist enforced inside `leptoskit_wasm` (`resolve` and `submit`) and automatically preserved across `WasmHost::replace_guest` code-push updates.
- Verified desktop code push unlocked in `leptoskit_cli` (`rust_desktop`) when `[codepush.provenance]` is valid, emitting host-owned provenance pins and `PluginPolicy` enforcement into generated `registrant.rs`, plus host-owned GTK4 verification chrome in `leptoskit_gtk::verification`.
- Containerized offline double-build Wasm guest builder `lk verify guest-build` for reproducible `wasm32-unknown-unknown` bundles.
- Out-of-page verification badge and report helper in `leptoskit_extension::verify`.

### Fixes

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

#### Add DirectHost direct-native runtime and iOS AOT support

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1486](https://github.com/leptoskit/leptoskit/pull/1486)

- Add `leptoskit_native::DirectHost` (re-exported from `leptoskit::native` and `leptoskit::prelude`) to render portable Rust views directly onto `NativeSurface` without linking `wasmi`, `wasmtime`, or the Wasm wire ABI. Supports reactive signals, bindings, `For`/`Show` regions, `remember` screen state, `direct::viewport()`/`direct::unchanged()`, and `Element::memo` subtree skipping.
- Skip Wasm guest compilation and `app.wasm`/`app.cwasm` bundling in `leptoskit native build` for Linux, Windows, and TUI desktop runners that mount through `DirectHost`.
- Export `leptoskit::wasm` when `leptoskit/compiled-only` is enabled, and configure Wasmtime explicit bounds checks (`signals_based_traps(false)`, zero guard reservation) for `aarch64-apple-ios` and `aarch64-apple-ios-sim` via `leptoskit_wasm::precompile_ios`.
- Add the `screen-direct.*` native benchmark suite to `leptoskit_bench` to compare direct-native execution alongside `wasmi` and `wasmtime` across all native targets (including iOS).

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

#### Tooltips, hover styles and right-clicks in desktop windows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1533](https://github.com/leptoskit/leptoskit/pull/1533)

- `Element::tooltip("Rename")` shows the platform's own tooltip: `title` in a browser, and the system tooltip in macOS, Windows, and Linux windows.
- `hover:` classes now apply in macOS, Windows, and Linux windows, as they do on the web. The window restyles the element itself, so moving the pointer never runs the app. `NativeSurface::hover` and `NativeSurface::hovered` do the same for a custom host.
- `Element::on_hover` and `Element::on_context_menu` report from macOS, Windows, and Linux windows, which ignored them before. On Windows the menu key reports as well, and on a Mac so does a Control-click.
- `DirectHost` now applies `active:` and `hover:` classes too, and `WidgetTester` has `hover` and `leave`.
- Only elements that use one of these are tracked (`RareProps::tracks_hover`, `tracks_context_menu`, and `tooltip`), and phones and watches are never sent them.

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

- **Generated apps know how far a page is scrolled.** In a generated app, layout took every scroll view to be at its start. A `Menu`, a `ComboBox` list or a `Tooltip` on a scrolled page opened too low on Android, `reveal` could scroll a page that already showed the element, and a sideways scroll view in a right-to-left app reported its offset from the wrong end. `NativeSurface::note_scroll` now takes what the platform reports. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1624](https://github.com/leptoskit/leptoskit/pull/1624)

#### Keyboard shortcuts and `on_key` on Linux and Windows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1592](https://github.com/leptoskit/leptoskit/pull/1592)

Linux and Windows apps now hear the keyboard. `on_key` gets each key press before the focused control acts on it, and `use_shortcut` runs wherever focus is, as on the web. The arrow keys work in `Tabs`, `RadioGroup` and `Menu`, and the arrow keys, Enter and Escape work in a `ComboBox` on Linux.

Shortcuts also run in terminal apps, where `Shortcut::primary` means Ctrl on every computer, and `F1` to `F12` reach `on_key` there.

A new app has this from the start. An app made with an earlier version keeps its own `linux/src/main.rs` and `windows/src/main.rs`: compare them with a newly generated app and add the `set_key_listener` call. An app that hosts `GtkBackend` or `WindowsBackend` itself does the same:

```rust
backend.set_key_listener(move |node, key| {
	surface.dispatch_event(node, &NativeEvent::Key(key.clone()))
});
```

On Linux, a menu that was opened a second time closed again at once. It now stays open.

A recorded trace no longer shows the letters a person typed when it is set to hide text.

#### Leave room for scroll bars on a Mac with a mouse

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1713](https://github.com/leptoskit/leptoskit/pull/1713)

With a mouse, or with "Show scroll bars: Always" in System Settings, macOS puts a bar beside the content instead of over it. A page was laid out as if the bar weren't there, so it covered the right edge, and a second bar came up below for what was hidden. Generated Mac apps also showed empty bars around everything that could scroll.

The layout now leaves the bar's width free while there is more content than fits, as a browser does. A generated app follows the setting while it runs, such as when a mouse is plugged in. A bar without anything to scroll is hidden.

`HeadlessBackend::set_scroll_bar_width`, `NativeSurface::scroll_bars_changed` and `lk_app_set_scroll_bar_width` are new, for hosts that draw the widgets themselves.

#### Scroll an open popover with its anchor

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1698](https://github.com/leptoskit/leptoskit/pull/1698)

On Linux, on Windows and in the terminal an open `Popover` or `Tooltip` stayed where it was when the page behind it scrolled, so a menu ended up beside something else. It now moves with the element it hangs from, as it already did on macOS, iOS and Android.

A backend whose platform doesn't move popovers itself says so with `NativeBackend::popovers_stay_put`, and a host that owns a `NativeSurface` calls `NativeSurface::follow_scroll` after a scroll. Apps don't need to change anything.

#### Keep busy screens running

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1577](https://github.com/leptoskit/leptoskit/pull/1577)

An app no longer stops with "render work limit exceeded; reload the guest" when one action changes many parts of a screen, such as a dashboard whose lists and conditions all follow the same data. The screen is now updated once per action, however many parts of it changed, and reordering a long list no longer counts every row again for each row that moves.

A guest that calls `commit` several times in one entry shows the tree as the last of them left it.

#### Optional wasmi host feature, cached wasm-opt, fast imports

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1482](https://github.com/leptoskit/leptoskit/pull/1482)

- Make `wasmi` optional behind the default `interpreted` feature on `leptoskit_wasm` and add `compiled-only` features on `leptoskit` and `leptoskit_bridge_ffi` so precompiled Wasmtime AOT hosts without OTA Wasm fallback can omit `wasmi` (~647 KB / 30% smaller stripped host shared library).
- Cut `leptoskit_wasm` `node_insert` hot-path map lookups from 11 to 4, avoid allocating in `budget::commit_bytes` when no node sets `id` or `aria`, and cache the host `wasmtime::Engine` in a `OnceLock` across precompiled guest loads.
- Add content-addressed caching (`optimize_guest_cached`) for native guest `wasm-opt` runs under `<target_dir>/leptoskit/cache/guest-opt/`.

- **`wasmtime` is 51.0.2.** `wasmtime` moves from 51.0.1 to 51.0.2, and the 26 crates it ships and compiles with move with it (`cranelift-*`, `pulley-*`, `winch-codegen` and the `wasmtime-*` crates). Wasmtime's runtime runs a native app's guest when the app was compiled ahead of time, and the `leptoskit` CLI's build tools use its compiler. 51.0.1 has three published security advisories: a nested Wasm entry on an async fiber gets a fresh stack limit and lets a guest abort the host (RUSTSEC-2026-0691), Winch's `table.copy`, `table.fill` and `table.init` desynchronise the native stack pointer and can let a guest corrupt host memory (RUSTSEC-2026-0692), and GC on another thread misses Wasm stack roots and corrupts the GC heap, panicking the host (RUSTSEC-2026-0693). 51.0.2 fixes each of them. The patch release changes Wasmtime's internals, not the features leptoskit enables, so nothing in leptoskit's own API changed. Whether any of the advisories was reachable through the way leptoskit uses Wasmtime was not assessed; the update is made because the CLI ships it to users. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1491](https://github.com/leptoskit/leptoskit/pull/1491)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Features

#### Opt-in host features and wasm32 parking_lot removal

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1465](https://github.com/leptoskit/leptoskit/pull/1465)

- **`leptoskit_bridge_ffi`**: Split the `app` feature into `app-core` plus opt-in `updates`, `codepush-http`, `dev-reload`, `rive`, `detailed-errors`, and `wat` features. Existing callers enabling `features = ["app"]` keep identical behavior, while slim native hosts can enable `app-core` (and combine it with `async-host` or `compiled`) without pulling in `leptoskit_codepush`, `ureq`/`rustls`, the native C++ Rive runtime, `wasmi/wat`, or `serde_path_to_error`. Disabled `lk_updates_*`, `lk_bundle_entry`, and `lk_dev_*` C ABI functions still export stubs returning clear diagnostics so Swift and Kotlin hosts link unchanged.
- **`leptoskit_wasm`**: Gate `serde_path_to_error` (`detailed-errors`) and `wasmi/wat` (`wat`) behind default features so callers using `default-features = false` can omit both in release hosts that only load binary `.wasm` guests.
- **`leptoskit_reactive` and `leptoskit_web`**: Scope `parking_lot` to non-single-threaded-`wasm32` targets and use a lightweight `std::sync::Mutex` wrapper on single-threaded `wasm32`, removing `parking_lot` and its transitive crates from single-threaded Wasm guest and browser builds.

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Run a guest compiled when the app is built, on Wasmtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1167](https://github.com/leptoskit/leptoskit/pull/1167)

With the new `compiled` feature, `WasmHost::from_precompiled` runs a guest that `precompile` (the `precompile` feature, for build tools) compiled to machine code for the app's target, on Wasmtime's runtime instead of the wasmi interpreter. It links the same imports and keeps the same resource limits and fuel metering; `WasmHost::engine` says which engine runs a host. In the native benchmark's screen, a compiled guest costs 41–52% fewer host instructions than an interpreted one for scrolling, ticking, and creating cards, and 70% fewer for first showing the feed.

The interpreter stays the default, and the only engine where executable memory is forbidden (iOS) and for guests fetched by code push. Wasmtime refuses a precompiled guest built by another version, with other settings, or for CPU features the device lacks, with `WasmError::Compile`; load the guest's wasm with `WasmHost::new` then. On Android, compiled guests check memory bounds explicitly rather than with fault handlers. The compiled engine carries no garbage collector, so it refuses modules that use `externref`, and it charges a memory or table growth one unit of fuel whatever its size; the resource limits bound growth on both engines. With `precompile`, `LEPTOSKIT_WASM_ENGINE=compiled` runs every host on the compiled engine, so a test suite can cover both.

#### Cross-platform pointer, layout, gesture, and boundary APIs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1371](https://github.com/leptoskit/leptoskit/pull/1371)

`Element` gains unified `on_pointer`, `on_hover`, `on_wheel`, `on_context_menu`, and `on_layout` listeners across web and native platforms, with bubbling for pointer/wheel/context-menu events and target-only delivery for hover and layout notifications.

`Gesture` trees now serialize across the Wasm guest boundary via `GestureSpec` with bounded nesting depth and node counts so the host gesture arena drives guest gesture callbacks deterministically without requiring closures in Wasm host code. `WasmHost::pointer` and `WasmHost::advance_gestures` feed the arena and forward recognized callbacks to the guest, and `on_layout` notifications flow back to guests with bounded recursion depth.

`leptoskit_native` and `leptoskit::prelude` add fallible `Result`-based `ErrorBoundary` and `Suspense` builders that recover reactively on both web (`wasm32` with `panic = "abort"`) and native surfaces. The generated macOS, iOS, and Android native renderers now forward keyboard events through the bridge FFI (`kind = 11`) with normalized W3C key names and modifiers, and the bridge FFI event decoder supports append-only kinds `11..=16` (`Key`, `Pointer`, `Hover`, `Wheel`, `ContextMenu`, `Layout`).

- **Run release desktop apps as machine code.** `leptoskit build --release` for Windows, Linux, and the terminal compiles the app's guest to machine code for the build machine, `assets/app.cwasm` beside `app.wasm`, with the new `leptoskit_wasm::package`, which heads the code with a fingerprint of the wasm it came from, and builds the runner with the facade's new `compiled` feature. New runners load it through `runtime::host`, which calls the new `WasmHost::packaged`: it runs the machine code when this build can and the fingerprint matches the wasm, and otherwise logs why and interprets the wasm, as on a machine whose CPU lacks what the code was compiled for or after code push replaced the guest. Debug builds, and builds of runners that don't call `WasmHost::packaged`, package no machine code and leave the compiled engine out, so an older runner keeps building as it did. A guest the compiler refuses is packaged without machine code, with a warning. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1169](https://github.com/leptoskit/leptoskit/pull/1169)

#### Deterministic trace recording and replay for Wasm guests

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1374](https://github.com/leptoskit/leptoskit/pull/1374)

Add the core record-and-replay foundation for native Wasm guests:

- **`leptoskit_trace`**: new platform-free crate defining the portable `.lktrace` trace format (header, sequence-numbered input tape with millisecond offsets, commit and plugin-request observations, and session outcome), compressed JSON codec (`LKTRACE1` magic + format version + gzip via `flate2`), replay outcome and tree snapshot types (`Reproduced`, `Diverged`, `NotReproduced`), and shape-preserving / fixed-length secure text redaction (`Redaction` policy defaulting to recording everything).
- **`leptoskit_native` (`guest` feature)**: installs a panic hook that writes the panic message and source location into a fixed static buffer without heap allocation and exports it through the optional `leptoskit_panic_info() -> i64` ABI function. No new host import is required, so older hosts continue to load newer guests.
- **`leptoskit_wasm`**: adds opt-in recording (`WasmHost::start_recording` / `take_trace`, off by default at one branch and zero allocations) capturing every host-to-guest boundary input and observation up to an 8 MiB default cap, reads `leptoskit_panic_info` after traps, and adds `leptoskit_wasm::replay` for exact headless replay with guest SHA-256 verification, observation divergence detection, and `--until <step>` element tree inspection.

#### Send a native guest's styles packed when its host reads them

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)

A native host now offers a guest the wire formats it reads through a new optional export, `leptoskit_wire_features(i64)`, which the host calls on load before any other entry point and the `guest` feature of `leptoskit_native` provides. Once offered `wire::WIRE_PACKED_STYLE`, a guest sends each element's style as `Style::write_packed` bytes rather than in the JSON tail. A bundle delivered by code push to a host that predates the export still sends JSON, and a host still reads guests that send JSON.

In the native benchmark's screen guest this cuts host CPU instructions by 10% for a scroll jump to unrelated offsets, 5% for mounting the feed, 4% for a flung scroll step, and 1% for a dragged one. A ticker frame and the card scenarios, whose elements carry classes rather than styles, cost about 1% more.

### Fixes

- **Run release Android apps as machine code.** `leptoskit native build android --release` (and the other Android targets: `android-x86_64`, Wear OS and Quest) compiles the guest to machine code for the phone, `.leptoskit/<host>/app.cwasm`, with `leptoskit_wasm::package`, and the generated registrant embeds it and creates the app through the new `leptoskit_bridge_ffi::app::create_packaged_with_context`. The host builds with the bridge's new `compiled` feature, which runs that machine code on Wasmtime's runtime. A guest code push delivered after the store build doesn't match the package's fingerprint, so the app interprets it, as it does every guest in a debug build or with a bridge that lacks the feature. `App::packaged` loads a guest the same way from Rust, and app creation logs whether the guest runs as machine code. `WasmHost::packaged` now logs a package from another guest at info rather than as a warning, since code push makes it routine. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1172](https://github.com/leptoskit/leptoskit/pull/1172)
- **Generational NodeId recycling for native surfaces.** Long-running native apps that replace views or scroll dynamic lists now recycle torn-down `leptoskit_yoga` and `NativeSurface` arena slots with incremented generations instead of leaking shadow slots until `MAX_RENDER_ALLOCATED_NODES` traps the guest. Stale `NodeId` handles are rejected by generation checks across layout, surface inspection, and event dispatch while keeping dense integer wire serialization unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1362](https://github.com/leptoskit/leptoskit/pull/1362)
- **A native app starts its guest a third faster.** Loading a native guest checked every function in the module before the app could start, and most of them never run in the first frames. At launch the host now checks each function when it is first called. In the native screen benchmark, loading the guest takes 79% fewer host CPU instructions and loading it and drawing the first frame 35% fewer. A function body that is not valid Wasm now traps when it is called instead of failing the load. Replacing a running guest, as `leptoskit dev` does on every reload, still checks every function first, so a broken replacement is refused and the running guest keeps working. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1154](https://github.com/leptoskit/leptoskit/pull/1154)
- **A changed child list keeps the rows that did not change.** When a wasm guest changes a node's children, the native host now sends each committed child that did not change, with nothing changed below it, as a kept stand-in instead of rebuilding it. In the native benchmark's 10,000-item feed a dragged scroll step costs 25% fewer host CPU instructions and a flung one 35% fewer. A jump to an unrelated offset, where every row is new, costs 0.7% more, and the other scenarios are within 0.3%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Patch elements in place instead of copying them.** An incremental commit copied each patched element, about 1 KB, roughly thirteen times on its way into the committed tree: into a sorted list, out of it, around placeholders, and again for each `Result` and list it passed through. The surface now sorts its patches by index and swaps each element into place, the wasm host builds each changed region's element inside the patch the surface reads, and checking a single node no longer allocates. In the native benchmark's screen guest, a jump to an unrelated scroll offset and a ticker frame each cost 4.8% fewer host CPU instructions, and the other scenarios cost up to 1% fewer. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Plan patches without climbing to the root for each node.** Before patching a committed tree, the host checks that each changed node still hangs from the root and that no node above it was rebuilt. It used to climb from every changed node to the root, twice; now one climb answers both, and every node it passes keeps the answer for the rest of the plan, so a changed row's siblings and cousins stop at the first ancestor already climbed. A jump through the native benchmark's feed, which patches every row it shows again, costs 1.1% fewer host instructions on the compiled engine and 0.6% fewer interpreted. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1183](https://github.com/leptoskit/leptoskit/pull/1183)

#### Inspect and replay traces from `lk debug` and `lk mcp`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1395](https://github.com/leptoskit/leptoskit/pull/1395)

Add offline trace inspection and deterministic replay to `leptoskit debug` and `leptoskit mcp`:

- **`trace_store`** (`.leptoskit/traces/<id>.lktrace` and content-addressed `.leptoskit/traces/guests/<sha256>.wasm`): lists traces newest first, loads by id or file path, saves traces with optional guest binaries, and verifies guest SHA-256 digests against the store or `--guest <path>`.
- **`lk debug` subcommands**: `lk debug traces [--json]`, `lk debug trace show <trace> [--json] [--inputs N]` (outcome, header metadata, observation counts, and plain-word input descriptions with resolved node targets when the guest is cached), and `lk debug replay <trace> [--until <step>] [--guest <path>] [--depth N] [--json]`.
- **`lk mcp` trace tools**: `trace_list`, `trace_show`, `trace_replay`, and `trace_inspect` with bounded context outputs.
- **Additive replay helpers**: `TreeNode` in `leptoskit_trace` carries optional `label`, `source`, and `component` metadata populated by `leptoskit_wasm::replay`, alongside `replay_with_snapshots` and `EventKind::from_code` / `EventKind::name`.
- **Docs and skill**: adds the trace replay guide and the "Debug a crash from a trace" workflow in `skills/leptoskit/SKILL.md`.

- **The host rebuilds a changed subtree with fewer moves.** When the guest changes a subtree, the host assembles its elements before patching the screen. It built every element first and then assembled them, moving each 1,000-byte element through two growing lists. It now builds each element when it reaches the node and hands it to its parent once its own children are in. A drag scroll step of the native benchmark's feed takes 1.6% fewer host instructions, and so does creating 1,000 cards. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1135](https://github.com/leptoskit/leptoskit/pull/1135)
- **Build patched elements in place and reuse patch lists.** The host now fills each element it builds from the guest's tree where it will stay, in the patch list or under its parent, rather than building it and moving it there several times, and keeps its patch lists from one frame to the next. On the native benchmark's screen every scenario costs about 3% fewer host instructions on the compiled engine and 1.5% to 2% fewer interpreted: jumping through the feed 2.9% (1.5% interpreted), dragging 2.7% (1.4%), flinging 2.7% (1.6%), a ticker frame 2.9% (1.5%), and creating 1,000 cards 3.0% (2.0%). _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1184](https://github.com/leptoskit/leptoskit/pull/1184)
- **Decode a node's props in place.** `node_set_props` now decodes each node into a spare node the host keeps and swaps it into the tree, rather than decoding a new node and moving it into place about five times. On the native benchmark's screen this costs about 1% fewer host instructions on the compiled engine for jumping through the feed, dragging, and creating 1,000 cards, and up to 0.6% fewer interpreted. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1186](https://github.com/leptoskit/leptoskit/pull/1186)
- **Leave a child the guest inserts where it already is.** When a parent's children change, the guest lists every child again, and in a scrolled list most rows keep their place. The host now leaves a child that is already at the index it is inserted at, rather than detaching and reinserting it. The render budget charges the same. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1166](https://github.com/leptoskit/leptoskit/pull/1166)
- **`wasmtime` is 51.0.1.** `wasmtime` moves from 51.0.0 to 51.0.1, and the 26 crates it ships and compiles with move with it (`cranelift-*`, `pulley-*`, `winch-codegen` and the `wasmtime-*` crates). Wasmtime's runtime runs a native app's guest when the app was compiled ahead of time, and the `leptoskit` CLI's build tools use its compiler. 51.0.0 has 13 published security advisories, ranging from a guest crashing its host to a guest using far more time than its fuel allows, and 51.0.1 fixes each of them. The patch release changes Wasmtime's internals, not the features leptoskit enables, so nothing in leptoskit's own API changed. Whether any of the advisories was reachable through the way leptoskit uses Wasmtime was not assessed; the update is made because the CLI ships it to users. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1353](https://github.com/leptoskit/leptoskit/pull/1353)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Android Back goes back a route

_Owner:_ Ifiok Jr. · _Introduced in:_ [a93214e](https://github.com/leptoskit/leptoskit/commit/a93214edc8e5f6c7999c628285093f15cf188639) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The Back gesture and Back button in an Android app now go back one route through the file router, and leave the app only from the first route. Before, Back always left the app: Android 16 delivers Back to an app that targets it only through an `OnBackInvokedCallback`, which the generated activity never registered, and on every Android version the host's question to the router went nowhere.

- `leptoskit_wasm`: `WasmHost::system_back` offers Back to the guest's optional `leptoskit_system_back` export, then flushes and commits what changed. A guest without the export answers `EventOutcome::Unhandled`, and the platform leaves.
- `leptoskit_bridge_ffi`: `lk_guest_system_back` offers Back on the guest thread, and `lk_guest_take_system_back` takes the answers in order. `LeptosKitApplicationView.offerSystemBack` now takes a callback, `(Boolean) -> Unit`, that runs on the main thread with `true` when the router went back.
- `leptoskit_cli`: the generated `MainActivity.kt` registers an `OnBackInvokedCallback` on Android 13 and later and keeps `onBackPressed` for earlier versions; the generated manifest sets `android:enableOnBackInvokedCallback="true"`.

Apps scaffolded before this keep leaving on Back until they copy the new `MainActivity.kt` Back code and the manifest attribute from a new project; [the Android page](https://leptoskit.dev/docs/platforms/android.html#the-back-gesture) lists them.

#### Modal and Popover show content above the screen

_Owner:_ Ifiok Jr. · _Introduced in:_ [08a70cb](https://github.com/leptoskit/leptoskit/commit/08a70cb0dbd8a153b2b8eb285099920fb6d2252c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`Modal(open)` blocks the screen until it is answered, and `Popover(anchor, open)` hangs from the element with that `id`. Both stay in the tree while closed. `.on_dismiss(...)` hears Escape and a press outside as a request to close, and the overlay closes when the next build says so. `.initial_focus(id)` names what takes focus on opening, and `.placement(Placement::BelowEnd)` picks a popover's side. In `view!` they are `<Modal open=…>` and `<Popover anchor=… open=…>`.

On the web a `Modal` is a `<dialog>` opened with `showModal()` and a `Popover` uses the `popover` attribute, so the browser supplies the top layer, the inert page, the focus trap and focus restore. The terminal draws overlays last, keeps Tab inside an open modal, and gives focus back on close.

macOS, iOS, Android, Linux and Windows draw an overlay as a layer in the right place for now. Nothing asks to dismiss it there, focus is not moved or kept inside, and a parent that clips or scrolls cuts it off.

For backend authors: `NativeKind` gains `Modal` and `Popover`, `NativeEvent` gains `Dismiss`, and `NativeProps` gains `overlay`. A backend that returns `true` from the new `NativeBackend::presents_overlays` is told the real kinds and given open overlays' frames in viewport coordinates. Every other backend is given a `View` with a frame relative to its parent. The guest event ABI gains kind 9 (dismiss), and the bridge event codes gain 10.

### Fixes

#### Regions committed together keep their own widgets

_Owner:_ Ifiok Jr. · _Introduced in:_ [7e61e9b](https://github.com/leptoskit/leptoskit/commit/7e61e9bceefea4db7c8e3a70fdd31deb21597898) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`NativeSurface::try_patch` applies patches in tree order, and it answered in that order too, though its contract (and the wasm host, which pairs each answer with the patch it sent) is the order given. A commit that changed two regions whose wire ids ran against the tree, such as a label above a list that gained a row, paired one region's wire ids with the other's widgets. A debug host stopped with "surface and wire tree diverged"; a release host could send a widget's events to another node. On a Solana Seeker, buying anything in Reapers stopped the app.

`try_patch` now answers in the order given. The wasm host's incremental tests check, after every commit, that each widget pairs with the wire node it was built from.

#### Hear the ⌘ key in key handlers on the web

_Owner:_ Ifiok Jr. · _Introduced in:_ [25a25a8](https://github.com/leptoskit/leptoskit/commit/25a25a8f96aa4774c9f855eff3423c0061308c6f) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`on_key` on the web now hears keys pressed with ⌘ held. Until now it skipped every one of them, so a web app could not save on ⌘+Enter or open search on ⌘+K.

`KeyPress` gains a `meta` field for the command key, with `KeyPress::meta()` to build one in a test. `KeyPress::is_primary()` is true when the platform's shortcut modifier is held: ⌘ on a Mac, an iPhone or an iPad, and Ctrl everywhere else. In a browser it follows the device the browser runs on.

```rust
View().on_key(move |key| {
	if key.is_primary() && key.key == "Enter" {
		save();
		EventOutcome::Handled
	} else {
		EventOutcome::Unhandled
	}
})
```

A ⌘ key that no handler takes is still the browser's, so ⌘+R reloads and ⌘+L goes to the address bar as before.

Two things to check in existing code. `KeyPress` has a new public field, so a `KeyPress { .. }` literal needs `meta`. And `KeyPress::is` no longer matches while ⌘ is held, which only matters on the web, where those keys never arrived before. `Tabs`, `RadioGroup` and `Menu` leave ⌘ with an arrow key alone, since that is back and forward in a browser on a Mac.

A terminal is never told about ⌘, so `meta` is always false there. The native widget backends do not deliver key presses to `on_key` yet.

#### Keyed children, and a virtual list that recycles its rows

_Owner:_ Ifiok Jr. · _Introduced in:_ [69b6b77](https://github.com/leptoskit/leptoskit/commit/69b6b7749c0bee5e552be3ec864bcc166e851878)

`Element::key` names a child among its siblings, so a rebuild that moves it keeps its widget and everything inside it. Children without a key still match by position. Give the rows of a list that reorders or gains rows at the top the key of what they show, and a rebuild sends only the rows that arrived or left, moving the rest:

```rust
View().children(messages.iter().map(|message| MessageRow(message).key(message.id)))
```

`Element::recycle_children` goes further for lists that show content rather than keep state: when a rebuild drops some keyed children and adds others, the new ones take over the widgets of the ones that left, the way `RecyclerView` and `FlashList` reuse their cells. A move puts back only the children that changed order, so a window that shifted by a row moves one row.

`VirtualList` now does both: each row is keyed by its index and the list recycles. Scrolling rewrites only the rows that scrolled in, on widgets that already exist, and creates nothing however long the list is. On the 10,000-item feed benchmark a fling step sends 15 mutations instead of 99 and takes less than half the time on Linux, and a drag step sends 4 instead of 29. Since a row's widget can move to another item, keep per-item state in the screen's data rather than in the row.

Native apps that run their UI as a Wasm guest get the same matching: the host keys each node by the guest's own identity for it, so a row the guest moved keeps its widget on the device.

#### Native props read the same whatever serde_json's features

_Owner:_ Ifiok Jr. · _Introduced in:_ [736759c](https://github.com/leptoskit/leptoskit/commit/736759cc6082c21aa05025aab6823b785a0c3a21) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

An Android app that also used Solana's clients drew nothing: its first vector failed in the Wasm host with `invalid type: map, expected f32`. Those clients turn on serde_json's `arbitrary_precision` for the whole build, and under it a buffered number with a fraction is a map. The host read a node's props through `#[serde(flatten)]`, which buffers every value, and so did each animation `Keyframe`.

The host now reads a node with `WireNode::from_json`: the props and the keys beside them in two passes, with nothing buffered, and `Keyframe` lists its look's `opacity` and `transform` itself. Its JSON is unchanged.

The guest and the host now share `leptoskit_native::wire`: one table of kind codes and one `WireNode`. That fixes two more ways the sides disagreed:

- The host's own kind table stopped at `Camera`, so a `Map` or a `LivePhoto` showed as a plain view.
- An image's `source` was taken by the DevTools location, which used the same key, so native images had no source. A `DevTools` guest now sends its location as `source_location`.

`test:wire` runs the guest-to-host tests under `arbitrary_precision` too.

#### Faster Wasm host, external measure & in-place guest tree

_Owner:_ Ifiok Jr. · _Introduced in:_ [53e3f0e](https://github.com/leptoskit/leptoskit/commit/53e3f0e757532c73ef87282497e75c28e7df0fde) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Consolidate `leptoskit_wasm`'s `HostState` into a single `FastHash` node map with dense `wire_by_node` lookups, bool-deduped dirty lists, cached `TypedFunc` Wasm exports, and O(1) tail detachment in `HostState::detach`.
- Add `Yoga::set_measured` and `Yoga::calculate_layout*_with_measure` so `NativeSurface` measures text via an inline `Copy` `TextMeasureCache` reading `&shadow.props` directly instead of allocating per-node `Arc<RwLock<_>>` closures and cloning strings.
- Add `NativeBackend::apply_owned` so `HeadlessBackend` moves `MutationList` without cloning every `NativeProps`, share a static default `ApproxTextMeasurer`, and accelerate `LogBudget::admit` with exact fast-path JSON byte accounting.
- Reconcile `guest::tree::Tree::update` in place with a leaf fast path, immediate subtree eviction reusing a single DFS stack, and reverse build-order deletions (leaves and trailing siblings first).

#### Binary LKW1 guest wire, smaller guests, and fast Tailwind

_Owner:_ Ifiok Jr. · _Introduced in:_ [42c3217](https://github.com/leptoskit/leptoskit/commit/42c32178289561103166d9067be713926265efb2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Stream native guest trees to the host with a compact binary wire protocol (`LKW1`) into a reused staging arena instead of per-node JSON serialization, while keeping single-pass JSON decoding for legacy and JS guests.
- Strip dead browser `wasm-bindgen` custom sections and unreachable exports before `wasm-opt -Oz` in `leptoskit_cli`'s guest optimizer, reducing native guest `.wasm` sizes by ~45–52% raw (~29–35% brotli).
- Defer `For`/`Show` region evaluation until expansion (avoiding duplicate subtree construction) and replace heavy sorting networks in `Tailwind::parse` with a compact insertion sort and bitflag fast paths.

#### Handed-back calls reach the Rust plugin that serves them

_Owner:_ Ifiok Jr. · _Introduced in:_ [5445246](https://github.com/leptoskit/leptoskit/commit/54452466966f79486f975a84eb139e11a5b0e8ae) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

An `AppService` such as Solana Kit's wallet service drains the bridge itself and hands back every call it does not own. Those calls skipped the interpreter's timer and went to the platform, which has no timer plugin: on Android every guest `sleep` failed as `Unavailable` in any app with such a service, so nothing that waited on a timer ever ran. A handed-back call now passes the interpreter first, as a queued one always did.

`WasmHost::serve` and `WasmHost::served_plugins` name what the interpreter answers itself, and `App::rust_plugins` lists every plugin answered in Rust: the timer, the frame clock, inline, worker and async plugins. Tests on the guest thread's own step find every registered plugin by id and fail when a call for a Rust plugin reaches the platform's router, so a Rust plugin added later is held to the same rule.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_wasm: the on-device Wasm runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_wasm` runs the app's interface bundle on the device in `wasmi`, an interpreter that is allowed on iOS where compiling code at runtime is not, and drives a native backend through a versioned ABI.

This is what makes the shipped app a shell: the interface arrives as Wasm, renders through the same renderer, and a code push release can replace it without a store update. Every entry point is fuel-metered and rendering work is capped, so a bad bundle cannot hang the device. The generated iOS, Android, macOS, Windows, Linux, and terminal apps embed it.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
