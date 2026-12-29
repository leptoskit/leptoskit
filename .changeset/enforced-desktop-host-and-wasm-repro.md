---
leptoskit_codepush: minor
leptoskit_wasm: minor
leptoskit_gtk: minor
leptoskit_extension: minor
leptoskit_cli: minor
---

Add enforced native/desktop host verification, containerized reproducible Wasm guest builds, and out-of-page browser extension verification:

- Explicit fail-closed `GuestVerificationMachine`, immutable `HostVerificationStatus`, `AllowedPluginsPolicy`, and `wasm32`-compatible `BrowserVerifier` in `leptoskit_codepush::verify`.
- Host-owned `PluginPolicy` allowlist enforced inside `leptoskit_wasm` (`resolve` and `submit`) and automatically preserved across `WasmHost::replace_guest` code-push updates.
- Verified desktop code push unlocked in `leptoskit_cli` (`rust_desktop`) when `[codepush.provenance]` is valid, emitting host-owned provenance pins and `PluginPolicy` enforcement into generated `registrant.rs`, plus host-owned GTK4 verification chrome in `leptoskit_gtk::verification`.
- Containerized offline double-build Wasm guest builder `lk verify guest-build` for reproducible `wasm32-unknown-unknown` bundles.
- Out-of-page verification badge and report helper in `leptoskit_extension::verify`.
