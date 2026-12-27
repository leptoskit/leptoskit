---
"leptoskit_cli": minor
---

# Package a sandboxed macOS app for App Store Connect

Use `lk native build macos --release --unsigned --build-number` with a fixed build number, then `lk native package-mac-app-store` to sign a single-executable app and create a verified installer for separate upload. The command requires reviewed sandbox entitlements, a matching distribution profile and both Mac App Store signing identities.
