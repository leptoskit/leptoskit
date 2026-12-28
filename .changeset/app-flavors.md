---
"leptoskit_config": minor
"leptoskit_cli": minor
---

# Add app flavors for side-by-side staging and production builds

Add `app.display_name`, `[env]` (public build-time values), and `[flavors.<name>]` overlays in `leptoskit.toml`, selected with `--flavor <name>` (alias `--flavour`) or `LEPTOSKIT_FLAVOR`. Flavors derive distinct package IDs, display names, and code push channels, isolate output under `.leptoskit/flavors/<name>/dist` so production `dist/` stays clean, filter `[publish]` store tables when the package ID changes, pass `run --profile <flavor>` to Monosecret when declared, apply display names and bundle IDs across native/extension hosts (using a Gradle init script on Android), and refuse server/remote-build commands, host scaffolding, and HarmonyOS with an active flavor.
