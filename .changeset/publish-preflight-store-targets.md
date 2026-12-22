---
"leptoskit_cli": minor
"leptoskit_config": minor
---

# Preflight Mac App Store, Microsoft Store and AppGallery

Add preflight-only `[publish.mac_app_store]`, `[publish.microsoft_store]`, and `[publish.appgallery]` tables and check them with `lk publish --preflight`, reporting them in `preflight_only`. These store names require `--preflight`. To submit a signed package for a sandboxed Mac app, use the separate `lk publish apple --platform macos` command.
