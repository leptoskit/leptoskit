<h1 align="center">leptoskit_plugin_location</h1>

<p align="center">
  <strong>leptoskit_plugin_location</strong> is the leptoskit plugin for location permissions, cancellable bounded fixes and continuous background updates through CoreLocation, Android LocationManager, or browser Geolocation.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_plugin_location"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_plugin_location"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_plugin_location"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_plugin_location.svg"></a>
  <a href="https://docs.rs/leptoskit_plugin_location"><img alt="docs.rs" src="https://docs.rs/leptoskit_plugin_location/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

Foreground and background location acquisition using Apple CoreLocation, Android LocationManager, and browser Geolocation. Add this crate directly and select `location` in `native.plugins` for automatic registration. Apple supports iOS and macOS; there is no Windows/Linux location backend yet.

`permission` only queries. `request_permission(precise)` is a separate, intentional action; native reads never open a permission dialog. Android requests coarse and fine together when precise is requested, and accurately reports an approximate-only grant. iOS requests When In Use authorization and reports reduced/full accuracy without silently requesting temporary precise access. Browsers cannot expose the same accuracy permission distinction.

`request_background_permission` upgrades that grant for continuous background use: iOS asks for "Always" on top of "When In Use", and Android 10 and later ask for `ACCESS_BACKGROUND_LOCATION` as its own step after the foreground grant, exactly as the platform requires. Earlier Android versions grant background access implicitly with the foreground grant and the call just reports it. Calling it before the foreground grant fails; the reply reports the background scope on its own, so a denied background with a granted foreground reads as `Denied` plus an unknown accuracy.

Apps own their permission declarations. By default the plugin supports both foreground and background location: iOS requires nonempty `NSLocationWhenInUseUsageDescription` and `NSLocationAlwaysAndWhenInUseUsageDescription` strings in `ios/Info.plist` and merges `location` into `UIBackgroundModes`; Android declares `ACCESS_COARSE_LOCATION`, `ACCESS_FINE_LOCATION`, `ACCESS_BACKGROUND_LOCATION`, and `FOREGROUND_SERVICE_LOCATION`; macOS uses `NSLocationUsageDescription` (and the location entitlement when sandboxed). The runtime validates declarations before requesting access.

If your app only uses location while it is in the foreground, opt in to foreground-only mode in `leptoskit.toml`:

```toml
[native]
plugins = ["location"]

[native.plugin-options.location]
foreground-only = true
```

With `foreground-only = true`, the generated iOS host requires only `NSLocationWhenInUseUsageDescription` and does not add `location` to `UIBackgroundModes`, and the generated Android manifest declares only `ACCESS_COARSE_LOCATION` and `ACCESS_FINE_LOCATION` (omitting `ACCESS_BACKGROUND_LOCATION` and `FOREGROUND_SERVICE_LOCATION`). macOS keeps using `NSLocationUsageDescription`. In a foreground-only host, `request_background_permission` and `start_updates` with `background: true` return `Unavailable` instead of prompting or raising an OS exception, while `permission`, `request_permission`, `current`, `next`, and foreground `start_updates` behave unchanged. Leaving `[native.plugin-options.location]` out, or setting `foreground-only = false`, keeps the default foreground-and-background behaviour.

`current(Options::new(high_accuracy, timeout_ms, maximum_age_ms)?)` obtains a bounded fix. Timeouts are 1–120,000ms, cache tolerance is 0–3,600,000ms, and zero cache tolerance requires a fresh timestamp. High accuracy is a hint, not a guarantee of precision. `next(options, previous_timestamp_ms)` waits for a strictly newer fix; repeated calls provide a demand-driven foreground watch. One request is allowed at a time. Cancellation, completion, close, and native backgrounding stop updates, release listeners, and cancel timers. This is not a lossless path recorder, geofencing API, or compass.

For a constant stream, `start_updates(UpdateOptions)` starts continuous updates: an accuracy request (best, navigation or balanced), a distance filter in metres, an interval hint in milliseconds, a background flag, and iOS's automatic-pause and background-indicator settings. Android background updates require the `background` plugin's location-typed foreground service (bit 3 of its service-type mask) to be running, and `start_updates(background: true)` fails with a clear error without it; the stream also requires the platform's location permission. iOS background updates require the "Always" grant and the `location` background mode, which the registry adds. `stop_updates` stops every source; fixes already buffered stay buffered.

`next_updates` is a cancellable wait that returns one batch: the fixes buffered since the last call, oldest first, and a `dropped` count of fixes the bounded native buffer discarded (capacity 64) when it was full. The wait is single-flight: a second concurrent caller gets `Busy`. A batch with no fixes means no source is running and nothing is buffered, so the stream has ended. Dropping the future abandons the wait without losing buffered fixes.

iOS also offers two low-power sources that feed the same buffer: `start_visits` buffers each visit as a fix at its coordinate timestamped at arrival, plus one at departure once the visit ends, and `start_significant_changes` starts significant-change monitoring. Both are `Unavailable` on Android, macOS and the browser. Significant changes can relaunch a killed app: after a relaunch, the app must call `start_significant_changes` and `start_updates` again at startup — the plugin cannot resume them itself — and iOS then delivers the event that woke the app to the new listener.

Android measures fix freshness with its monotonic elapsed-time clock, so changing the wall clock cannot make a stale cached fix appear fresh. The explicit `next` cursor remains a Unix timestamp on every platform; after a wall-clock rollback it may time out until timestamps exceed the cursor. Call `current` to establish a new cursor in that case.

Native reads recheck authorization before delivering coordinates. Revocation or a precise-to-approximate downgrade ends the pending read with `PermissionDenied`, so an already queued precise fix cannot escape under the reduced grant. Query permission and retry to start a new read under the current scope.

Fixes carry Unix milliseconds, latitude/longitude in degrees, horizontal accuracy in metres, and optional altitude, vertical accuracy, course, speed, provider, and simulated-source information. Unknown values remain `None`/Unknown. Vertical altitude datum and accuracy semantics remain platform-specific. Coordinates are never synthesized from zero values or unrelated data. `LocationError::TimedOut` is distinct from bridge permission/unavailable errors.

Browser operation requires a secure visible document. Reads first query Geolocation permission and reject any state other than granted. That query and acquisition are not atomic: revoking permission between them can still cause browser-controlled permission UI. An absolute no-prompt guarantee is unavailable on the web. Explicit `request_permission` uses a browser geolocation watch bounded to 30 seconds because browsers have no standalone permission-request API; the obtained fix is discarded. If that deadline expires, the request returns `Unavailable` without starting another permission query. Permission may still have changed, and callers can query it separately. Browser watches clear on drop and page hiding. Permission/Permissions-Policy denial is not bypassed. The browser has no continuous-update methods; it keeps the foreground reads above.

The wire protocol uses methods 0 permission, 1 request permission, 2 current, and 3 newer fix. Options are three little-endian u32s: high-accuracy boolean, timeout, maximum age. Method 3 appends a finite nonnegative f64 previous timestamp. Permission replies are two u32s (status, accuracy scope). Acquisition replies start with u32 0 plus an 80-byte fix, or u32 1 for timeout. Fixes contain optional-presence bits, provider, simulated tri-state, a reserved zero u32, then eight f64s. Rust validates lengths, flags, finite values, coordinates, and optional-value ranges. Method 4 requests background permission with an empty payload and replies with the background scope. Method 5 starts updates with six little-endian fields: accuracy u32 (best 0, navigation 1, balanced 2), distance filter f64 (0–10,000m), interval u32 (1–3,600,000ms) and three boolean u32s: background, iOS automatic pausing, iOS background indicator. Method 6 stops updates, method 7 waits for one batch — a u32 drop count, a u32 record count, then that many 80-byte fix records, at most 64 — and methods 8 and 9 start iOS visits and significant-change monitoring with empty payloads. An empty batch means the stream has ended.

Tests use synthetic coordinates, mocked browser hardware, and codec fixtures. They do not request or read the developer's actual location. Physical GPS, OS permission prompts, precision reduction, and moving-device behavior need separate device acceptance testing.

References: [Apple CLLocationManager](https://developer.apple.com/documentation/corelocation/cllocationmanager), [Android LocationManager](https://developer.android.com/reference/android/location/LocationManager), [W3C Geolocation](https://www.w3.org/TR/geolocation/).

## How it fits

<!-- {=p_locationSummary} -->

Add `leptoskit_plugin_location` as a direct dependency and select the `location` plugin in `native.plugins`; supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and terminal hosts automatically register it where it has a Rust implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require explicit registration in a custom host. Guests enable the `guest` feature and reuse `guest::Location` rather than resolving the plugin on every call. Native reads never prompt; request permission as a separate, intentional action, and the app supplies its usage descriptions and manifest permissions. Continuous updates run through `start_updates` with an accuracy request, distance filter and interval, buffered into a bounded batch stream by `next_updates`; background updates need the `background` plugin's location-typed foreground service on Android and the "Always" grant on iOS.

<!-- {/p_locationSummary} -->

## Use it

```toml
# In a native host, select `location` in `native.plugins`.
[dependencies]
leptoskit_plugin_location = { version = "0.5.2", features = ["guest"] }
```

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_plugin_location)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
- [Plugin inventory](https://leptoskit.dev/docs/platforms/plugin-inventory.html)
