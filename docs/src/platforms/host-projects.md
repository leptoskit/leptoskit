# Host projects

Your app's screens compile to WebAssembly. To run on a phone or a desktop, that WebAssembly needs a native app around it: something that opens a window, starts the interpreter, draws the widgets, and asks the operating system for permissions. leptoskit calls that app the **host**. `leptoskit new` generates one host per platform, in its own folder, and they all run the same `<name>_app` crate.

## What lives where

For a project named `water`:

| Path                     | What it holds                                                                                     | Who edits it |
| ------------------------ | ------------------------------------------------------------------------------------------------- | ------------ |
| `water_app/src/`         | Your screens, routes, state, and services, shared by every platform                               | You          |
| `water_backend/src/`     | Server-only code, such as RPC handlers                                                            | You          |
| `water_shared/src/`      | Types the app and the backend both use                                                            | You          |
| `ios/`                   | The UIKit app: `App.swift`, `Info.plist`, `Cargo.toml` for native dependencies, and a UI test     | You          |
| `android/`               | The Android app: Gradle files, the activity, the manifest, `Cargo.toml`, and an instrumented test | You          |
| `macos/`                 | The AppKit app: `App.swift`, `Info.plist`, and `Cargo.toml`                                       | You          |
| `windows/` and `linux/`  | Small Rust programs that open a window and run your app, with their `Cargo.toml`                  | You          |
| `leptoskit.toml`         | The app's name and id, its enabled platforms, and its runtime plugins                             | You          |
| `.leptoskit/<platform>/` | Generated build projects, plugin registration code, bundled assets, and build output              | The CLI      |

Everything under `.leptoskit/` is regenerated on every build, including the Xcode project at `.leptoskit/ios/Host.xcodeproj`, so make changes in the platform folders. Your app's own code stays in `water_app`: it compiles to WebAssembly for every native platform, so code that calls UIKit, Android's Java APIs, or other operating system libraries belongs in a host folder or in a [runtime plugin](plugins.md).

## What each platform needs

| Platform | Tools                                                                                           | Rust targets                                                               |
| -------- | ----------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------- |
| iOS      | A Mac with Xcode and a simulator runtime                                                        | `aarch64-apple-ios-sim` (`x86_64-apple-ios` on Intel), `aarch64-apple-ios` |
| macOS    | A Mac with Xcode or its command line tools                                                      | Your Mac's architecture                                                    |
| Android  | Java 17+, Android SDK 36, CMake, an NDK, and `ANDROID_HOME` (`ANDROID_NDK_HOME` to pick an NDK) | `aarch64-linux-android` or `x86_64-linux-android`                          |
| Windows  | Windows with the MSVC toolchain and the Windows SDK                                             | Your machine's architecture                                                |
| Linux    | Linux with GTK 4.6+ development files and `pkg-config`                                          | Your machine's architecture                                                |

Every platform also needs `wasm32-unknown-unknown` for your app. The CLI configures the NDK's compilers for Android itself, so plugins with bundled C or C++ libraries build for the same target. Run `leptoskit doctor` inside the project to check every tool the platforms you ship build with — it reports each platform's own requirements, and only those, and `leptoskit doctor --all` checks every platform this machine could build.

iOS simulator builds are signed ad hoc, so Keychain access works without a development certificate. iOS device builds aren't signed: set your development team in Xcode. Android debug APKs use Gradle's debug key; configure release signing in `android/app/build.gradle.kts` before distributing.

## Build from Xcode or Android Studio

`leptoskit native build <target>` does everything: it compiles your app to WebAssembly, generates the host project, and runs Xcode or Gradle. To work in an IDE instead, run `leptoskit native prepare <target>` first. It regenerates the host project and compiles the Rust parts without running Xcode or Gradle. Then open `.leptoskit/ios/Host.xcodeproj` in Xcode, or the `android/` folder in Android Studio. Prepare again after you change your app or its plugins.

Only one `native prepare` or `native build` can run for the same project at a time; a second one stops with a message. Don't prepare another target while Xcode or Android Studio is building.

## Test the generated apps

The iOS and Android hosts each include a UI test that launches the app, taps **Add one**, and waits for **Count: 1**. Update them when you change the home screen.

```sh
xcodebuild -project .leptoskit/ios/Host.xcodeproj -scheme App \
  -destination 'platform=iOS Simulator,name=iPhone 17 Pro' \
  CODE_SIGNING_ALLOWED=YES CODE_SIGN_IDENTITY=- test
cd android
./gradlew connectedDebugAndroidTest
```

Xcode keeps its `.xcresult`, and Gradle keeps its reports under `android/app/build`.

## Automatic plugin registration

A runtime plugin gives your app an operating-system service, such as the clipboard or location. Using one takes two steps:

1. Add the plugin crate as a dependency of each host that should have it. For iOS that is `ios/Cargo.toml`, not `water_app/Cargo.toml`.
2. List its name in `leptoskit.toml`:

```toml
[native]
plugins = ["os", "crypto", "clipboard"]
```

At build time, the CLI reads each listed dependency's metadata and generates the code that registers it with the host and grants your app access to its methods. Renamed dependencies work. A plugin that is only a dependency of another dependency isn't registered. A missing dependency or a duplicate name stops the build with an error.

### Plugins a platform can't run

One `leptoskit.toml` serves every platform, even when a plugin doesn't exist everywhere. When a listed plugin has no implementation for the platform being built, or that platform's app can't run it yet, the build leaves it out and warns:

```text
warning: haptics has no Linux implementation; calls fail with Unavailable
```

The app still builds. On that platform, creating the plugin's client or calling it fails with `Error::Unavailable`, the same error a plugin returns for anything else the device can't do, so handle it where you call the plugin. Today:

- the generated Linux, Windows, and terminal apps register plugins written in Rust (`Sync`, `Worker`, and `Async` flavours) that declare support for that target. They leave out app-owned services and plugins whose only implementation is Swift, Kotlin, or ArkTS;
- HarmonyOS apps run synchronous Rust plugins, such as `os`, ArkTS plugins, such as `posture`, and app-owned Rust services. They leave out plugins that run on a worker thread or on the async host, such as `crypto`, `http`, `shell`, and `websocket`;
- iOS, Android, and macOS leave out only plugins that have no implementation for them.

A plugin can also declare that a platform doesn't have the service at all; the build leaves it out there without a warning. To stop the build instead whenever a listed plugin is left out, including those, set:

```toml
[native]
missing-plugins = "error"
```

A plugin the app cannot run without is different from one it can degrade without. Say which is which next to the grants:

```toml
[native]
plugins = ["http", "haptics"]
required-plugins = ["http"]
optional-plugins = ["haptics"]
```

A required plugin that the destination cannot register fails the native build before it packages anything, even with the default `missing-plugins = "warn"`. An optional plugin that the destination leaves out produces a warning naming the platform and the reason, then the app builds without it, even when `missing-plugins = "error"`. Plugins in neither list follow `missing-plugins`. The same split exists for capability identifiers that are not a single plugin:

```toml
[native]
required-capabilities = ["host.plugin.rust.async", "plugin.http"]
optional-capabilities = ["host.plugin.native.android"]
```

Capability identifiers name what the generated host can do, such as `host.plugin.rust.sync`, `host.plugin.rust.async`, `host.plugin.service`, `host.plugin.native.apple`, `host.update.codepush`, `host.timer`, or `plugin.<name>` for a granted plugin. A required capability the host reports unsupported, experimental without its opt-in, or unknown fails before packaging; an optional one warns. A declaration never grants a plugin, permission, or native authority by itself: `native.plugins` and the generated grants remain the only source of runtime access.

Registering a plugin doesn't grant operating-system permissions. The CLI merges the permission strings and manifest entries a plugin declares in its metadata into the host, and signs the entitlements a plugin asks for. What it cannot supply is your own words and choices: add the purpose strings the plugin's README asks for to your host, such as `NSMotionUsageDescription` in `ios/Info.plist` for the pedometer or `NSHealthShareUsageDescription` for health, and any optional permissions your app wants beyond the plugin's own, such as Health Connect's background read in the Android manifest. Your app still asks the user at run time.

The guest's clock and timer are not runtime plugins in `native.plugins`: the generated host enables the reserved `leptoskit.timer` plugin itself. macOS, iOS, Android, Windows, Linux, the terminal, and experimental HarmonyOS schedule real sleeps, so retry backoff and cache expiry wait. The capability descriptor records this as `host.timer`, so an app that cannot run without a timer can require it:

```toml
[native]
required-capabilities = ["host.timer"]
```

That requirement fails before packaging on the experimental Wear OS and watchOS stubs, which run no guest, and on any custom host that has not enabled timers. Those hosts answer `Unavailable`, and `leptoskit_query::has_timer` reports that honestly instead of pretending a sleep finished. An app-owned runner that embeds the backend crates directly must call `enable_timers` itself; the descriptor does not vouch for it.

Network and process plugins also need a policy that says what they may reach. You give it in `leptoskit.toml`, and the host enforces it, not your app's code:

```toml
[native]
plugins = ["http"]

[native.plugin-options.http]
origins = ["https://api.example.com"]
```

Each plugin that takes options needs its own table. Unknown tables, options for a plugin that takes none, and tables over 64 KiB are rejected. A missing or invalid policy never means "allow everything". The options are compiled into the host, so keep secrets out of them.

The [plugin support matrix](plugin-inventory.md) lists every plugin and the platforms it supports.

## Plugin metadata reference

This section is for plugin authors. A plugin crate tells the CLI how to register it in `[package.metadata.leptoskit.runtime]`, in one of these forms:

| Kind                      | Metadata                                                                                                 | The host…                                                                                                                                                                                                 |
| ------------------------- | -------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Quick Rust handler        | `rust-type = "Example"`, a type implementing `Plugin + Default`                                          | calls it on the thread that runs your screens: its own thread on iOS and Android, the UI thread elsewhere. It must return quickly; a handler that needs UIKit or Android views belongs in Swift or Kotlin |
| Blocking Rust handler     | `rust-factory = "from_app_dirs"` and `rust-worker = true`                                                | calls the factory with the app's data and cache directories, then runs each call on a worker thread                                                                                                       |
| Async Rust handler        | `rust-async = true` and `rust-factory = "from_config"`                                                   | calls the factory with the app's options as JSON, and awaits each call without blocking the interpreter                                                                                                   |
| Swift and Kotlin handlers | `apple-module`, `apple-type`, `android-type`, and optionally `android-context` and `android-permissions` | registers the Swift class on Apple platforms and the Kotlin class on Android                                                                                                                              |
| ArkTS handler             | `harmonyos-type = "ExamplePlugin"`, and optionally `harmonyos-context`                                   | constructs the ArkTS class on HarmonyOS                                                                                                                                                                   |
| App-owned async service   | `rust-service-factory = "native::from_app_dirs"`                                                         | runs one long-lived service for the app; see [runtime plugins](plugins.md#application-owned-asynchronous-services)                                                                                        |

For example, a plugin with Swift and Kotlin handlers:

```toml
[package.metadata.leptoskit.runtime]
name = "example"
apple-module = "LeptosKitExample"
apple-type = "ExamplePlugin"
android-type = "dev.leptoskit.example.ExamplePlugin"
android-context = true
android-permissions = ["android.permission.VIBRATE"]
```

Apple plugins ship a `Package.swift` exporting the module, and declare `apple-module` and `apple-type` together; Android sources live in the crate's `android/` directory. HarmonyOS sources live in `harmonyos/`: `harmonyos-type = "ExamplePlugin"` names the class that `harmonyos/ExamplePlugin.ts` exports, which implements the host's `NativePlugin` interface from `../plugins`. With `harmonyos-context = true` its constructor receives the ability's `common.Context`. Every `.ts` file there except `*_test.ts` is copied into the app, so keep test fakes in a subdirectory. A crate of shared native code that several plugins use declares `[package.metadata.leptoskit.native-support]` with `apple-module`, `android = true`, or both. `android-query-actions` declares the intent actions a plugin needs to see other apps; the generated manifest keeps your own queries and permissions.

A plugin with an `android-type` can add `android-source-dependencies = ["shared_android"]` to copy Kotlin from an active direct Cargo dependency. Use the dependency's Rust crate alias, including any rename. The dependency ships its Kotlin in `android/`; the runtime plugin owns the registration and the dependency can be a standalone library with no LeptosKit metadata.

On Android, a plugin that opens a URI needs a query for its scheme as well as its action. Pair them in the plugin's runtime metadata so installed apps with matching intent filters are visible:

```toml
android-query-intents = [
	{ action = "android.intent.action.VIEW", scheme = "solana-wallet" },
]
```

The generated manifest adds the action and scheme together in one `<intent>`. An existing action-only query does not replace this declaration. Your own queries remain in place, including queries for particular hosts or categories.

A plugin whose Kotlin code must run while the app is closed, such as when an alarm fires or the device finishes booting, declares its broadcast receivers:

```toml
android-receivers = [
	{ name = "dev.leptoskit.plugins.androidalarmmanager.AlarmReceiver" },
	{ name = "dev.leptoskit.plugins.androidalarmmanager.AlarmRestoreReceiver", actions = ["android.intent.action.BOOT_COMPLETED"] },
]
```

The generated manifest declares each receiver inside `<application>` with an intent filter for each of its actions. Receivers are unexported unless the entry sets `exported = true`. Android still delivers its own broadcasts, such as `BOOT_COMPLETED`, and the app's explicit intents to an unexported receiver; other apps cannot reach it. A receiver your manifest already declares by name is left as you wrote it.

### Third-party dependencies

A plugin often wraps a library the platform's package managers ship: Firebase on iOS, Google Play's review library on Android. Declare the dependency in the plugin's crate and leptoskit installs it with the platform's own tools; the app never runs a package manager by hand.

On Apple platforms, a Swift Package Manager dependency is declared where Swift expects it: the crate's `Package.swift`. leptoskit copies the package into the app and Swift Package Manager resolves the rest, on both iOS and macOS:

```swift
dependencies: [
    .package(path: "../leptoskit_bridge_ffi"),
    .package(url: "https://github.com/firebase/firebase-ios-sdk.git", from: "12.0.0"),
],
targets: [
    .target(
        name: "LeptosKitMessaging",
        dependencies: [
            .product(name: "LeptosKitBridge", package: "leptoskit_bridge_ffi"),
            .product(name: "FirebaseMessaging", package: "firebase-ios-sdk"),
        ],
        path: "apple"
    )
]
```

A library that ships only as a pod is declared as `apple-pods` instead. leptoskit writes the Podfile, runs `pod install` before every iOS build, and compiles the plugin's Swift into the app target, where the pods are linked, so the plugin's Swift imports them directly. `version` is a CocoaPods requirement and may be omitted:

```toml
apple-pods = [
	{ name = "FirebaseCore", version = "~> 12.0" },
]
```

CocoaPods is needed only while a selected plugin declares pods; `leptoskit doctor` says when it is. Pods are iOS-only — the macOS host builds with Swift Package Manager, which cannot integrate them — so a pods plugin that also runs on macOS must not import its pods there: mark the platform `unavailable` or guard the import with `#if os(iOS)`. And because a pods plugin compiles into the app target rather than its own Swift package, its Swift can import its pods and the bridge but not other Swift packages; split a plugin that needs both.

On Android, `android-dependencies` names Maven libraries the generated Gradle build adds. Each entry is an exact `group:artifact:version` coordinate, never an expression or a range:

```toml
android-dependencies = ["com.google.android.play:review:2.0.2"]
```

A plugin that hands files to other apps declares an Android `FileProvider` with `android-file-providers`. The generated manifest declares each one inside `<application>`, unexported and granting access only through the intents that name a file, with the authority `<application id>.<authority-suffix>`; `paths` names the plugin's `android/res/xml/<paths>.xml`, which the build copies into the app's resources:

```toml
android-file-providers = [
	{ class = "dev.leptoskit.plugins.sharing.SharingFileProvider", authority-suffix = "leptoskit.sharing", paths = "leptoskit_sharing_paths" },
]
```

A provider class your own manifest already declares is left as you wrote it.

A plugin whose library needs other apps visible declares `android-query-packages`, and one whose native sources need manifest entries declares `android-activities`: an `<activity>`, or an `<activity-alias>` with `target-activity`. The health plugin's Health Connect integration is the example: it queries the Health Connect app's package and declares the permission-rationale activity Android 13 and earlier launch, plus the usage alias Android 14 and later show:

```toml
android-query-packages = ["com.google.android.apps.healthdata"]

[[package.metadata.leptoskit.runtime.android-activities]]
name = "dev.leptoskit.plugins.health.HealthPermissionsRationaleActivity"
exported = true
theme = "@android:style/Theme.NoDisplay"
intent-filters = [
	{ actions = ["androidx.health.ACTION_SHOW_PERMISSIONS_RATIONALE"] },
]

[[package.metadata.leptoskit.runtime.android-activities]]
name = "dev.leptoskit.plugins.health.ViewPermissionUsageActivity"
target-activity = "dev.leptoskit.plugins.health.HealthPermissionsRationaleActivity"
exported = true
permission = "android.permission.START_VIEW_PERMISSION_USAGE"
intent-filters = [
	{ actions = ["android.intent.action.VIEW_PERMISSION_USAGE"], categories = ["android.intent.category.HEALTH_PERMISSIONS"] },
]
```

The generated manifest keeps anything the app declares itself under the same name, so an app can replace a generated activity by declaring its own with the same intent filter. Names are validated down to the characters Android uses, because they are written into XML verbatim.

On iOS, `apple-entitlements` names entitlement keys the app is signed with, each set to `true`, such as the health plugin's `com.apple.developer.healthkit` and `com.apple.developer.healthkit.background-delivery`. The CLI writes them into `.leptoskit/ios/App.entitlements` and signs the app with it while a selected plugin needs one; selecting none removes the file again. Entitlement keys don't carry values here; a plugin needing a value-shaped entitlement still needs the app to extend the file itself.

### Per-platform registration

A plugin often has a Swift and a Kotlin implementation for phones and a Rust one for the desktop. Say which platform uses which in a table named after the platform:

```toml
[package.metadata.leptoskit.runtime]
name = "clipboard"
apple-module = "LeptosKitClipboard"
apple-type = "ClipboardPlugin"
android-type = "dev.leptoskit.plugins.clipboard.ClipboardPlugin"
android-context = true

[package.metadata.leptoskit.runtime.windows]
rust-factory = "desktop::from_context"

[package.metadata.leptoskit.runtime.linux]
rust-factory = "desktop::from_context"
```

The tables are `ios`, `macos`, `android`, `harmonyos`, `windows`, `linux`, and `tui` (the terminal). Each takes `rust-type` or `rust-factory`, with `rust-worker`, `rust-main-thread`, `rust-async`, `rust-context`, or `experimental` as in the shared fields, or only `unavailable = true`, which says the platform doesn't have the service at all: the plugin is left out there without a warning. Any other key or table name is an error.

An async plugin whose options switch on code that is costly to build can name a Cargo feature of its crate for an option with `option-features`. `leptoskit build` turns the feature on only for apps whose `[native.plugin-options.<name>]` table sets that option, and stops with an error when the crate has no such feature. The `xr` plugin uses it so that only apps that ship a depth model compile the code that runs it:

```toml
[package.metadata.leptoskit.runtime]
name = "xr"
rust-factory = "host::from_context"
rust-async = true
option-features = { depth-model = "depth-estimation" }
```

An async plugin whose factory can't start without some options lists them in `required-options`. `leptoskit build` stops when the app's `[native.plugin-options.<name>]` table leaves one out, or sets it to an empty string, list, or table, instead of building an app that stops at launch when the factory rejects its options. The `websocket` plugin needs the origins it may connect to:

```toml
[package.metadata.leptoskit.runtime]
name = "websocket"
rust-factory = "from_config"
rust-async = true
required-options = ["origins"]
```

If a plugin's factory or installation still fails when the app starts, the app's error names the plugin, such as ``register plugin `websocket`: InvalidArgument``.

With `rust-context = true`, the factory receives `&leptoskit_bridge::AppContext` instead of the two directory paths. Besides `data_dir` and `cache_dir`, its `platform()` lends the host's native handle: on Android, `android_handles()` returns the `JavaVM` and the app's `Context`; on iOS and macOS, `apple_presentation_owner()` and `apple_attached_owner()` return the app's view controller while it's on screen. With `rust-main-thread = true`, calls run on the platform's UI thread instead of a background worker, which UIKit, AppKit, and most Android UI APIs require. With `experimental = true`, the registration is used only when `leptoskit.toml` sets `native.experimental-rust-plugins = true`; otherwise the build uses the plugin's Swift or Kotlin implementation on that platform.

For each platform, the CLI uses the first of these that the plugin declares:

1. the platform's table;
2. the shared `rust-type` or `rust-factory`, which apply to every platform;
3. the platform's native handler: `apple-type` on iOS and macOS, `android-type` on Android, `harmonyos-type` on HarmonyOS.

If the platform's app can't run the Rust handler, for example a worker plugin on HarmonyOS, the native handler is used when there is one. Otherwise the plugin is [left out with a warning](#plugins-a-platform-cant-run). A plugin with an app-owned service can't declare Rust handlers in platform tables.

An async factory takes the options as a `&str` of JSON and returns `Result<Plugin, leptoskit_bridge::Error>`; it must reject invalid options before starting any I/O. A blocking factory returns `Result<impl Plugin + Send, Error>`. Cancelling a queued call means it never runs, but a call already inside the operating system may still finish, so cancellation doesn't undo side effects.

Plugins that present UI, such as the document picker, declare `apple-context = true` and receive a `NativePluginContext` that weakly references the UIKit or AppKit object that owns them. On Android, the generated activity implements `NativeActivityResultHost`, which routes results from other activities back to the right request, even across activity recreation. The generated Android manifest also handles orientation, screen-size, and screen-layout changes itself, so rotating the phone or folding a foldable resizes your app instead of restarting it. A custom host has to provide all three.

## Code push in the generated apps

The iOS and Android hosts can replace your app's WebAssembly over the air. The host itself, the interpreter, the widgets, and the plugins only change through a store release. The generated macOS, Windows, and Linux apps don't check for updates yet.

Turn it on in `leptoskit.toml`:

```toml
[native]
update_contract = "mobile-v1"

[codepush]
enabled = true
server = "https://updates.example.com"
channel = "production"
public_keys = ["<hex public key from leptoskit codepush keygen>"]
```

Then build, sign, and publish a release for each platform:

```sh
leptoskit native bundle --target ios --out dist/ios
leptoskit codepush release --from dist/ios --platform ios --channel production --signing-key ~/.config/leptoskit/codepush.key
leptoskit codepush publish --platform ios --endpoint https://s3.us-west-004.backblazeb2.com --bucket my-app-updates
```

`native bundle --out bundle` writes `app.wasm` and `runtime.json` inside `bundle/`, with `bundle.capabilities.json` beside that directory. `runtime.json` is signed inside the release: it names the host interface, the update contract, the plugins the release needs, and its required and optional capabilities, and the exact guest and plugin protocol versions. `capabilities.json` is the resolved host descriptor for the destination, with the capability states and a stable SHA-256 digest; it is build output for diagnostics and documentation, never a guest claim. Each platform builds its own bundle, because each turns on its own platform feature and per-platform files. The contract gets the platform appended, such as `mobile-v1/ios`, so an iOS host refuses an Android release. [Code push](../guide/05-code-push.md) covers keys, hosting, and publishing.

The store build carries a first copy of your app, `app.lkb`, with the trusted keys and server in `codepush.json`. When code push is on, the host shows an update bar above your app:

1. **Check for update** downloads the newest release in the background. The host checks its signature, app, channel, and version, and verifies that the signed `runtime.json` matches its own interface, plugins, and required capability contract. Any release whose requirements the installed host does not satisfy is rejected before it is stored. The iOS and Android update control explains which checks ran before you activate it. Nothing runs yet.
2. **Activate update** starts the new release next to the current one. It is a trial until it has drawn its first screen and survived a moment on the UI thread; then the host switches to it.
3. If the trial crashes, the host keeps the current release and refuses that release from then on. If the app is killed during a trial, or the trial never draws, the next launch goes back to the last good release.
4. Every launch verifies the release's signature again, and works offline. If the downloaded release can't be read any more, the host runs the copy it shipped with, but still refuses any release at or below the newest one it confirmed. A new store build replaces every earlier download.

With [`codepush.provenance`](../guide/05-code-push.md#requiring-source-approvals) set, `codepush.json` carries that policy too. **Check for update** then also requires enough independent source approvals before it downloads anything, and every launch checks the stored approvals again.

### Quiet updates

A `codepush.json` that also carries a release `track` object turns the update bar off on iOS and Android. Updates then install only when the app starts from scratch:

- Each launch picks one release and keeps it for the life of the process. Rotating the phone, switching to dark mode, reopening a scene, or returning from the background never swaps the code that is running, so nothing the user is typing, buying, signing in to, or capturing is interrupted.
- Once that release has drawn its first screen and been confirmed, the host checks once in the background, off the UI thread. It downloads, verifies and stores an eligible release. At the next cold start the host checks the signed rollout and any outstanding work again before trying the release. If its first screen fails, the host goes back to the working release.
- The host checks the downloaded bundle and its signed rollout before showing **Update downloaded.** It hides the card during protected work, while a snooze applies, or when it cannot verify eligibility. Returning to the app checks local eligibility again without another download or using up the app's one-time save or store prompt.
- The card uses the system's colours and text size, never takes focus, and requests one screen reader announcement per process. **Dismiss** hides that bundle across windows and restarts. It leaves the download in place. The app never restarts itself or locks the user out.
- Nothing is shown when a check finds nothing or fails; the reason goes to the [log](../guide/37-reading-logs.md). If the update store can't be opened, the app runs the copy it shipped with.

The `track` object turns this on only when `enabled` is `true`. A configuration with `enabled` alone keeps the update bar described above.

#### Protect edits and operations

If a user starts a payment, a cold start must leave them on the working release until you can reconcile it. On iOS and Android a Wasm app with the `guest` feature uses `leptoskit::guest::rollout`. The generated host registers this capability before starting the guest. The app decides which work needs protection and explicitly marks each start as sensitive or ordinary.

For example, ask once for admission when the user confirms a payment. Keep the token with that payment until it settles. Here `payments` is the app's own coordinator.

```rust
use leptoskit::guest::rollout::{self, Admission, Connectivity, Work};

let connection = Connectivity::Online;
match rollout::begin(Work::InFlight, true, connection).await {
    Ok(Admission::Disabled) => payments.continue_if_requested(),
    Ok(Admission::Granted { token, .. }) => payments.continue_if_requested_with(token),
    Ok(Admission::Denied(decision)) => payments.show_update_options(decision),
    Err(error) => payments.show_retry(error),
}
```

Legacy and development configurations on these hosts answer `Disabled`. An older shell missing this capability returns `Error::Unavailable`. Treat errors as a failed check. Keep a new sensitive operation pending until the user retries. Never retry the side effect on a wake, resume or late reply.

Use `Work::Unsaved` for edits. After saving or settling, call `rollout::complete(&token, connection).await` once per token. The update hold can survive cancellation or a crash even if the app never received a token. Old tokens expire on restart. Check durable records for earlier payments instead of sending them again.

Once all active tokens have settled, **capture a receipt before reconciling all windows**. Capture leaves the hold in place and cannot authorize a payment. Here the app's `reconcile_and_save_all` checks earlier payments and saves every draft, even if capture failed.

```rust
let capture = rollout::capture_recovery().await;
payments.reconcile_and_save_all().await?;
if let rollout::RecoveryCapture::Captured(receipt) = capture? {
    let reply = rollout::saved_or_recovered_with(receipt, connection).await?;
    if let rollout::Observation::Enabled(_) = reply {
        payments.mark_recovery_confirmed();
    }
}
```

An explicit `RecoveryCapture::Disabled` means protection is off. An older host without the method can return `Error::Unavailable`. Only `Observation::Enabled(_)` confirms acknowledgement. Never fall back to `rollout::saved_or_recovered(connection).await` on failure.

A new capture, grant, acknowledgement or launch invalidates the receipt, **even if the newly granted work has already finished**. Capture again and repeat reconciliation before confirming. The older `saved_or_recovered` call is safe only when a single owner prevents new grants throughout reconciliation and acknowledgement.

On resume, use `rollout::observe(rollout::Point::Running, connection).await` for a fresh decision. Choose `Point::SafePoint` at a natural break. `Observation::Enabled(None)` means the host has no signed offer yet. `rollout::snooze_until(unix_seconds).await` defers optional interruptions, subject to the signed deadline.

#### Using the native host directly

Native code can use `LeptosKitApplicationController.rollout` on iOS or `LeptosKitApplicationView.rollout` on Android after launch. Both are absent for legacy and development hosts.

The same serial worker handles observations, snoozes and blocking downloads. A reply can wait behind a download. Keep the UI responsive and let the user cancel while waiting. Save local drafts independently as the user types. The host stores a hold on updates, never your draft or payment details. Start no protected side effects until a successful reply supplies a token and you have checked that the user still wants the operation. If they cancelled, reconcile the unused token without starting the operation.

On iOS, wait for a token before starting the operation. In this example, cancelling the payment cancels the Swift task. Keep the token in your payment coordinator until settlement or reconciliation succeeds.

```swift
guard let rollout = controller.rollout else { return }
let start = try await rollout.observeRollout(.inFlight(sensitive: true), connectivity: .online)
guard let token = start.token else { return }
if !Task.isCancelled {
    try await settlePaymentAndSaveReceipt()
}
_ = try await rollout.observeRollout(.completed(token: token), connectivity: .online)
```

On Android, `rollout.observeRollout(RolloutWork.InFlight(sensitive = true), RolloutConnectivity.ONLINE) { result -> … }` delivers a `Result<RolloutObservation>` on the main thread. Wait for a successful result with a token. After settlement, send `RolloutWork.Completed(token)`. Use `Unsaved` for edits on either platform. Each start gets its own token even when several windows share the same installer.

After completing all active tokens, capture a receipt before reconciling every window and earlier session. Always pass offline connectivity for capture. The returned `token` is a single-use receipt that cannot authorize work. After saving all drafts and reconciling payments, acknowledge with the current connectivity.

- In Swift, unwrap `token` from `try await rollout.observeRollout(.captureRecovery, connectivity: .offline)`. Confirm with `try await rollout.observeRollout(.acknowledgeRecovery(receipt: receipt), connectivity: connection)`.
- In Kotlin, read `result.getOrNull()?.token` in `rollout.observeRollout(RolloutWork.CaptureRecovery, RolloutConnectivity.OFFLINE) { result -> … }`. Confirm with `rollout.observeRollout(RolloutWork.AcknowledgeRecovery(receipt), connection) { result -> … }`.

If capture fails or the receipt is missing, keep saving but skip acknowledgement. A grant in another window invalidates the receipt even after that work finishes. Capture again and repeat reconciliation. Never acknowledge automatically at startup. Reserve `.savedOrRecovered` and `RolloutWork.SavedOrRecovered` for a single owner that prevents new grants throughout saving and acknowledgement.

Observe `running` for a passive check or `safePoint` at a natural break. An absent decision means no signed offer yet. A grace deadline uses Unix seconds. After the deadline, a restricted start gets no token for **new sensitive operations only**. Keep reading, saving, finishing existing work and recovery available, even on errors. Supply `offline` when disconnected and `online` when connected. Use `storeAvailable` only after confirming a suitable store build for this installation. Offer a store link on a user tap. A recovery action keeps retry available. Only show an invitation when `prompt` is true.

Use `snoozeRollout` with a Unix second to defer optional interruptions, or zero to cancel. A signed security deadline takes precedence. An `activate` decision only means the release is eligible for a later cold start.

Release builds only reach `https://` servers; debug builds can use a local `http://` server with `codepush.allow_http = true`. Downloads follow no redirects, are capped at 32 MiB, and time out after 15 seconds to connect, 30 seconds to respond, and 10 minutes in total. If the update store fails, the host runs the copy it shipped with and says updates are unavailable.

Code push protects startup only: a release that draws its first screen and fails later is not rolled back automatically. With the update bar, updates are checked only when the user taps the button; with quiet updates, once per launch. `codepush.mandatory` isn't read yet, and a quiet host never forces an update or asks the user to act. A release that needs a new plugin, permission, or host interface needs a store release with a new `update_contract`. The new store build rewrites its host descriptor; the next release's signed requirements are checked against it. Store review rules still apply to what a download changes.

## HarmonyOS

HarmonyOS uses its own starter, with `guest/` and `hosts/harmonyos/` instead of the layout above: `leptoskit new my_app --platform harmonyos`. `leptoskit native build harmonyos` produces an arm64 HAP, and `harmonyos-x86_64` builds for x86-64 emulators. See [HarmonyOS](harmonyos.md).
