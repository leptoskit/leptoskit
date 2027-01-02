# Runtime plugins

On iOS, Android, and the other native platforms, your app's code runs as WebAssembly inside the host. That keeps it portable and lets [code push](../guide/05-code-push.md) replace it, but WebAssembly can't call UIKit, Android's Java APIs, or any other operating system library directly.

A **runtime plugin** bridges that gap: a crate with a Rust API your app calls, and a native implementation that the host runs on its behalf.

leptoskit ships plugins for the clipboard, accessibility settings and screen reader announcements, device and app information, battery, thermal state, cellular, and network state, how a foldable is folded, haptics, health data, sound and video playback, continuous microphone recording, maps, links, permissions, secure storage, files, document and image pickers, the media library, contacts, calendars, SQLite, settings, localization, speech, keeping the screen awake, brightness, orientation, picture-in-picture and Android system overlays, motion and environment sensors (together through `sensors`, or one at a time), cryptography, logging, biometric authentication, location, app usage and screen time, notifications, home-screen widgets, sharing, SMS and mail composers, in-app web browsing, printing, store review, tracking transparency, app shortcuts, icon badges, NFC reads, HTTP, WebSockets, and desktop services such as dialogs, menus, and the tray. The [plugin support matrix](plugin-inventory.md) says what each one does on each platform.

Runtime plugins are different from the `[[plugins]]` table in `leptoskit.toml`, which turns on build plugins.

## Use a plugin

Here is the clipboard plugin in an app named `water`. It needs three changes.

**1. Call it from your app.** Add the crate to `water_app/Cargo.toml`, and turn on its `guest` feature for native builds, which is how the app talks to the host:

```toml
[dependencies]
leptoskit_plugin_clipboard = "0.6.0"

[features]
native = ["leptoskit/guest", "leptoskit_plugin_clipboard/guest"]
```

Both calls are `async` and return `Result<_, leptoskit_bridge::Error>`. In a native build, the `guest` module sends the call to the host:

```rust
let clipboard = leptoskit_plugin_clipboard::guest::Clipboard::new()?;
clipboard.write_text("Copied from leptoskit").await?;
```

In a browser build, the `web` module calls the browser's Clipboard API directly:

```rust
leptoskit_plugin_clipboard::web::write_text("Copied from leptoskit").await?;
```

The `guest` module only exists when the `guest` feature is on, and the `web` module only in a browser build without it, so put each call behind `#[cfg(feature = "native")]` or `#[cfg(all(feature = "web", target_arch = "wasm32"))]`.

**2. Install it in each host.** Add the same crate to the `Cargo.toml` of each platform folder that should have it, such as `ios/Cargo.toml` and `android/Cargo.toml`. That is what brings in the Swift and Kotlin code.

**3. Grant it.** List its runtime name in `leptoskit.toml`:

```toml
[native]
plugins = ["clipboard"]
```

The next native build registers the plugin with the host and grants your app its methods. A plugin that is a host dependency but isn't listed stays unregistered, and one that is listed but missing from the host stops the build. A plugin with no implementation for the platform being built, such as `haptics` on Linux, is left out with a warning, and calls to it fail with `Unavailable` there; [plugins a platform can't run](host-projects.md#plugins-a-platform-cant-run) lists what each platform leaves out. [Host projects](host-projects.md#automatic-plugin-registration) covers the details.

The generated Linux, Windows, and terminal apps register plugins written in Rust (`Sync`, `Worker`, and `Async` flavours) that declare support for that target—such as `os`, `crypto`, `store`, `sqlite`, `filesystem`, `http`, `websocket`, and `clipboard`—the same way the mobile and macOS hosts do. Plugins whose only implementation is Swift or Kotlin, or app-owned `Service` plugins, are left out with a warning and fail with `Unavailable`.

Granting a plugin doesn't grant operating-system permissions. Plugins that need one, such as location or the camera, say which `Info.plist` strings, manifest permissions, or entitlements to add, and your app still asks the user at run time.

## Reactive settings and secrets

The settings and secure-storage plugins can also back `leptoskit_use`'s async storage hooks, so one shared screen persists state the same way on every platform. Enable the crate's `async-storage` feature, wrap the platform store, and hand it to `use_async_storage`:

**1. Add the feature in `water_app/Cargo.toml`:**

```toml
[features]
native = [
	"leptoskit/guest",
	"leptoskit_plugin_store/guest",
	"leptoskit_plugin_store/async-storage",
]
```

**2. Wrap the store at startup.** On a native build the guest client implements the contract directly; the browser wraps its local-storage store:

```rust
#[cfg(all(feature = "web", target_arch = "wasm32"))]
let store = leptoskit_plugin_store::StoreStorage::<Settings>::new(
    leptoskit_plugin_store::web::Store::open()?,
);
```

**3. Persist through the hook.** `set` and `remove` commit before the signal updates, and a failed write keeps the last committed value:

```rust
let preferences =
	use_async_storage(store, "profile", Settings::default()).await?;
(preferences.set_value)(updated).await?;
```

The secure-storage plugin ships the same adapter for the OS credential store: values are JSON secrets under a service you choose, bounded by the plugin's 2 KiB limit, so use it for tokens rather than bulk settings.

## Reactive device state

The battery, network, location, and clipboard plugins expose signal hooks behind each crate's `hooks` feature, with the same shape on native guests and in the browser. A hook returns a signal plus one driving future; hand that future to your executor and it stops cleanly when the screen's owner is disposed. A failing platform call ends the future with that error and leaves the signal's last value in place.

Turn the feature on the same way as `guest`:

```toml
[features]
native = [
	"leptoskit/guest",
	"leptoskit_plugin_battery/guest",
	"leptoskit_plugin_battery/hooks",
]
```

Then create the hook inside your screen and drive its task:

```rust
let battery = leptoskit_plugin_battery::guest::Battery::new()?;
let charge = leptoskit_plugin_battery::signals::use_battery(battery);
```

In a browser build, pass `signals::WebBattery` instead of the guest client. `use_network` and `use_geolocation` follow the same snapshot-then-wait pattern, and `use_clipboard` mirrors the clipboard in a signal through read, write, and clear actions whose futures the caller drives.

## Runtime names

Most runtime names match the crate's suffix: `leptoskit_plugin_clipboard` is `clipboard`. These don't:

| Crate                                    | Runtime name            |
| ---------------------------------------- | ----------------------- |
| `leptoskit_plugin_app_shortcuts`         | `app-shortcuts`         |
| `leptoskit_plugin_device_keys`           | `device-keys`           |
| `leptoskit_plugin_device_policy`         | `device-policy`         |
| `leptoskit_plugin_document_picker`       | `document-picker`       |
| `leptoskit_plugin_home_widgets`          | `home-widgets`          |
| `leptoskit_plugin_image_picker`          | `image-picker`          |
| `leptoskit_plugin_camera`                | `camera`                |
| `leptoskit_plugin_keep_awake`            | `keep-awake`            |
| `leptoskit_plugin_live_activities`       | `live-activities`       |
| `leptoskit_plugin_network_info`          | `network-info`          |
| `leptoskit_plugin_mail_composer`         | `mail-composer`         |
| `leptoskit_plugin_maps`                  | `maps`                  |
| `leptoskit_plugin_live_photo`            | `live-photo`            |
| `leptoskit_plugin_media_library`         | `media-library`         |
| `leptoskit_plugin_sms`                   | `sms`                   |
| `leptoskit_plugin_local_authentication`  | `local-authentication`  |
| `leptoskit_plugin_picture_in_picture`    | `picture-in-picture`    |
| `leptoskit_plugin_screen_capture`        | `screen-capture`        |
| `leptoskit_plugin_screen_orientation`    | `screen-orientation`    |
| `leptoskit_plugin_secure_store`          | `secure-store`          |
| `leptoskit_plugin_store_review`          | `store-review`          |
| `leptoskit_plugin_tracking_transparency` | `tracking-transparency` |
| `leptoskit_plugin_web_auth`              | `web-auth`              |
| `leptoskit_plugin_web_browser`           | `web-browser`           |

`light_sensor` and `image_manipulator` keep their underscores. `dialog`, `menu`, `tray`, `global_shortcut`, `window_state`, `autostart`, `single_instance`, `arguments`, `power_monitor`, `deep_link`, and `updater` have no automatic `native.plugins` registration: the desktop host constructs them itself, because each needs something only the host has, such as a running event loop, an allowlist, or an update backend. When a host does register them on the bridge, their runtime names are `power-monitor`, `deep-link`, and `updater`.

## Plugins that need a policy

Plugins that reach the network or start processes do nothing until the host gives them a policy. Your app's code can't widen it:

```toml
[native]
plugins = ["http", "websocket"]

[native.plugin-options.http]
origins = ["https://api.example.com"]

[native.plugin-options.websocket]
origins = ["wss://live.example.com"]
```

`leptoskit build` stops if either table is missing or has no `origins`: without them the plugin can't start, and the app would stop at launch. An origin allows every path on it. There is no wildcard: plain `http://` and `ws://` need their own entries, and redirects are not followed. An origin is not a firewall, and doesn't protect against DNS rebinding by a host you allowed. In the browser, the HTTP and WebSocket plugins use `fetch` and `WebSocket`, so CORS, CSP, and the browser's own rules apply instead.

## Notes on specific plugins

- **Crypto:** random bytes and UUIDs in the browser need the crate's `web` feature. Native apps get randomness from the host. Hashing works everywhere. A platform without secure randomness returns an error rather than a weaker generator.
- **Image manipulator:** crop, resize, rotate, flip, and re-encode JPEG and PNG, up to 16 steps per request. Images are limited to 4 MiB in and out, four million pixels, and 8,192 pixels per side, and the dimensions are checked before any pixels are decoded.
- **Screen capture:** on Android, it can block screenshots and recordings (`FLAG_SECURE`) while your app holds a lease, and on Android 14 or newer it reports screenshots. On iOS it reports recording and screenshots but can't block them. It never reads pixels, and it can't undo a screenshot it reports.
- **Picture-in-picture:** Android can enter activity picture-in-picture when the hosting activity declares `android:supportsPictureInPicture="true"` (new hosts set this on `MainActivity`), and can hold a system overlay window after the user grants `SYSTEM_ALERT_WINDOW` in settings. `request_overlay` opens that screen and returns the permission observed at launch; poll `overlay_status` after the user returns. Declaring the permission never grants it. Dropping a PiP lease best-effort exits system PiP; user exit finishes the lease. iOS reports whether system PiP is supported but does not yet enter it against an attached `video` player, and has no draw-over-apps overlay. Desktop and the browser return `Unavailable`.
- **App usage:** read how the device has been used: typed events (an app coming to or leaving the foreground, the screen turning on or off, the lock screen showing or being dismissed, startup and shutdown), per-app foreground sessions, and a summary of screen-on time, unlocks and per-app totals for a time range. On Android it reads `UsageStatsManager`, which needs Usage Access: the plugin declares `PACKAGE_USAGE_STATS`, `usage_access_status()` reports whether the person has granted it without prompting, and `open_usage_access_settings()` opens the system screen where they grant it. iOS and macOS give apps no per-app usage (Screen Time data stays inside DeviceActivity report extensions an app cannot read back), so sessions and summaries return `Unavailable` there, and `events` waits for the lock and unlock transitions seen while the app is running. Browsers, Windows and Linux return `Unavailable`.
- **Blob:** query status, create an owned byte blob (≤64KiB), read a bounded slice (≤8KiB; empty means EOF), and release it. This MVP keeps blobs in process memory; durable shared-memory / object-URL backends remain later scope.
- **Diagnostics:** query status, start and end named spans, and record one-shot events for startup/interaction timing. This MVP is an in-process no-op allocator (no hosted exporter required); OpenTelemetry / OS logging remain later scope.
- **Asset:** query Available, Restricted or Unavailable, then resolve a logical packaged-asset name (≤256 bytes) to a local URI (≤1024). This MVP returns `Unavailable` on every host until packaged-asset ownership wiring lands; never invents a URI for a missing asset.
- **App integrity:** query Available, Restricted or Unavailable, then attest an app-owned challenge (≤256 bytes) to an opaque token (≤8KiB) for server verification. This MVP returns `Unavailable` on every host until App Attest / Play Integrity wiring lands; never invents a passing attestation.
- **Age range:** query Available, Restricted or Unavailable, then request a declared band around a threshold (1–120). Responses are Declined, Unavailable, or Shared with inclusive bounds (`upper == 0` open-ended). This MVP returns `Unavailable` on every host until Declared Age Range / Play Age Signals wiring lands. Never invents an age when the OS declines.
- **Background task:** register/unregister named OS background tasks (interval ≥900s), query Available, Restricted or Unavailable, and complete an in-flight invocation. Distinct from `background` AppService keep-alive. Android uses WorkManager; Apple returns `Unavailable` until declared `BGTaskScheduler` identifiers land. Guaranteed cadence and suspended Wasm execution are not in this release. Desktop and the browser return `Unavailable`.
- **Video thumbnails:** extract one JPEG frame from an app-owned video URI at a millisecond offset with quality 1–100; returns a temporary URI plus width and height. iOS and macOS use `AVAssetImageGenerator`; Android uses `MediaMetadataRetriever`. Multi-frame extraction is not in this release. Browsers, Windows, Linux, and HarmonyOS return `Unavailable`.
- **Video:** create a host-owned player from a URL, then play, pause, seek, mute, loop, set rate, and snapshot status. Show it with a `Video(player_id)` view (same id-binding pattern as `Scene3d`). iOS and macOS use `AVPlayer` / `AVPlayerLayer`; Android uses Media3 ExoPlayer / `PlayerView`; the browser uses HTML `<video>`. Tracks, caching, AirPlay, fullscreen controls, and wiring iOS PiP enter to the player registry are not in this release. Windows, Linux, and HarmonyOS return `Unavailable`.
- **Camera:** create a host-owned session for the back or front lens, set torch when the hardware supports it (otherwise `Unavailable`), take a bounded still into app cache, and snapshot status. Show it with a `Camera(session_id)` view (same id-binding pattern as `Scene3d` / `Video`). Ask for access through the `permissions` plugin; this plugin returns `PermissionDenied` when capture lacks a grant. iOS and macOS use `AVCaptureSession` / `AVCaptureVideoPreviewLayer`; Android uses CameraX / `PreviewView`; the browser uses `getUserMedia` into HTML `<video>`. Video recording is not in this release. Windows, Linux, and HarmonyOS return `Unavailable`.
- **Live Photo:** create a host-owned session from a `ph://` PhotoKit asset id, show it with `LivePhoto(session_id)`, and start hint or full playback (or stop it). iOS and macOS use `PHLivePhotoView`. Android, browsers, Windows, Linux, and HarmonyOS return `Unavailable`. Editing and export are not in this release.
- **Maps:** create a host-owned map session, set the camera (latitude/longitude/zoom) and up to 32 titled markers, and snapshot status. Show it with a `Map(session_id)` view (same id-binding pattern as `Camera` / `Video`). iOS and macOS use MapKit; Android uses Google Maps `MapView` (your app supplies the Maps API key). User location, shapes, and clustering are not in this release. Browsers, Windows, Linux, and HarmonyOS return `Unavailable`.
- **Android intents:** Android only; on every other platform `AndroidIntent::new()` returns `Unavailable`. It launches, broadcasts, and resolves any intent you describe, with typed extras, and refuses the flags that would grant other apps access to your app's files. See [Android intents](android.md#android-intents).
- **Device policy:** Android only. Status never prompts. Activation opens the system device-admin consent UI after you pass an explanation. Lock, password rules, camera disable, wipe, and admin removal each have their own method and need an active admin the user enabled. Wipe needs `WipeRequest::factory_reset()` so an empty payload cannot factory-reset a device. Your app owns the manifest receiver and a least-privilege `res/xml/device_admin.xml`. Google Play restricts Device Admin for many consumer apps; Device Owner / Android Management enrollment is outside this plugin. Every other platform returns `Unavailable`.
- **Device keys:** hardware-bound P-256 signing keys gated by biometrics or the device passcode, so a server can verify "the device owner just authenticated on this device". `generate` creates a non-exportable key with a `Biometry` or `BiometryOrPasscode` policy; `sign` shows the system prompt and returns an ECDSA P-256 / SHA-256 signature. Apple keys live in the Secure Enclave; Android keys in `AndroidKeyStore` (StrongBox with a TEE fallback). There is no software-key fallback: a Secure Enclave-less simulator, old Intel Macs without a T2, desktop hosts without a Swift/Kotlin handler, and browsers report `Unavailable`. A `Biometry` key is invalidated when the enrolled fingerprints or face change, after which the app should delete it and generate a new one. An iOS app that uses Face ID adds `NSFaceIDUsageDescription` to its `Info.plist`, as for `local-authentication`.
- **Network:** a reading lists every transport the connection uses, not just one, so an app on a VPN over Wi-Fi sees both on Android. iOS and macOS report a VPN tunnel as `Other` and never report Bluetooth; satellite needs iOS or macOS 26, or Android 15. Being connected never proves your server is reachable: make the request and handle its failure.
- **Network info:** shows which Wi-Fi network the device is on (its name and BSSID) and the Wi-Fi interface's IPv4 and IPv6 addresses, subnet mask, broadcast address and gateway, for apps that set up or find devices on the local network. It never asks for permission, and anything the platform withholds comes back as `None`, never a stand-in like `<unknown ssid>`. The name and BSSID need location permission: select the `location` plugin and call `request_permission(true)` first. On iOS they also need the Access Wi-Fi Information entitlement (`com.apple.developer.networking.wifi-info`) and `NSLocationWhenInUseUsageDescription`; on Android, `ACCESS_FINE_LOCATION`, which the `location` plugin declares. A Wi-Fi name is up to 32 bytes that may not be valid text, so read it with `Ssid::to_str` or `Ssid::to_string_lossy`. Desktop Rust reports the addresses of the interface the default route leaves through, without a name; the browser returns `Unavailable`.
- **Logging:** writes structured JSON lines under the app's `logs` directory, with severity filtering and rotation. In the browser it writes to the console only.
- **Location:** reads bounded fixes (`current`, `next`) and continuous streams (`start_updates`, `next_updates`) through CoreLocation on iOS and macOS, `LocationManager` on Android, and Geolocation in the browser; Windows and Linux have no location backend yet. By default, selecting `"location"` configures both foreground and background location: iOS requires nonempty `NSLocationWhenInUseUsageDescription` and `NSLocationAlwaysAndWhenInUseUsageDescription` strings in `ios/Info.plist` and merges `location` into `UIBackgroundModes`, Android merges `ACCESS_COARSE_LOCATION`, `ACCESS_FINE_LOCATION`, `ACCESS_BACKGROUND_LOCATION`, and `FOREGROUND_SERVICE_LOCATION`, and macOS uses `NSLocationUsageDescription`. An app that only reads location while in use can opt in to foreground-only mode so store builds do not carry unused background permissions or modes:

  ```toml
  [native]
  plugins = ["location"]

  [native.plugin-options.location]
  foreground-only = true
  ```

  With `foreground-only = true`, iOS requires only `NSLocationWhenInUseUsageDescription` and omits the `location` background mode, Android declares only `ACCESS_COARSE_LOCATION` and `ACCESS_FINE_LOCATION`, and macOS keeps `NSLocationUsageDescription`. In a foreground-only host, `request_background_permission` and `start_updates` with `background: true` return `Unavailable` instead of prompting or failing inside the OS, while foreground permissions, fixes, and foreground updates work unchanged. Omitting the option (or setting `foreground-only = false`) keeps the default behaviour.
- **Pedometer:** iOS reports steps for an interval, Android a running count since boot; they aren't the same number. It needs `NSMotionUsageDescription` on iOS and `ACTIVITY_RECOGNITION` on Android.
- **Recorder:** records the microphone continuously in the background as timed AAC-LC mono `.m4a` segments, rotated with no gap, for apps that upload and transcribe them. Ask through its own `request_permission`; nothing else prompts. `next_segment` is a cancellable wait returning each segment's path, start time, duration, size, peak dBFS and `active_ms` (the milliseconds of 30 ms frames above the configured threshold), so the app can skip quiet segments without decoding them. The plugin never deletes a delivered segment and never decides whether one is silent. An append-only journal makes the next `start` (or `recover`) deliver a crash's leftover finalised files and delete the unreadable truncated ones. iOS records through an `AVAudioEngine` tap with a `.playAndRecord` session mixed with others, so the owner's music and calls keep working; recording can only start in the foreground there, and interruptions close the segment and resume when the system allows. Android needs the `background` plugin's microphone-typed foreground service to record in the background (its `start` fails with `Unavailable` otherwise), reports `Silenced` when another app holds the microphone, and after a reboot the owner must open the app once, because Android 14 will not start a microphone foreground service from `BOOT_COMPLETED`. The app supplies its `NSMicrophoneUsageDescription` purpose string; the CLI merges `RECORD_AUDIO` and the iOS `audio` background mode.
- **Health:** reads only; Android stores heart-rate variability as RMSSD and iOS as SDNN, reported as distinct data types and never converted. iOS cannot reveal read authorization, so its grants return an empty mask with `exact = false`; this means unknown, not denied. Request permission and attempt the read rather than treating the mask as a denial. Health Connect change tokens expire after 30 days; the reply says so, and the app reads again from scratch. On iOS and watchOS, `wait_for_change` answers when a type you may read is written to. The generated iOS `App.swift` calls `HealthPlugin.registerLaunchHandlers()` at launch, which HealthKit needs before it wakes an app in the background; a project with its own `App.swift` adds that call to `application(_:didFinishLaunchingWithOptions:)`. Health data is locked while the phone is, so a read then fails with `Unavailable` and works after it is unlocked.
- **Live Activities:** iOS and Android. On iOS, start, update, and end ActivityKit activities (including Dynamic Island slots and per-activity / push-to-start tokens); set `NSSupportsLiveActivities` in `ios/Info.plist`, ship a Widget Extension for `LeptosKitLiveActivityAttributes`, and enable Push Notifications for push tokens. On Android, `post_android_live_update` / `end_android_live_update` post Android 16+ promoted Live Updates (`Notification.ProgressStyle`) with a standard ongoing progress notification fallback below API 36. Desktop and browser hosts return `Unavailable`.
- **Home widgets:** macOS, iOS, and Android. Declare each widget under `[[native.widgets]]` and publish a layout for it; the build generates the extension that draws it. iOS needs `app-group` under `[native.ios]`, and a Mac App Store build needs `--without-widgets`. See [Home-screen and desktop widgets](../guide/44-widgets.md).
- **Desktop services:** global shortcuts need the platform's event loop running, and need X11 on Linux. Their accelerators use the same `CmdOrCtrl+…` strings as menu items; register a chord in only one place when you need predictable routing, because menus stay app-local while global shortcuts claim the OS. Window state works on desktop hosts (`WindowOptions`, `WindowController`, macOS vibrancy, Windows Mica/Acrylic). Autostart and the single-instance guard take the app's identity from the host, and the guard must be acquired before the app starts. Second launches can leave arguments through `notify_running` for the owner to poll. Power-monitor events are host-pushed; idle-time queries are Windows-first. Deep links need packaging to declare schemes/file types, then the host pushes activations into `deep_link`. Native installers use `updater` backends; Wasm interface updates stay on [code push](../guide/05-code-push.md). Menus use chained builders (`MenuBar`, `Submenu`, `Command`, `Check`, `Radio`, `Role`, `ContextMenu`) and reject duplicate accelerators; macOS installs with `ApplicationMenu::install`, Windows with an owned HWND lease, Linux feeds trays, and iOS/iPadOS builds `UIMenuBuilder` menus. See [macOS application menus](macos.md#application-menus), [Windows and Linux](windows-linux.md), and [Electron concepts](electron.md).
- **Sensors and brightness on macOS:** the handlers compile and register, but return `Unavailable` where the Mac has no such hardware or control.

Cancelling a plugin call stops it if it hasn't started. A call already inside the operating system may still finish, so cancelling doesn't undo a write.

## Write a plugin

```sh
leptoskit generate plugin my-plugin
```

This creates a standalone Cargo workspace for a plugin with one `echo` method, its registration metadata, and a test. It never overwrites existing files. Add Swift and Kotlin handlers when the plugin needs native code; the [metadata reference](host-projects.md#plugin-metadata-reference) lists every way a plugin can register.

## Application-owned asynchronous services

Sometimes an app needs long-running native work of its own, such as a sync engine or a blockchain client, rather than a reusable plugin. Your app can declare one **service** in a crate it depends on directly:

```toml
[package.metadata.leptoskit.runtime]
name = "application-network"
rust-service-factory = "native::from_app_dirs"
```

List its name in `native.plugins`. The factory has the signature `fn(&Path, &Path) -> Result<ServiceInstaller, leptoskit_bridge::Error>` and receives the app's data and cache directories. It must not start anything: it returns an inert installer that owns its configuration. The host later activates the installer, which returns a `Box<dyn AppService>`. An app has at most one service factory, so put related work in one service. A service factory cannot be combined with `rust-type`, `rust-factory`, `rust-worker`, or `rust-async`.

The same runtime package can also declare `apple-module`, `apple-type`, and `android-type` when its service needs a separate native plugin. On macOS and iOS, the generated host copies and imports a declared Apple package and registers its plugin; on Android, it copies the declared Kotlin sources and registers that plugin. Context, permission, dependency, and usage-description metadata work as for other native plugins. A destination without a declared native plugin installs only the Rust service. For example, an Android wallet approval plugin can accompany a service that also works on iOS without that platform capability.

The metadata `name` selects the package in `native.plugins`; it does not rename its capabilities. The Rust service registers its capabilities through the host, and each native `NativePlugin.name` supplies its own distinct bridge identity. For example, one package named `wallet` can register `wallet-session` from Rust and `wallet-platform` from Swift or Kotlin. Reusing a capability name fails bridge registration; it never replaces an existing handler. A Rust-only service needs no platform type.

A service runs when the host wakes it or your app calls in; never poll on an idle timer or detach native tasks. Closing joins its native work. Registration code is generated for macOS, iOS, and Android; the Windows and Linux hosts don't run services yet.

### Solana wallets and RPC

Use `solana_kit_leptoskit` when an app needs to connect to an installed Solana wallet on Android or offer a local signer on Android, iOS, or macOS. Match the adapter's crates.io version to your LeptosKit release (or use the same checkout for a source build). Enable `wallet-host` in the native runner and `wallet-session` in the interpreted guest. Add `"solana-wallet"` to `native.plugins` in `leptoskit.toml`.

On Android, call `GuestMobileWallet::connect_android` after the user taps Connect. Pass the app's event receiver and a router for unrelated events. The generated host adds the wallet intent query and launch handler. On iOS and macOS, present the local-wallet option with `GuestLocalWallet`. Browser apps can enable `wallet-browser-ui` to work with browser wallets.

For RPC, REST and WebSocket calls, enable `guest` in the interpreted client and `host` in the native runner. The app's Rust service grants named connections and sets their destinations. See the adapter's setup and event-routing examples for the feature combinations. [Adapter README](https://github.com/leptoskit/leptoskit/tree/main/crates/solana_kit_leptoskit)

## Android background work

The `background` plugin keeps an app's process alive on Android with a foreground `Service` and wakes the app's `AppService` on a schedule. Android's background limits still apply, and they are stricter on newer versions:

- **Foreground service types.** Android 14 (API 34) requires every foreground service to declare a `foregroundServiceType`, and each type needs its matching `FOREGROUND_SERVICE_*` permission. The plugin declares `dataSync`, `health`, `microphone`, `location`, and `connectedDevice` and the permissions for each.
- **Background starts are restricted.** Android 14 limits which service types may be started while the app is in the background: `dataSync` and `health` are generally disallowed unless the app meets a narrow exemption (for example, a media or location use case), while `connectedDevice` and `location` have additional runtime requirements. Starting the service from the foreground activity works; restarting it from the background, after a reboot, or from WorkManager can be blocked for those types.
- **Battery optimisation.** Doze and app standby can defer or kill background work. The plugin can ask the user to exempt the app (`request_ignore_battery_optimizations`), which the user can always refuse.
- **No fixed cadence is promised.** The foreground service wakes the app on the configured interval while it is allowed to run; the WorkManager fallback runs at most every 15 minutes and only when the system permits it. The system can still kill a service it judges abusive.

On iOS, the same plugin registers `BGTaskScheduler` app-refresh and processing tasks in `ios/App.swift` during `application(_:willFinishLaunchingWithOptions:)` via `BackgroundPlugin.registerLaunchHandlers()`. The task identifiers and background modes come from the plugin and are merged into the generated `Info.plist` on every build. iOS schedules those tasks at its own discretion, so an app cannot promise a fixed wake interval there.
