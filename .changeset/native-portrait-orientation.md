---
"leptoskit_cli": patch
"leptoskit_config": patch
---

# Launch iOS and Android apps in upright portrait

Set `orientation = "portrait"` under `[native]` to request upright portrait in the generated Android launcher manifest and the iOS app's supported orientations for iPhone and iPad. The setting also works with app-owned native wrappers and takes effect when you rebuild the native app. On iPad it requests full-screen compatibility. Omit the setting to use the host's current orientation declarations.
