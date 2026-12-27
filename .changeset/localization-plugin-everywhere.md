---
"leptoskit_plugin_localization": minor
---

# Find the user's language in every generated app

The generated Windows, terminal, and HarmonyOS apps now register the `localization` plugin, so `Localization::new()` works there as it does on iOS, Android, macOS, and Linux. HarmonyOS reports the language the user chose for the app, then the system's languages, with the time zone, 24-hour clock, and first day of the week. No app changes are needed beyond listing `localization` in `native.plugins`.
