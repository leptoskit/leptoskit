---
"leptoskit_config": patch
---

# Project publish stores per named target

Validate every configured `[publish]` store against the root `app.platforms`, then keep only stores supported by the selected target's platform when resolving a named target. Multi-target apps no longer reject stores for other platforms, while invalid or incompatible root stores still fail validation.
