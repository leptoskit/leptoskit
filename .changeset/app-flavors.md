---
"leptoskit_config": minor
"leptoskit_cli": minor
---

# Add app flavors for side-by-side staging and production builds

Add `app.display_name`, `[env]` (public build-time values), and `[flavors.<name>]` overlays in `leptoskit.toml`, selected with `--flavor <name>` (alias `--flavour`) or `LEPTOSKIT_FLAVOR`. Flavors derive distinct package IDs, display names, code push channels, and isolated output/artifact directories, filter `[publish]` store tables when the package ID changes, pass `--profile <flavor>` to Monosecret when declared, apply display names and bundle IDs across native/extension hosts (using a Gradle init script on Android), and refuse server/remote-build commands with an active flavor.
