---
"leptoskit_cli": minor
"leptoskit_plugin_location": minor
---

# Opt-in foreground-only mode for the location plugin

Apps that only need location while they are in use can now opt in to foreground-only host generation under `[native.plugin-options.location]`:

```toml
[native]
plugins = ["location"]

[native.plugin-options.location]
foreground-only = true
```

When `foreground-only = true` is set, the iOS host requires only `NSLocationWhenInUseUsageDescription` and does not add `location` to `UIBackgroundModes`, and the Android manifest omits `ACCESS_BACKGROUND_LOCATION` and `FOREGROUND_SERVICE_LOCATION` (keeping only `ACCESS_COARSE_LOCATION` and `ACCESS_FINE_LOCATION`). At runtime in a foreground-only host, `request_background_permission` and `start_updates` with `background: true` return `Unavailable` explicitly instead of silently doing nothing or raising an OS exception, while all foreground permission, fix, and update paths work unchanged.

When the setting is omitted (or `foreground-only = false`), generated output and runtime behaviour stay unchanged.
