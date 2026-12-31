# Shared platform detection, extension surfaces, and store publishing blocks

Edit these blocks, then run `mdt update` (`devenv shell docs:update`).

<!-- {@targetDetectionSummary} -->
Query the active platform at runtime with `leptoskit::target` (or compile-time `#[cfg(feature = "...")]` emitted by `leptoskit_build::platforms()`):

- **`TargetPlatform` variants & helpers:** `Web`, `Ios`, `Android`, `Macos`, `Windows`, `Linux`, `Tui`, `Extension`, `Harmonyos`, `Quest`, `Watchos`, `Wearos`, with `is_mobile()`, `is_desktop()`, `is_web()`, `is_native()`, `is_apple()`, `is_macos()`, `is_windows()`, `is_linux()`.
- **`PlatformCapabilities` helpers:** `PlatformCapabilities::current()` with `is_supported(cap)`, `is_available(cap)`, `support(cap)`, `supported_capabilities()`, `available_capabilities()`.
- **Declarative branching:** use `PlatformSwitch` to pick per-platform trees cleanly without sprinkling `#[cfg]` across shared UI modules.
- **Build-time target files:** place platform-specific code in `*.web.rs`, `*.ios.rs`, `*.android.rs`, `*.macos.rs`, `*.windows.rs`, `*.linux.rs`, `*.native.rs`, or `*.tui.rs` via `platform_module!`.
<!-- {/targetDetectionSummary} -->

<!-- {@extensionSurfaces} -->
| Surface | Entry point | Notes |
| --- | --- | --- |
| `popup` | Toolbar icon click | Bounded popover UI; renders with `leptoskit_web` |
| `side_panel` | Persistent browser side panel | Chrome Side Panel API / Firefox Sidebar Action |
| `options` | Extension settings page | Full-tab or embedded options UI |
| `new_tab` | New tab override | Replaces browser new-tab page |
| `content_scripts` | Injected into matched pages | Runs inside an isolated Shadow DOM container |
| `background` | Service worker / event page | Handles alarms, messaging, and storage without a visible window |
<!-- {/extensionSurfaces} -->

<!-- {@publishingTwoHalves} -->
`lk publish` separates **artifact upload** from **store submission**:

1. **Upload (automated by CLI):** builds the signed release artifact, validates store metadata/icons/screenshots, uploads it to the store API (App Store Connect, Google Play, Meta Horizon, Solana dApp Store, Chrome Web Store, Firefox Add-ons, Edge Add-ons), and writes a machine-readable `next-steps.json` describing what remains.
2. **Submit (human or explicit approval):** review screenshots, privacy declarations, and release notes in the store dashboard (or pass `--submit` where supported) before releasing to end users.
<!-- {/publishingTwoHalves} -->

<!-- {@releaseSigningEnvVars} -->
| Platform | Environment variables |
| --- | --- |
| **Android** | `LEPTOSKIT_ANDROID_KEYSTORE` (base64 or path), `LEPTOSKIT_ANDROID_KEYSTORE_PASSWORD`, `LEPTOSKIT_ANDROID_KEY_ALIAS`, `LEPTOSKIT_ANDROID_KEY_PASSWORD` |
| **iOS** | `LEPTOSKIT_IOS_CERTIFICATE_P12`, `LEPTOSKIT_IOS_CERTIFICATE_PASSWORD`, `LEPTOSKIT_IOS_PROVISIONING_PROFILE`, `LEPTOSKIT_IOS_TEAM_ID` |
| **macOS** | `LEPTOSKIT_MACOS_CERTIFICATE_P12`, `LEPTOSKIT_MACOS_CERTIFICATE_PASSWORD`, `LEPTOSKIT_MACOS_NOTARY_KEY`, `LEPTOSKIT_MACOS_NOTARY_KEY_ID`, `LEPTOSKIT_MACOS_NOTARY_ISSUER` |
| **Code Push** | `LEPTOSKIT_CODEPUSH_SIGNING_KEY` (publisher Ed25519 key pinned in `codepush.public_keys`), `LEPTOSKIT_CODEPUSH_APPROVER_KEY` (independent reviewer key pinned in `codepush.provenance.approvers`) |
| **Desktop Auto-Updater** | `LEPTOSKIT_UPDATER_SIGNING_KEY` (Ed25519 signing key pinned in `[updater].public_keys` for `lk updater release`; required by default on macOS and Windows, optional on Linux) |
<!-- {/releaseSigningEnvVars} -->
