---
"leptoskit_l10n": minor
"leptoskit_l10n_codegen": patch
"leptoskit": minor
---

# Start a native app in the user's language

`leptoskit_l10n::native_locales()` asks the device for the user's languages in a native app, as `browser_locales()` does in the browser, and `L10n::set_preferred_locales` switches to the best one. It needs the `localization` runtime plugin and the crate's `native` feature, which `leptoskit`'s `guest` feature turns on. A message can no longer be named `setPreferredLocales`.
