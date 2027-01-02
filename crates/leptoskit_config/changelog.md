# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Android push needs no Firebase project

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1976](https://github.com/leptoskit/leptoskit/pull/1976)

An Android app gets pushes with `[native.android] push = true` alone. Without Firebase settings, the generated app takes them through Google Play services, as Chrome does, and `native::enroll` asks the notifications service for the key it needs. App code doesn't change. Before, a build with no Firebase settings stopped with an error.

When Google drops a phone's address, `native::reconcile` replaces it at the next launch and removes the old one. It learns that from the new `push_endpoint_summary` query, which answers one of a person's own devices.

A send's `android` options reach these phones too: the channel, color, icon, and tag. An image isn't shown, and silent data messages don't arrive.

The service needs Web Push set up, which LeptosKit Cloud does by itself. The phone needs Google Play services, and Google documents this route for browsers only, so keep the inbox as the place where every notification can be found. An app with Firebase settings works as before.

#### Android push needs no google-services.json

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1964](https://github.com/leptoskit/leptoskit/pull/1964)

An Android app that takes push had to carry a `google-services.json` from the Firebase console. The three values it needs can now go in `leptoskit.toml`:

```toml
[native.android]
push = true

[native.android.firebase]
project-id = "my-app-1a2b3"
app-id = "1:123456789012:android:0a1b2c3d4e5f"
api-key = "<your project's Android API key>"
```

None of them is a secret, and a flavor with its own package ID can set its own `app-id`. A value that Firebase never issues, such as an iOS app's id, stops the build and says which one it is.

An app that has the file keeps working without a change. With both the file and the table, the build stops and asks you to keep one.

- **Add your own commands to an app CLI.** Set `commands` under `[cli]` in `leptoskit.toml` to the directory of a crate that exports a clap `Commands` enum. `lk cli generate` builds those commands into the same program as the ones generated from your RPCs. They run without a server or a sign-in, and appear in help, shell completions and snapshots. A name or flag that clashes with a generated one stops the build. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1538](https://github.com/leptoskit/leptoskit/pull/1538)

#### Build staging and production apps from one project

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1787](https://github.com/leptoskit/leptoskit/pull/1787)

Write the parts of `leptoskit.toml` that differ again under `[flavors.staging]`, and `lk build --flavor staging` builds a second app that installs next to the production one. It gets its own package id, name ("Water Staging") and code push channel without further settings, and can have its own icon, endpoints and stores. Its web build goes to `.leptoskit/flavors/staging/dist`, so it never mixes with production's `dist`.

Two new settings help here and work without flavors too: `app.display_name` is the name people see, and `[env]` holds public values that are compiled into the app and read with `env!`. `lk dev` uses `[flavors.dev]` when there is one. Commands for servers and HarmonyOS builds refuse a flavor.

- **Choose crash reporting and usage analytics per Cloud project.** Organisation owners can approve or stop each stream in project settings or apply `[cloud.analytics]` and `[cloud.crashes]` with `lk cloud project collection`. New projects suggest both choices and wait for confirmation. Existing projects stay off. Usage events expire after 90 days by default. The managed collector counts events without charging, and crash reporting stays free on every plan. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1985](https://github.com/leptoskit/leptoskit/pull/1985)

#### Add platform-witnessed verifiable deployments for LeptosKit Cloud.

These are the parts: LeptosKit Cloud accepts `[cloud.verify]` but does not act on it yet, so a deploy ignores the settings:

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1800](https://github.com/leptoskit/leptoskit/pull/1800)

- `[cloud.verify]` configuration (`enabled`, `mode`, `repository`, `require_reproducible`, public-only `egress_allowlist`, `transparency_log`) with regenerated JSON schemas.
- `CloudAttestation`, `VerificationBundle`, and explicit fail-closed `CloudVerificationMachine` in `leptoskit_cloud::verify`, plus edge-owned `CloudWitnessService` and `/.well-known/leptoskit/*` witness/transparency Axum routes in `leptoskit_cloud::server::verify`.
- Signed in-toto SLSA v1 provenance generation and `--verified` / `--witness-key-file` worker build mode in `leptoskit_cloud_worker`.
- Egress CIDR allowlist `NetworkPolicy` enforcement (`allow-egress-allowlist`) and digest-pinned `verified_release_admission_policy` in `leptoskit_cloud_runtime`.

#### Add `[cms]` settings, CMS lint rules, and an agent skill

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1918](https://github.com/leptoskit/leptoskit/pull/1918)

Adds the `[cms]` configuration table (`mode`, `studio_enabled`, `studio_path`, `space`, `locales`, `default_locale`, `strict_keys`, `[cms.workflow]`, `[cms.media]`, `[cms.cache]` with `default_freshness` / `client_persist` / `loading_delay_ms` / `live_only_slots`, `[cms.environments]`, and `[cms.sites.<name>]`) with full validation and updated JSON Schema contracts (`leptoskit.v0.schema.json`).

Adds four pre-deploy CMS content-safety rules to `leptoskit lint`:

- `cms_no_raw_key` (elevated to `deny` when `[cms] strict_keys = true`): rejects raw magic-string slot keys and directs authors to typed `#[derive(cms::Slots)]` enum variants.
- `cms_unused_slot`: cross-file check flagging declared `#[derive(cms::Slots)]` variants never referenced anywhere in the project.
- `cms_deprecated_slot`: flags references to deprecated slot variants before deployment.
- `cms_missing_fallback`: requires `.fallback(...)`, `.empty_if_unpublished()`, `#[cms(fallback = "...")]`, or (for `live-only` slots) `.unavailable(...)` / `.pending(...)` on CMS slot, image, region, zone, and document views.

Updates the public documentation (`guide/48-cms.md`, `guide/03-configuration.md`, `guide/23-linting.md`) and embeds the new `cms-and-content` reference inside `lk skill`.

#### Crash reports name the functions of a release build

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1961](https://github.com/leptoskit/leptoskit/pull/1961)

A release web build has no function names in it, so a crash report from a browser said `wasm-function[812]`. With this setting, the build writes the names to `dist/function-names`:

```toml
[bundle]
function_names = true
```

Your server sends the file to the analytics service when it starts, with `analytics.send_function_names(&site_root)`. Crash reports then name the functions, and a crash in one function is one issue in every version.

Browsers can't download the names: `leptoskit_axum::static_files` refuses the file. The client grows by about 30 bytes, which say which build it is.

#### Desktop CodePush, native auto-updater, and Cloud updates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1908](https://github.com/leptoskit/leptoskit/pull/1908)

- **Desktop CodePush (macOS, Windows, Linux)**: Generated macOS, Linux, and Windows hosts now support over-the-air Wasm updates, including seamless **in-app hot refresh** without restarting (`WasmHost::replace_guest` / `App::replace_guest` / `launch_staged_in_app`), background staging, startup crash rollback, and automatic old-bundle cleanup.
- **Native Desktop Auto-Updater (`leptoskit_plugin_updater`)**: Full Electron `autoUpdater`-class updates for macOS, Windows, and Linux supporting **LeptosKit Cloud** feeds (`/_leptoskit/updates/{org}/{project}/{env}`) and **self-hosted** update servers (`updater_router` / `lk updater serve`) or static CDNs. Supports user prompts (`Prompt`), **forced / mandatory background download, atomic binary/bundle swap, and runtime restart** (`ForceBackground` / `mandatory: true`), and `InstallOnQuit`. Enforces cryptographic Ed25519 + OS-native signatures by default on **macOS and Windows**, while keeping signatures **optional/configurable on Linux**. Includes automatic post-boot cleanup of old versions and caches (`RetentionPolicy` & `VersionStore::cleanup`).
- **LeptosKit Cloud & CLI**: Built-in CodePush (`/_leptoskit/codepush/...`) and native desktop auto-updater (`/_leptoskit/updates/...`) endpoints with O(1)-RAM streaming delivery, signed release enforcement, staged rollout controls, and automatic retention sweeping. New `lk updater` subcommands (`keygen`, `release`, `publish`, `serve`, `check`, `prune`, `rollout`, `retention`), plus `lk codepush publish --cloud`, `lk codepush release --binary-deltas`, and `lk codepush prune`.
- **Configuration & Schemas**: Added `[updater]` (and per-target `[targets.<name>.updater]`) plus desktop `[codepush]` `activation` (`in-app`, `next-launch`, `force-restart`) and `retain_previous_versions`, and regenerated the published JSON Schemas.
- **OTA Performance**: Gear rolling-hash delta generation with flat chained tables and L1 bucket bitset, compact `LKD2` binary delta wire format (`.lkdelta`), 64 KiB constant-memory streaming patching, header-only container reads, O(1) `ReleaseStore` lookups, SHA-256-keyed `VerifiedCache`, and shared `wasmi::Engine` pooling for fast in-app Wasm hot reload.

#### One-step desktop updates and GitHub Releases forwarding

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1926](https://github.com/leptoskit/leptoskit/pull/1926)

Setting up native desktop auto-updates and CodePush now takes a single command, and LeptosKit Cloud can host signed desktop update feeds for free by forwarding downloads straight to GitHub Releases.

- **`lk updater init`**: generates Ed25519 signing keys outside the repository, writes `[cloud]`, `[updater]` (including optional `github_repo`), `[codepush]` (`--with-codepush`), and `native.plugins = ["updater"]` into `leptoskit.toml`, wires `leptoskit/updater` and `leptoskit_plugin_updater` across the app crate and macOS/Linux/Windows hosts, and scaffolds a desktop-only `UpdateBanner` component.
- **Free zero-egress LeptosKit Cloud forwarding to GitHub Releases**: pass `--github-release owner/repo@vX.Y.Z`, `--from-github` (reading `[updater].github_repo`), or `--external-base-url` with `--publish` to `lk updater release` or `lk updater publish`. LeptosKit Cloud serves the signed manifest, rollout cohorts, and kill switches while responding to artifact downloads with a `307 Temporary Redirect` directly to GitHub Releases — zero Cloud storage or egress, with full Ed25519, SHA-256, and OS signature verification on the client.
- **Desktop plugin & host fixes**: fixes `leptoskit_plugin_updater` runtime metadata (`tui` instead of unsupported `watchos`/`wearos`), makes `native.plugins = ["updater"]` skip mobile/non-desktop targets safely, fixes macOS `"in-app"` CodePush activation parsing, and forwards `auto_download` and `install_on_quit` from `[updater]` into desktop hosts.
- **End-to-end desktop OTA tests & advisory CI**: adds live Linux/macOS/Windows integration tests covering on-the-fly CodePush guest hot-swaps (with trap rollback and cleanup) and native auto-updater atomic swap + real process relaunch (direct `LKD2` deltas and `307` GitHub Releases forwarding), plus a non-required cross-OS workflow in `.github/workflows/desktop-ota-e2e.yml`.

#### Set code push independently for each app target

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1518](https://github.com/leptoskit/leptoskit/pull/1518)

Use `[targets.<name>.codepush]` to replace the app-wide settings for one target. Keep store targets disabled and opt in to a strict internal iOS or Android track, or a direct Android track. The release planner and evidence checks use the target's policy at each commit. Targets without an override retain the existing root settings.

Rust callers using exhaustive `TargetConfig` literals need to add `codepush: None` to keep the app-wide policy.

#### Declare what `lk verify` checks in `leptoskit.toml`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1793](https://github.com/leptoskit/leptoskit/pull/1793)

Added `[verify]` and `[verify.capabilities]` configuration in `leptoskit.toml` alongside `[lint] auditability` anti-obfuscation rule knobs so projects declare their repository, trusted deployment keys, transparency log, tracking posture, egress allowlist, and secret purposes in one place.

Added `leptoskit_codepush::verify` with reusable, `wasm32`-compatible DSSE signing, RFC 6962 Merkle transparency log inclusion and consistency proofs with an anti-equivocation monitor, canonical frontend asset and capability manifests with SHA-384 SRI, and an explicit observable `VerificationMachine` state machine deriving `TrustLevel` strictly from verified claims.

Upgraded `lk verify deployment` to support Deployment Policy v3 (binding frontend asset trees, API specs, capability manifests, and transparency checkpoints) with `--json` state-machine output, added `lk verify init`, and allowed `lk verify build` to derive recipes automatically from `[verify]` in `leptoskit.toml`.

### Fixes

- **Allow `[cms.sites.docs]` and other site slugs in `[cms]`.** Validate `[cms.sites.<name>]` table keys as clean kebab-case content site slugs instead of Cloud Console org/project slugs so official site names such as `[cms.sites.docs]` pass configuration validation. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1931](https://github.com/leptoskit/leptoskit/pull/1931)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

- **Host signed CLI downloads with your Cloud app.** Set `[cli.publish].provider` to `"cloud"` and pin your public key. Run `lk cli publish` to stage a release and `lk deploy` to verify it and serve downloads at `/assets/cli/index.html`. Local, S3 and GitHub releases also include the download page. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1502](https://github.com/leptoskit/leptoskit/pull/1502)

#### Build and ship an app command-line client

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1501](https://github.com/leptoskit/leptoskit/pull/1501)

Use `lk cli enable`, `generate`, and `publish` to turn scoped, annotated RPCs into grouped commands with login and offline discovery. Use `[cli].operations` to narrow the selection. The optional native release workflow uses `lk cli spec` to share only the selected operations and schemas across Linux, macOS and Windows builds.

Publish checksummed archives and a signed manifest locally, to S3 or to GitHub Releases. The CLI keeps the signing seed out of the environment of build tools, plugins, the server and upload commands.

#### Account screens keep focus and say what happened

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1545](https://github.com/leptoskit/leptoskit/pull/1545)

The drop-in account and organization screens now keep keyboard focus when a form is refused or a row goes away, and announce what was done, such as "Removed ana@example.com". A code can be sent again after 30 seconds, with the wait counted down. A slug is checked as it is typed, and a problem with it names every character that has to go.

`Messages` has new methods for these sentences, each with an English default. `SlugError::characters` in `leptoskit_config` returns the same list for your own forms.

#### Per-environment Test & Seeding MCP for LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1612](https://github.com/leptoskit/leptoskit/pull/1612)

LeptosKit Cloud deployments now provide a dedicated, per-environment Streamable HTTP MCP (`2026-07-28`) endpoint (`/api/{org}/{project}/{env}/test-mcp`) so AI agents and QA teams can create synthetic test users, sign in via one-time browser links or short-lived bearer tokens, read intercepted verification emails, seed backdated historical data with typed `#[mcp::fixture]` handlers, call app RPCs under real row-level security, and clean up entire test runs—while strictly isolating real customer accounts and keeping production locked behind a three-key defense.

- **`leptoskit_db`:** Added `Id::at(Timestamp)` for backdated UUIDv7 primary keys and `insert_row` / `insert_rows` for seeding rows with explicit IDs.
- **`leptoskit_config`:** Added `[cloud.test_mcp]`, `[cloud.test_mcp.production]`, and non-production `[cloud.environments.<name>].test_mcp` configuration with updated JSON schemas.
- **`leptoskit_auth`:** Added `auth.test_accounts` synthetic-user tracking, `Purpose::TestSignIn` one-time sign-in links (`/auth/test-sign-in`), in-memory `TestInterceptMailer` / `TestMailbox` isolation, fail-closed `TestEnvironmentKind` detection from `LEPTOSKIT_ENVIRONMENT_KIND`, and `/auth/test/*` platform endpoints that refuse real accounts (`403 not_synthetic_account`).
- **`leptoskit_mcp` & `leptoskit_mcp_macros`:** Added `#[mcp::fixture(canary = ..., environments = [...])]`, `FixtureCx` (`create_user`, `require_synthetic`, `backdate_days`/`backdate_hours`, `id_at`, `insert_row`/`insert_rows`, `as_synthetic`), and `TestHarness` (`/_leptoskit/test/*`).
- **`leptoskit_cloud`, `leptoskit_cli` & `leptoskit_cloud_app`:** Added `LEPTOSKIT_ENVIRONMENT_KIND` release injection, environment-bound `test_data` / `test_canary` API tokens, per-environment `EnvironmentTestPolicy` (`Disabled`, `Enabled`, time-boxed `Window`, bounded `Canary`) requiring Owner/Admin fresh-MFA on `Production`, the Streamable HTTP Test MCP server, `lk cloud test {status, enable, disable, token create, mcp-config}`, read-only `cloud_test_status` in `lk mcp`, and the Console UI Test & Seeding MCP card.

#### Drop a macOS app's interface down from the menu bar

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1543](https://github.com/leptoskit/leptoskit/pull/1543)

`[native.panel]` with `mode = "menu-bar"` shows a macOS app in a panel that slides down from its menu-bar item, instead of in a window opened from a menu:

```toml
[native]
mode = "menu-bar"

[native.panel]
width = 360
height = 480
symbol = "waveform"
```

A second click, a click elsewhere, Escape, or another app or Space puts it away. It takes the keyboard without bringing the app forward, stays inside the screen, and fades instead of sliding with Reduce Motion. An app with its own Swift host uses the same class, `MacStatusPanel`, with any view controller, and the build warns when such a host leaves `[native.panel]` unused.

`ConfigError` gains `InvalidPanel`.

#### Home-screen and desktop widgets, described in Rust

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1541](https://github.com/leptoskit/leptoskit/pull/1541)

Put your app's status and its main buttons on an iPhone's home screen or Lock Screen, a Mac's desktop, or an Android home screen. Describe the widget with `leptoskit_plugin_home_widgets::layout`, declare it in `leptoskit.toml`, and call `HomeWidgets::publish` whenever something it shows changes:

```toml
[[native.widgets]]
kind = "status"
name = "Status"
sizes = ["small", "medium"]
```

The build generates the WidgetKit extension or App Widget that draws it, and releases sign it along with the app. `HomeWidgets::next_press` tells a running app which button someone pressed. A Swift host that keeps running without a window can use `LeptosKitWidgetHost` instead.

iOS needs an App Group, set as `app-group` under `[native.ios]`. Build with `--without-widgets` for the Mac App Store, or for iOS with a manual provisioning profile. The new [widgets guide](https://leptoskit.dev/docs/guide/44-widgets.html) covers the rest.

- **Preflight Mac App Store, Microsoft Store and AppGallery.** Add preflight-only `[publish.mac_app_store]`, `[publish.microsoft_store]`, and `[publish.appgallery]` tables and check them with `lk publish --preflight`, reporting them in `preflight_only`. These store names require `--preflight`. To submit a signed package for a sandboxed Mac app, use the separate `lk publish apple --platform macos` command. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1511](https://github.com/leptoskit/leptoskit/pull/1511)
- **Target updates to an eligible native build.** Set `[codepush.native_track]` with `distribution = "internal"` on iOS or Android, or `"direct"` on Android. Strict releases require a positive `--build-number` and cannot target mobile stores. Archive the generated `codepush.json` and point `baseline` at that file to release a compatible guest. Strict hosts reject updates for a different track, a different major or a version below the native baseline. Existing configurations keep their current channels. Rust callers constructing `UpdateConfiguration` directly can set `track: None` for the existing behavior. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1514](https://github.com/leptoskit/leptoskit/pull/1514)

#### Web pages draw their first frame in the app's fonts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1559](https://github.com/leptoskit/leptoskit/pull/1559)

A page that uses `[theme.fonts]` is drawn in those fonts from its first frame. Before, text showed in a system font until the font file arrived, then changed and moved. There is nothing to change in an app.

The build cuts each family's upright faces nearest weight 400 and 700 down to the Latin letters, digits, and punctuation, about 20 KB for one weight, and puts them in the page's styles. A browser fetches the font file only for other characters or another face. A page carries up to 96 KB of letters, and preloads the file of a body face that doesn't fit. A Content Security Policy has to allow `font-src data:`, or the text waits for the file as before.

Text that does wait for a file no longer moves when it arrives. The build reads each face's letter widths and line height, and declares a fallback of the same size after it: Arial for most fonts, bold Arial from weight 600, and Courier New for a monospace font. The variable that names the family, such as `--hand`, includes the fallback.

The new `preload` key changes how a family loads. Set it to `true` when your pages are in another script, such as Greek or Japanese, to fetch the whole file along with the page too. Set it to `false` for a family that only some pages use, to do neither:

```toml
[theme.fonts.display]
preload = false
faces = [{ file = "fonts/Display.ttf" }]
```

Server-rendered pages now get their `[theme]` colors, lengths, and fonts. Before, only `index.html` linked them, so a server-rendered app drew `font-[var(--hand)]` in the system font and `bg-brand` without a color unless it served and linked both stylesheets itself. The build writes them to `leptoskit-head.html`, and `ShellOptions::from_env()` puts them inline at the start of every document's `<head>`. If your app links `leptoskit-theme.css` or `leptoskit-fonts.css` by hand, remove those links.

A server that builds its own `ShellOptions` names the file with `theme_head_file`, and one that writes its own document includes `ShellOptions::theme_head()`. `ShellOptions` has a new public field, so code that lists every field needs `theme_head_file` or `..ShellOptions::default()`.

### Fixes

- **Project publish stores per named target.** Validate every configured `[publish]` store against the root `app.platforms`, then keep only stores supported by the selected target's platform when resolving a named target. Multi-target apps no longer reject stores for other platforms, while invalid or incompatible root stores still fail validation. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1488](https://github.com/leptoskit/leptoskit/pull/1488)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_config` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Choose which email addresses may sign up

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1258](https://github.com/leptoskit/leptoskit/pull/1258)

`[auth.addresses]` (`AuthBuilder::addresses(auth::AddressRules { … })`) narrows which addresses may be used: `allow` names the only domains, `*.` domains, or addresses allowed, `block` names ones never allowed, `block_disposable` refuses the 10,000-odd throwaway domains of the bundled disposable-email-domains list (CC0) and the domains under them, and `block_subaddresses` refuses `+tag` addresses. Everything is allowed by default.

A refused address gets `AuthError::AddressNotAllowed` (`address_not_allowed`, saying why) wherever it enters: sending it a code, an emailed sign-up, adding it to an account, and a provider's sign-up, which needs an address the provider vouched for when there's an allow list. Accounts that exist keep signing in with passkeys, providers, and passwords. The drop-in sign-in screen words a provider sign-up refused this way.

#### Password managers save passkeys after password sign-ins

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1251](https://github.com/leptoskit/leptoskit/pull/1251)

After someone signs in with a password, and its second step when the account has one, the browser client asks the password manager to save a passkey quietly with WebAuthn conditional create. Google Password Manager in Chrome and Apple Passwords in Safari 18 and later do, so the next sign-in can use the passkey instead.

- `POST /auth/passkey/upgrade/options` and `POST /auth/passkey/upgrade` (`Auth::begin_passkey_upgrade`, `Auth::finish_passkey_upgrade`) take the saved passkey for a session signed in within ten minutes. The passkey is named like any other and the account is emailed.
- Nobody confirms a passkey saved this way, so `Passkey::automatic` and `PasskeyInfo::automatic` mark it, and it turns on no two-step verification and brings no recovery codes until the person adds an authenticator or a passkey themselves. Signing in with it still checks the person, at `aal2`.
- `[auth] automatic_passkeys = false` (or `AuthBuilder::automatic_passkeys(false)`) turns it off; the routes then answer `unsupported`.
- The drop-in Security screen and the generated one say "Saved by your password manager" beside such a passkey.

The auth tables gain `auth_passkeys.automatic`: run `lk db migration create` in apps with their own migrations.

#### Ask Cloudflare Turnstile before emailing codes or passwords

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1257](https://github.com/leptoskit/leptoskit/pull/1257)

Apps can now ask for proof a person, not a bot, is there before a sign-in code is emailed (which signs in, signs up, and resets a password) and before a password is checked. Cloudflare Turnstile is built in: turn on `leptoskit`'s `auth-turnstile` feature (`leptoskit_auth`'s `turnstile`) on the server and add `[auth.human_check]` with `kind = "turnstile"`, the widget's `site_key`, and `secret_env` (default `TURNSTILE_SECRET_KEY`). `AuthBuilder::human_check` takes `auth::Turnstile` or any `auth::HumanCheck` of your own.

A request without proof is refused with `AuthError::NotHuman` (`human_check`) before rate limits count it. The browser client then reads `GET /auth/human-check`, runs Turnstile's widget in `interaction-only` mode, showing its box over the page only when Turnstile asks something, and sends the request again with the token in the `leptoskit-human` header; after that it runs the check first. The server accepts a token only from `siteverify`, only for its action (`send_code` or `password_sign_in`), and only on the host of `[auth] origin`, and refuses when Cloudflare can't be reached.

Native apps can't run the widget yet: their requests carry `leptoskit-client: native`, and `native_apps = true` lets them through without a token, which any client can claim. `leptoskit generate auth` turns `auth-turnstile` on for the server when `[auth.human_check]` is set, and `leptoskit auth doctor` checks the secret and warns about native apps.

#### Sign in with another leptoskit app by its address

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1237](https://github.com/leptoskit/leptoskit/pull/1237)

`kind = "leptoskit"`, or `Provider::leptoskit`, signs in with another leptoskit app from its `issuer` alone: "Sign in with MyApp", with no client ID and nothing registered there. This app serves a metadata document about itself at `/auth/client/{id}` (`Auth::client_document`), and sends that document's URL as its client ID. The other app, with `[auth.idp] client_documents = true`, reads the document and asks each person once whether to let this app in. This app needs an `https` `[auth] origin`, or `http` on `localhost` while the other app is there too. Without `client_documents` there, starting a sign-in fails with an error that says so.

`leptoskit auth provider add myapp --app https://myapp.com` writes the table, and `leptoskit auth doctor` says where the document is and what the other app needs.

#### Confirm a password sign-in from a new device by email

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1256](https://github.com/leptoskit/leptoskit/pull/1256)

A right password on a device that hasn't signed in to the account before, on an account with no second step, no longer signs in on its own: the server emails the person a sign-in code, saying which device and where it was, and answers `AuthError::NewDevice` (403 `new_device`). Entering the code with `verify_email_code` finishes signing in, and the device is known from then on. Accounts with a second step get that step instead, as before. Clerk calls this device trust.

Browsers are known by the `__Host-device` cookie they already had. Native apps now get a device key from the server in `Tokens::device_key` the first time they sign in on a device; the client keeps it in the secure store, past sign-out, and sends it as the `leptoskit-device` header (`DEVICE_KEY_HEADER`). Custom `Credentials` stores can implement `device_key`, which defaults to none.

`[auth.passwords] confirm_new_devices = false` (`PasswordOptions::confirm_new_devices`) turns it off. `EmailRenderer` gains `new_device_code`, which renders the built-in email unless you override it. The drop-in `SignIn` and the screens `lk generate auth --passwords` writes move to the code step with a message saying why.

#### Operators act on accounts, and can sign in as one

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1259](https://github.com/leptoskit/leptoskit/pull/1259)

`Auth::operator` gives anyone with one of the new `[auth] operator_roles` (`["admin"]` by default, read through the app's `Roles` hook) an `Operator`, for support staff and the admin's Users area. It searches accounts by part of an address or by ID, shows an account's overview (addresses, factors, passkeys, connected accounts, wallets, devices with places, and recent activity), and disables with a reason and an optional end, enables, unlocks, resets two-step verification, deletes, or signs in as the account. Changes need the operator's step-up, or sign-in, within the last five minutes (`OPERATOR_WINDOW`), never touch an operator's account (`AuthError::OperatorRefused`, `operator_refused`), and record the operator on the audit trail as `events.actor_id`; the owner's activity marks them `by_operator`, and the drop-in Security screen says "By support" beside them.

The same actions are `/auth/operator/*` routes; an access token from `leptoskit_idp` reaches them only with the `operate` scope (`OPERATE_SCOPE`).

Signing in as someone takes a one-time link, good for a minute in the operator's own signed-in browser, and starts an hour-long session (`IMPERSONATION_LIFETIME`) that `GET /auth/session` reports as `impersonated`, that names the operator on every event, and that can't change how the account signs in or delete it.

A disabled account's `disabled_until` lets it in again by itself. Auth tables gain `accounts.disabled_reason`, `accounts.disabled_until`, `sessions.impersonator_id`, and `events.actor_id`, with new event kinds `disabled`, `enabled`, and `impersonated`: run `lk db migration create` in apps with their own migrations. LeptosKit Cloud has its migration.

#### Verified domains: people at a company join its organization

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1271](https://github.com/leptoskit/leptoskit/pull/1271)

An organization can claim the email domain its people use, such as `acme.com`. Someone with the new `domains:manage` permission (owners and admins) adds it with `Auth::add_organization_domain` or `POST /auth/organizations/{id}/domains`, and proves it by an address there: one already confirmed on their account, or a code `send_domain_code` emails to one (`EmailRenderer::domain_code`) and `confirm_domain` takes. Or they prove the organization controls the domain with a DNS `TXT` record (`DomainInfo::record`, `check_domain_record`), read over DNS-over-HTTPS from Cloudflare's resolver unless `[auth.organizations] dns_resolver` names another; `AuthBuilder::domain_records` (`DomainRecords`, `DnsOverHttps`) reads records another way. Public email domains, such as `gmail.com`, and throwaway ones can't be claimed.

Each proven domain's `DomainEnrollment` says what people with a confirmed address there may do: nothing more (`manual`, the default), join at once with the default role (`automatic_invitation`), or ask to join (`automatic_suggestion`), which someone with `members:manage` accepts or declines. `GET /auth/organizations/suggestions` lists what a person may join, `POST /auth/organizations/{id}/join` joins or asks (`JoinOutcome`), and `GET /auth/organizations/{id}/requests` lists the requests. Someone declined or removed isn't offered the organization again by its domains until an invitation. Several organizations may have one domain, but once one proves it by DNS only its enrollment applies, and the latest DNS proof wins. The client has a query or a change for each: `organization_domains()`, `membership_requests()`, `organization_suggestions()`, `add_domain()`, `remove_domain()`, `set_domain_enrollment()`, `send_domain_code()`, `confirm_domain()`, `check_domain_record()`, `join_organization()`, `accept_membership_request()`, and `decline_membership_request()`.

Auth tables gain `organization_domains` and `membership_requests`, with event kinds for verifying and removing a domain and asking to join: run `lk db migration create` in apps with their own migrations. LeptosKit Cloud has its migration.

#### Organizations: teams, roles, and invitations by email

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1264](https://github.com/leptoskit/leptoskit/pull/1264)

`leptoskit_auth`'s new `organizations` feature (`auth-organizations` in `leptoskit`) and `[auth.organizations]` (or `AuthBuilder::organizations` with `OrganizationOptions`) let people make organizations, invite others by email, and give each member a role. `owner` may do everything, `admin` may change the organization and its members, `member` may see who else is there, and `[auth.organizations.roles]` adds the app's own roles and permissions, such as `billing = ["billing:manage"]`; `Auth::organization_allows` checks one. Every organization keeps an owner: its last one can't leave, step down, or delete their account while others are in it.

An invitation's emailed link (`EmailRenderer::organization_invitation`) opens the app's `invitation_page` (`/join` by default), works once for `invitation_days` (7), and only for someone signed in with the invited address. Each session works in one organization, which `GET /auth/session` reports as `organization` with its role and permissions; `POST /auth/session/organization` switches it, and a new sign-in starts where the last one was. Deleting an account deletes the organizations it was alone in, and merging accounts moves memberships. The routes live under `/auth/organizations`, `/auth/invitations`, and `/auth/session/organization`, and exist only when the app has organizations. `lk generate auth` turns `auth-organizations` on for the server when the table is there.

Auth tables gain `organizations`, `memberships`, `invitations`, and `sessions.organization_id`, with new event kinds for making, deleting, joining, leaving, removal, role changes, and invitations: run `lk db migration create` in apps with their own migrations. LeptosKit Cloud has its migration.

#### Owners send their IT admin a setup link

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1312](https://github.com/leptoskit/leptoskit/pull/1312)

Someone with `sso:manage` makes a setup link for their organization's IT admin with `Auth::create_setup_link`, after a fresh sign-in, naming what it sets up: the domains, single sign-on, directory sync, or several. It's emailed when it names an address and shown once either way, works for seven days, and replaces the organization's older link. `Auth::setup_link` reads it and `Auth::revoke_setup_link` ends it, at `GET`, `POST`, and `DELETE /auth/organizations/{id}/setup-link`.

The IT admin signs in and opens it: `POST /auth/setup/lookup` says what it asks, even signed out, and `POST /auth/setup/claim` opens it, each with the token in the body. The first person to open it holds it, and a link sent to an address needs that address confirmed. They then set up what it covers through the usual routes, without joining the organization, so the app's own membership checks keep its data from them. Removing domains and choosing how people there join stay the owners'. `POST /auth/organizations/{id}/setup/finish` ends the link when they're done.

`[auth.organizations] setup_page` (`/setup` by default) is the page the link opens, and `setup` can't name an app's role. `EmailRenderer::setup_link` renders the email. A new table, `auth.setup_links`, and four event kinds come with it: run the new migration.

#### Support monorepo contexts, Dockerfiles, and services

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1458](https://github.com/leptoskit/leptoskit/pull/1458)

- Add optional `[cloud] context` and `[cloud] dockerfile` settings to `leptoskit.toml`, automatic Cargo workspace root detection for nested workspace crates, and app-scoped `.leptoskitignore` merging (`archive::pack_with_app_ignore`) when packing from a parent build context.
- Detect `rust-toolchain.toml` / `rust-toolchain` channels and propagate `[serve] port`, `app_dir`, `dockerfile`, and `toolchain` in `AppFacts` to control-plane build jobs and `leptoskit-cloud-worker build-app`.
- Add `[services.<name>] share_database = true` so `first-party` companion services can share the app's managed Postgres database (`DATABASE_URL` and pool cap `LEPTOSKIT_DB_MAX_CONNECTIONS`).
- Propagate per-service `env`, custom public `routes`, `port`, and `/app/services/<name>` commands into `ReleaseSpec`, along with cloud-managed `PORT`, `LEPTOSKIT_PUBLIC_ORIGIN`, `LEPTOSKIT_SERVICE_NAME`, `LEPTOSKIT_SERVICE_ADDR`, `LEPTOSKIT_APP_URL`, and `LEPTOSKIT_SERVICE_<NAME>_URL` variables.
- Validate `[cloud]` configuration, project slug collisions, and custom domain collisions across workspace apps in `lk workspace check` and report `cloud_project` in `lk workspace explain`.

#### Let people delete their account and see recent activity

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1211](https://github.com/leptoskit/leptoskit/pull/1211)

People can now delete their own account, as Apple's and Google's app stores require of apps that make accounts. `Auth::delete_own_account`, `POST /auth/account/delete`, and the client's `delete_account()` mutation ask for a step-up when the account has a second factor, or otherwise a sign-in within the last 10 minutes, then delete the account and email its primary address that it's gone. A native app forgets its tokens, and a browser its session cookie.

- `OnDeleteAccount`, added with `AuthBuilder::on_delete_account::<T>()`, runs in the transaction that deletes an account, before it goes, so an app can deal with rows that don't cascade from it, or refuse with `AuthError::delete_refused("…")`, which people see as `delete_refused`. It runs for `Auth::delete_account` too.
- `[auth] account_deletion = false` or `AuthBuilder::account_deletion(false)` turns self-service deletion off; an administrator can still delete accounts. LeptosKit Cloud turns it off until its console can deal with organisations and billing.

People can also see what happened to their account lately: `Auth::activity`, `GET /auth/activity`, and the client's `use_activity()` list sign-ins, failed attempts, new passkeys, changed passwords, connected apps and the rest, newest first, 50 at a time, each with the browser, operating system, IP address, and place (`Activity`). `ActivityQuery { before }` pages back.

The `auth` pack's audit trail now keeps each event's city and country, private like its IP address, and sessions, events, and email addresses gain an index on their account, which deleting an account, the device list, and recent activity all read by. Apps generate a migration with `lk db migration create`; LeptosKit Cloud's migrations are included.

#### Apps sign in by the URL of their own document

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1235](https://github.com/leptoskit/leptoskit/pull/1235)

With `[auth.idp] client_documents = true`, or `IdpBuilder::client_documents`, an app can send the URL of a metadata document describing it as its `client_id`, as MCP clients such as Claude and VS Code do (Client ID Metadata Documents). Nobody registers it first. The provider fetches the document, checks it, and keeps it as an app of its own, so grants and pairwise subjects carry on. It fetches the document again after its `Cache-Control` says, between five minutes and a day. Discovery says `client_id_metadata_document_supported`. `client_document_hosts` limits which hosts documents may come from.

Such an app is public with PKCE or uses `private_key_jwt`, with keys in `jwks` or at `jwks_uri`. It can't act as itself or introspect tokens, and people always consent to it. A document that can't be fetched or used stops the sign-in on the provider's error page, which says why. The provider fetches only from public addresses, which it resolves itself and then connects to. It follows no redirects, uses no proxy, reads at most 5 KB, and gives up after five seconds. `ClientDocuments::fetch_with` swaps in a fetcher of your own.

`AppInfo.site` carries the document's host to consent, device and connected-app screens. `ConsentRequest.returns_to_device` flags such an app sending people back to their own device, where any app could be listening. The generated consent page shows both, and `leptoskit auth idp client list` marks these apps. The clients table's `client_id` now holds up to 2048 characters, and the new `document_refresh_at` column records when to fetch again. Both need a migration.

#### Tokens for one server, and OAuth metadata for MCP

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1232](https://github.com/leptoskit/leptoskit/pull/1232)

Sign in with your app now speaks the two standards MCP clients look for first.

- `/.well-known/oauth-authorization-server` (RFC 8414) serves the discovery document beside `/.well-known/openid-configuration`, and the document lists the servers its tokens are for as `protected_resources` (RFC 9728 §4).
- An app may name the server it wants a token for, such as an MCP server, as the `resource` (RFC 8707) at `/oauth/authorize`, `/oauth/par`, `/oauth/device_authorization`, or, acting as itself, `/oauth/token`. The access token's `aud` is then that server, and the code, device code or refresh token keeps it, so it can't be traded for another server's tokens. A server the provider doesn't know is refused with `invalid_target`.

Register the servers with `IdpBuilder::resource` or `[auth.idp] resources`, as a path on the issuer's origin such as `/mcp` or as an `https` URL. `Idp::verify_access_token_for` checks a token for one of them; `verify_access_token` and `#[api]` functions still take only tokens for the provider's audience, while `userinfo` and introspection read any, and introspection reports the token's own `aud`. `AccessToken` gains `audience`, `TokenRequest` and `AuthorizeRequest` gain `resource`, and `Idp::authorize_device` takes the resource as a third argument.

The `idp` tables `authorizations`, `device_codes` and `families` gain a `resource` column, so apps with the `idp` pack need a migration. LeptosKit Cloud's are included.

#### Add MCP config, RPC dispatch seam, and OAuth hardening

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1364](https://github.com/leptoskit/leptoskit/pull/1364)

Prepares the core configuration, authentication, RPC, and identity-provider seams for first-class Model Context Protocol (MCP) support:

- **`leptoskit_config`**: Adds the `[mcp]` configuration table (`path`, `expose = "annotated" | "scoped" | "public"`, `auth`, `scope_visibility`, `allowed_origins`, `max_body_bytes`, `rate_limit_per_minute`, `[mcp.providers]`, and extensible `[mcp.plugins]` with `[mcp.plugins.custom.<id>]` custom provider hooks) plus MCP-ready `[auth.idp]` hardening options (`redirect_schemes`, `trusted_proxy_hops`, `oauth_rate_limits`, `gemini_non_rotating_refresh`).
- **`leptoskit_auth`**: Adds `Delegation::grant_id` and updates `Identify for Auth` so delegated OAuth tokens and machine clients derive isolated RPC caller keys instead of colliding on the nil session ID for rate limits and mutation idempotency receipts.
- **`leptoskit_rpc` & `leptoskit_rpc_macros`**: Adds `Via::Mcp`, exposes `Server::identify_caller`, `Server::dispatch_json`, and `Server::dispatch_json_with_identity` so non-HTTP frontends share full guard, rate-limit, transaction, and receipt semantics, and diagnoses misplaced `#[mcp::...]` attributes placed below `#[rpc::*]`.
- **`leptoskit_idp`**: Populates `Delegation::grant_id` from the token family, auto-registers `[mcp].path` as a protected resource in `Idp::from_config`, adds optional consent scope narrowing (`ConsentDecision::scopes` / `Idp::decide_with_scopes`), supports non-rotating refresh tokens solely for confidential Google Gemini clients (`oauth-redirect*.googleusercontent.com`) while rotating every public and CIMD client, validates SEP-837 `application_type`, allowlists built-in and configurable desktop redirect URI schemes (`cursor`, `vscode`, `vscode-insiders`, `windsurf`, plus `[auth.idp].redirect_schemes`), enforces a pre-auth 64 KiB body cap (`413`) and per-IP OAuth rate limits with `trusted_proxy_hops`, and adds `Idp::prune_unused_dynamic_clients` and `Idp::www_authenticate_challenge`.

#### Email the account about a sign-in from a new device

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1203](https://github.com/leptoskit/leptoskit/pull/1203)

A sign-in from a device the account hasn't used, on a network it hasn't used either, now emails the account's primary address: "New sign-in from Chrome 131 on macOS", with roughly where (the city, when an edge says, and the IP address) and when, and what to do if it wasn't them. Needing both to be new keeps it quiet for a new laptop at home or a phone that travels, and not for someone else's computer somewhere else.

- A browser is known by a new device cookie, `__Host-device` (`device` over plain HTTP): a random key it gets at its first sign-in and keeps for 400 days. `RequestInfo::device_key` carries it, `SignIn::device_key` is the one to set, and sessions keep its hash. A native app is known by its device name and `User-Agent`.
- A network is known when any of the account's earlier sessions or sign-ins came from the same /24 (IPv4) or /48 (IPv6), or its session was in the same city.
- An account's first sign-in never sends one, nor does a request with no known address.

The email is a security notice, so a custom `EmailRenderer` styles it. `[auth] new_sign_in_email = false` or `AuthBuilder::new_sign_in_notices(false)` turns it off.

The `auth` pack's `sessions` table gains a secret `device_hash` column, so apps generate a migration with `lk db migration create`. LeptosKit Cloud's migrations are included.

#### Believe only the addresses a provider can vouch for

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1199](https://github.com/leptoskit/leptoskit/pull/1199)

Each sign-in provider now has an `email_trust`, which says which of its email addresses join an account already confirmed, and can make a sign-up ask about another account that has the address:

- `"authoritative"`: only addresses the provider hosts itself and says it checked. Google vouches for Gmail addresses and Google Workspace accounts' (whose ID token carries `hd`), as [Google advises](https://developers.google.com/identity/gsi/web/guides/verify-google-id-token). Apple vouches for `icloud.com`, `me.com`, `mac.com`, and Hide My Email (`privaterelay.appleid.com`) addresses. Only Google and Apple have this, and `AuthBuilder::build` refuses it on any other provider.
- `"verified"`: any address the provider says it checked: the ID token's `email_verified`, the API's flag, or, for Microsoft, the `xms_edov` optional claim.
- `"never"`: none.

Set it with `[auth.providers.<id>] email_trust` or `Provider::email_trust(EmailTrust::…)`.

**This changes what an existing app believes.** Google and Apple now default to `"authoritative"`, and every other provider to `"never"`. Before, every provider's flag was believed except Microsoft's, Facebook's, X's, Spotify's, Reddit's, Amazon's, Notion's, and TikTok's. A provider that checked an address once, when the account was made, still says so after the mailbox has changed hands, and some let an administrator set any address, so believing them let someone claim an address before its owner signed up. To keep the old behaviour for a provider, set `email_trust = "verified"` on it, for example for your company's own sign-in.

- An address the provider doesn't vouch for stays on the connected account. The person adds it with the emailed code from `add_email`. `IdentityInfo::email_confirmed` says whether a connected account's address is already one of the account's confirmed addresses, so an app can offer to add it.
- Addresses already on accounts stay where they are.
- `leptoskit auth doctor` says which addresses each provider vouches for. It warns when `email_trust = "verified"` is set on a provider that never says whether it checked an address.

#### Remove `rstml` and `leptoskit::view!` in favor of builders

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1168](https://github.com/leptoskit/leptoskit/pull/1168)

- Removes `rstml`, `proc-macro2-diagnostics`, and the `leptoskit::view!` markup macro from `leptoskit_macros`, `leptoskit`, `leptoskit_fmt`, `leptoskit_lint`, and `leptoskit_docs`.
- Converts all workspace examples, tests, playground starters, and documentation snippets to typed uppercase builder calls (`View()`, `Text(…)`, `Button(…)`, `#[component]`, `#[derive(Props)]`, and `#[slot]`).
- Simplifies `leptoskit_fmt` to delegate directly to parallel cached `rustfmt` with no markup parser.
- Defaults `[lint] markup` in `leptoskit_config` to `"builder"` and replaces `rstml` in `leptoskit_lint` with a lightweight `proc_macro2` root-tag check.

#### Say which browser each device is, and roughly where

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1202](https://github.com/leptoskit/leptoskit/pull/1202)

The list of signed-in devices now tells devices apart the way people do. Each `Device` gains:

- `browser` and `browser_version`, such as "Edge" and "131.0.2903.86". Browsers built on Chrome, such as Edge, Opera, Samsung Internet, Vivaldi, and Electron apps, are named as themselves rather than as Chrome.
- `os`: iOS, iPadOS, Android, ChromeOS, Windows, macOS, or Linux.
- `kind`: a `DeviceKind` of `Desktop`, `Phone`, `Tablet`, `App` for a native app or extension that signed in with tokens, or `Unknown`.
- `ip_address`: where it was last used from.
- `place`: that address's city and country, when something says.

A session notes a new address, with its place, and a browser's new version at most once a minute, alongside its last use, and a token refresh notes them too. A place the new address has no answer for clears the old one, so a city never names an address it wasn't seen at.

The "where you're signed in" screen from `leptoskit generate auth` names each one like "Chrome 131 on macOS" and shows where it was last used, such as "Lagos, NG · 203.0.113.9".

Where a request came from comes from the edge network in front of the server: `[auth] location_headers = "cloudflare"`, `"vercel"`, or `"cloudfront"` reads the city and country headers each one sets, and `AuthBuilder::locate(EdgeHeaders::…)` does the same in code. Any other source, such as a GeoIP database, plugs in through the `Locate` trait or a closure. Only the city and the country are kept.

The `auth` pack's `sessions` table gains the private `user_agent`, `ip_address`, `city`, and `country` columns, so apps generate a migration with `lk db migration create`. Sessions from before it fill these in the next time they're used. LeptosKit Cloud's migrations are included.

#### Switch toolchain to stable Rust and drop `nightly` features

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1163](https://github.com/leptoskit/leptoskit/pull/1163)

Removes the nightly Rust compiler requirement across the workspace, scaffolds, CI, and formatting:

- Pins `rust-toolchain.toml`, generated app scaffolds, Dockerfiles, and CI workflows to stable Rust `1.98.0` (retaining MSRV `1.95.0` due to `wasm_split_cli_support`'s `if let` match guards and `Atomic*::try_update`).
- Removes unstable-only `rustfmt.toml` options and defaults `[format] rustfmt_toolchain` to `"stable"`.
- Removes the `nightly` Cargo feature from `leptoskit`, `leptoskit_query`, and `leptoskit_rpc`.

#### Support rgb/rgba, focus-visible, and custom theme tokens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1313](https://github.com/leptoskit/leptoskit/pull/1313) · _Closed issues:_ [#641](https://github.com/leptoskit/leptoskit/issues/641), [#642](https://github.com/leptoskit/leptoskit/issues/642), [#765](https://github.com/leptoskit/leptoskit/issues/765)

- Parse `rgb()` and `rgba()` colors (both comma-separated and CSS Color 4 space/slash forms) in `[theme.colors]` and Tailwind arbitrary color utilities.
- Add the web-only `focus-visible:` Tailwind variant alongside `hover:`.
- Resolve named `[theme.colors]` tokens directly in color utilities (`bg-brand`, `text-mute`) and add `Theme::allow_classes` / `Theme::set_allow_unknown_classes` (plus `[theme]` config fields) so custom `@theme` stylesheet classes pass through cleanly.

- **Add optional LKW v1 binary columnar wire transport (`application/vnd.leptoskit.wire.v1`) alongside JSON in `[rpc]` (`transports = ["json", "wire"]`, `default_transport = "json" | "wire"`), with automatic content negotiation, smart Auto-LZ4 default compression (`compress=none` / `compress=deflate` hints), zero-copy `bytes::Bytes` request/response paths on Axum and Rust clients, `LEPTOSKIT_RPC_DEFAULT_TRANSPORT` client default support, updated JSON config schemas, and live Axum HTTP/1.1 throughput benchmarks.** _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1391](https://github.com/leptoskit/leptoskit/pull/1391)

### Fixes

#### Native guests always compile for speed

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1152](https://github.com/leptoskit/leptoskit/pull/1152)

Release builds of a native app now compile its wasm guest with a `leptoskit-guest` profile: `release` with fat LTO and one codegen unit at `opt-level = 3`, whatever `bundle.optimize` says. The guest runs under an interpreter, which executes size-optimized code far slower. On leptoskit's screen benchmark, after `wasm-opt`, this profile made scrolling a list 5% to 7% cheaper and the module 5% smaller than plain `release`, while `optimize = "smallest"`'s `opt-level = "z"` had made the same scrolling 56% to 59% more expensive.

`optimize = "smallest"` still shrinks web clients and native host libraries, a debug build still compiles its guest with plain `release` so rebuilds stay quick, and `bundle.cargo_profile` still picks your own profile for both.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

- **`[native.android] push` opts the Android app into FCM push enrollment.** It is a boolean, off by default: an app without it generates byte-for-byte as before. With it, Android generation adds the pinned `com.google.firebase:firebase-messaging` dependency, writes `.leptoskit/android/gradle-plugins.txt` with Google's services plugin, generates the messaging service that forwards FCM token refreshes to the notifications plugin, and declares that service in the manifest. Push on also requires the `notifications` plugin in `[native] plugins`, the app author's `google-services.json` at `hosts/android/app/google-services.json` — never generated or committed by leptoskit — and an app Gradle script that reads the generated plugins file (the current `leptoskit new` scaffold does; older apps get the exact lines from the generation error). The configuration schema carries the new key. _Owner:_ Ifiok Jr. · _Introduced in:_ [b782f13](https://github.com/leptoskit/leptoskit/commit/b782f1372a8b11ae1338a003c937282609188021) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### The APM infra plugin is now `[infra.plugins.apm]`

_Owner:_ Ifiok Jr. · _Introduced in:_ [a2c1046](https://github.com/leptoskit/leptoskit/commit/a2c1046eefd13e501c0f9b8b0b0f6b8290ffb285)

Route metrics and product analytics shared the name "analytics". The infra plugin that turns on route metrics, its settings and its command now say `apm`, so "analytics" means product analytics only:

| Before                       | Now                    |
| ---------------------------- | ---------------------- |
| `[infra.plugins.analytics]`  | `[infra.plugins.apm]`  |
| plugin `leptoskit.analytics` | plugin `leptoskit.apm` |
| `LEPTOSKIT_ANALYTICS_*`      | `LEPTOSKIT_APM_*`      |
| `lk infra analytics`         | `lk infra apm`         |

Rename the table in `leptoskit.toml`, and rename `LEPTOSKIT_ANALYTICS_READ_KEY` and `LEPTOSKIT_ANALYTICS_WRITE_KEY` wherever you keep them, such as your CI secrets.

The old names keep working until the next release, and each one prints a warning naming the new one. Setting both tables is an error. Until then, generated deployments also give the app the old variable names, so an app still on the previous `leptoskit_apm` keeps reporting. The generated CI workflow reads each key from its new secret name, or else its old one.

`leptoskit_config::infra::InfraAnalytics` is now `InfraApm`. The old name is a deprecated alias. Read the plugin with `InfraPlugins::apm()`, which takes either table.

#### Add cloud launch/deploy, storage config, and MCP tools

_Owner:_ Ifiok Jr. · _Introduced in:_ [94859ef](https://github.com/leptoskit/leptoskit/commit/94859efebd25f1bfb3f1c055c3172de4c309cad9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Adds `[cloud.storage.buckets.<name>]` configuration (`public`, `max_size_gb`) and updates the published `leptoskit.toml` JSON schemas.
- Adds `lk cloud launch`, `lk cloud deploy`, `lk cloud status`, `lk cloud logs [--follow]`, `lk cloud estimate`, and `lk cloud open`, wires `lk deploy` to dispatch to LeptosKit Cloud whenever `[cloud].project` is set, and adds Cargo-style external subcommand dispatch (`lk cloud <name>` → `leptoskit-cloud-<name>` on `PATH`, enabling `lk cloud platform`, `lk cloud worker`, and `lk cloud control`).
- Adds `--web-only` and `--cloud` flags to `lk new` and `lk generate app`, allows `--frontends` to combine with `--db`, `--auth`, `--web-only`, and `--cloud`, and falls back with a clear warning instead of hard-failing `lk dev` when `monosecret` is not installed.
- Exposes six cloud and database tools on `lk mcp` (`cloud_estimate`, `cloud_deploy`, `cloud_status`, `cloud_logs`, `cloud_secrets_list`, `db_check`) without ever returning secret values.

- **The groundwork for LeptosKit Cloud.** `leptoskit.toml` accepts a `[cloud]` table that says where LeptosKit Cloud should run your app and how big: a project, an optional region, and per-environment size, replicas, sleeping when idle and custom domains, plus the database's size and backups. Config checks it as it loads, with errors that name the table and key, such as a SQLite app asking for more than one replica, or sleeping while it serves live queries. The new `leptoskit_cloud` crate holds the shared types behind it: slugs, sizes, deployment states, the source archive a deploy will upload (deterministic, with secret files refused), and a monthly cost estimate for a `[cloud]` table. The cloud itself doesn't run yet, so nothing deploys there today. _Owner:_ Ifiok Jr. · _Introduced in:_ [403aaf0](https://github.com/leptoskit/leptoskit/commit/403aaf07e6df872150ffa904a48c1a9d55e1b6ed) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **`[native.ios] aps-environment` names the APNs environment an iOS app opts into: `development` or `production`, exactly Apple's entitlement strings.** Unset by default. _Owner:_ Ifiok Jr. · _Introduced in:_ [b782f13](https://github.com/leptoskit/leptoskit/commit/b782f1372a8b11ae1338a003c937282609188021) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **`[native.macos] aps-environment` names the APNs environment a macOS app opts into: `development` or `production`, exactly Apple's entitlement strings.** Unset by default. _Owner:_ Ifiok Jr. · _Introduced in:_ [b782f13](https://github.com/leptoskit/leptoskit/commit/b782f1372a8b11ae1338a003c937282609188021) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Add desktop window overlays and background modes

_Owner:_ Ifiok Jr. · _Introduced in:_ [9714421](https://github.com/leptoskit/leptoskit/commit/9714421722143255a82869b80b11b2b7be40f7ed) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- `leptoskit_plugin_window_state::desktop` adds Electron-class desktop windowing and lifecycle types: `WindowOptions` (with `floating_overlay` preset), `WindowLevel` (`Normal`, `Floating`, `AlwaysOnTop`, `Status`, `PopUpMenu`, `ScreenSaver`), `WindowChrome` (`Standard`, `Frameless`, `HiddenTitleBar`), `VibrancyMaterial` (macOS vibrancy and Windows Mica/Acrylic), `CloseBehavior` (`Quit`, `HideToTray`, `KeepRunningInBackground`, `Minimize`), `ActivationPolicy` (`Regular`, `Accessory`, `BackgroundOnly`), `TaskbarProgress`, `DockAttention`, `WindowController`, and `MemoryWindowController`.
- `leptoskit_config` adds `NativeMode::Background`, allows `menu-bar` and `background` startup modes across desktop platforms (`macos`, `windows`, `linux`), and adds the `[native.window]` configuration table (`DesktopWindowConfig`).

#### Add extension browser detection and full side panel API

_Owner:_ Ifiok Jr. · _Introduced in:_ [c4aa7df](https://github.com/leptoskit/leptoskit/commit/c4aa7df45dd07fbead27b9b05bba1d67ecfacd7f) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- `leptoskit_extension::browser` adds runtime browser detection (`ExtensionBrowser` covering Chrome, Edge, Brave, Opera, Arc, Vivaldi, Firefox, and Safari; `BrowserFamily`; `BrowserInfo`; `BrowserSwitch`; and `with_browser` test scoping).
- `leptoskit_extension::side_panel` adds full Chromium `chrome.sidePanel` and Firefox `browser.sidebarAction` support: `open_target`, `open_for_tab`, `close`, `toggle`, `is_open`, `set_options` / `get_options`, `set_behavior` / `get_behavior`, `get_layout`, `set_title` / `get_title`, and `capabilities`.
- Adds `leptoskit_extension::windows`, `leptoskit_extension::offscreen`, `leptoskit_extension::omnibox`, and `leptoskit_extension::native_messaging`.
- Adds `[extension].optional_permissions` and `[extension.side_panel]` `title` / `open_at_install` options to `leptoskit_config` and generated MV3 manifests.

- **JSON RPC wire and ambient context.** Queries and mutations speak JSON through serde on `POST /rpc/<name>`. `[rpc]` sets `path`, `live_path`, `transports`, and `default_transport`; the only transport is `json`. A query or mutation can omit its context argument and call `rpc::cx()` or `rpc::mutation_cx()`. _Owner:_ Ifiok Jr. · _Introduced in:_ [8bd1891](https://github.com/leptoskit/leptoskit/commit/8bd1891b8d987c9abe19128343e7107d706ecd88) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Meta Horizon Store publishing for Meta Quest

_Owner:_ Ifiok Jr. · _Introduced in:_ [f9e7c49](https://github.com/leptoskit/leptoskit/commit/f9e7c495e9fb4ef73cd8458d03b103a37083ff31) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Add `[publish.quest]` configuration and `leptoskit publish quest` to build a release-signed Meta Quest APK and upload it to Meta Horizon Store release channels (`alpha`, `beta`, `rc`, `store`, or subchannels) through Meta's `ovr-platform-util upload-quest-build`.

- Configures `app_id`, `channel`, `age_group` (`teens_and_adults`, `mixed_ages`, `children`), `draft`, and optional `obb`, `assets_dir`, and `debug_symbols_dir` in `[publish.quest]` with updated JSON schemas.
- Accepts `LEPTOSKIT_PUBLISH_QUEST_APP_SECRET` (preferred) or `LEPTOSKIT_PUBLISH_QUEST_TOKEN`, supports `LEPTOSKIT_OVR_PLATFORM_UTIL` overrides, redacts secrets from tool errors, and rejects x86-only ABIs before compiling.
- Defaults to `--draft` uploads until `--submit` is passed with an `age_group`, prints the remaining Meta Horizon Developer Dashboard steps (listing copy/art, Data Use Checkup, content rating, and VRC/Content review submission), and wires `quest` into the generated GitHub Actions `release.yml` workflow.

- **Multiple frontend applications in one workspace.** `leptoskit new --frontends landing,app,admin` scaffolds a `leptoskit.workspace.toml` with separate apps under `apps/` (landing and admin web-only; `app` keeps native hosts). Workspace applications may declare an optional `kind` (`landing`, `product`, `admin`, `server`) for tooling. Docs cover the multi-frontend layout; shared auth across frontends remains out of scope. _Owner:_ Ifiok Jr. · _Introduced in:_ [6fed659](https://github.com/leptoskit/leptoskit/commit/6fed65923cda6adbd7f8ac645ff2555ff34fb819) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Versioned native capability contracts

_Owner:_ Ifiok Jr. · _Introduced in:_ [442b38b](https://github.com/leptoskit/leptoskit/commit/442b38b81352231ebb9810f646247bd548ed353c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Native builds now resolve a typed host capability descriptor from the destination flavour, the plugin registrations they actually generated, and the non-secret plugin options. `native bundle` writes `capabilities.json` beside the bundle with a stable SHA-256 digest, and the mobile host embeds the same descriptor in `codepush.json`.

`[native]` gains `required-plugins`, `optional-plugins`, `required-capabilities`, and `optional-capabilities`. A required plugin or capability the selected host cannot run fails the build before packaging, regardless of `missing-plugins`; an optional omission warns with the platform and reason. Existing `plugins` and `missing-plugins` keep their behavior when no requirement lists are set, and a capability declaration never grants access.

Signed releases carry versioned required/optional requirements in `runtime.json`. The installed host checks them against its own descriptor before staging or activating an update; unsupported, unknown, or experimental-without-opt-in requirements are refused. Releases built before this format still pass the legacy ABI, shell, and plugin checks and are reported as legacy, never as verified-compatible. Unknown contract versions and conflicting or duplicate entries are rejected.

Guest requirements bind the bridge protocol as well as the rendering ABI. Explicitly optional plugins no longer enter the legacy required-plugin list. Watch preparation checks requirements before writing its stubs and emits a descriptor; standalone bundles place host evidence beside the output directory.

Updates whose older-style plugin grants have no available implementation report `incomplete` while preserving the existing missing-plugin fallback. Explicit required entries still reject unavailable plugins; explicit optional entries may be omitted. A versioned host descriptor must agree with its own grant list before it can check a release.

Generated iOS and Android update controls show whether host requirements were checked, plugin availability remains incomplete, or only legacy checks ran. A missing report from an older runtime is shown as unreported. None of these states claims that the updated app passed device tests.

The descriptor also names `host.timer` where the generated host enables the reserved `leptoskit.timer` plugin, so `required-capabilities = ["host.timer"]` fails before packaging on hosts that run no guest and is checked by code push on older store builds.

#### An app's own fonts on every platform

_Owner:_ Ifiok Jr. · _Introduced in:_ [b4744bd](https://github.com/leptoskit/leptoskit/commit/b4744bd432011c953a8a1a932f3306b270eed0ef) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Declare the typefaces an app bundles once, in `leptoskit.toml`, and choose one with the class the web already uses:

```toml
[theme.fonts.hand]
family = "Skribble Noto Sketch"
faces = [
	{ file = "fonts/NotoSketch-Regular.ttf" },
	{ file = "fonts/NotoSketch-Bold.ttf", weight = 700 },
	{ file = "fonts/NotoSketch-Italic.ttf", style = "italic" },
]

[theme.fonts.display]
faces = [{ file = "fonts/Recursive.ttf", weight = [300, 1000] }]
```

`font-[var(--hand)]` now draws the family on the web, iOS, Android, and macOS, and every text inside the element inherits it. Faces are matched by weight and style as `@font-face` rules are, a variable face draws the weight asked for on its `wght` axis, and layout measures each label in the face that draws it.

- The build checks every declared file and stops with an error naming the `[theme.fonts]` entry and the path it looked at when a file is missing or isn't a TrueType or OpenType font.
- Native builds write `fonts.json` beside the app bundle; the generated iOS, Android, and macOS hosts register the files before their first layout. The web build writes and links `leptoskit-fonts.css`.
- `leptoskit_native::fonts` holds the manifest, the face selection, and `install` for hosts written in Rust; `NativeProps::font_family` and `TextStyle::{italic, face}` carry the choice to measurement and drawing. `font-sans`, `font-serif`, and `font-mono` now return to the system font on native platforms.
- The AppKit and UIKit backends draw and measure declared faces once installed. The host text measurer's C ABI gains the face to measure in, and `lk_fonts_install` and `lk_fonts_select` let Swift and Kotlin hosts install the manifest and choose faces exactly as layout does.
- Windows, Linux, HarmonyOS, watchOS, the terminal, and the Rust `leptoskit_android` backend still draw the system font.

#### Push-enabled hosts now work the way the notifications guide describes.

_Owner:_ Ifiok Jr. · _Introduced in:_ [7f60843](https://github.com/leptoskit/leptoskit/commit/7f60843eba43202f72117226374f71d7b4f6528d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

**Android.** The scaffold's Gradle script applies Google's services plugin by id (`apply(plugin = plugin)`); the earlier `apply(plugin)` asked Gradle for a script file of that name and failed every push-enabled build. An app scaffolded with the earlier line gets a generation error that names the one-word change. The generated messaging service is declared with the `com.google.firebase.MESSAGING_EVENT` intent filter, so Firebase delivers token refreshes to it instead of to its own default service. The manifest names a default notification channel, `leptoskit.notifications.default`, which the notifications plugin creates at startup, and the notification icon when `[app.icons] notification` generated one. Release builds get R8 keep rules for the Firebase names the plugin looks up by reflection, the plugin finds the task's listener methods on the public `Task` type, and Firebase without configuration answers `firebase-not-configured` even when its exception arrives wrapped by the reflective call.

**Android channels.** The FCM transport sends `android.channel_id` under the `leptoskit.notifications.` prefix the plugin creates channels with, so a send that names `inbox` reaches the channel the app configured as `inbox`. An id that already carries the prefix is sent unchanged.

**iOS and macOS.** The permission request asks for alerts, badges, and sounds, so a push's `aps.badge` and `aps.sound` take effect where the person allows them; it asked for alerts only.

**macOS.** A push-enabled Mac app (`[native.macos] aps-environment`) now needs `[native.macos] provisioning-profile`, a new setting naming the profile to embed: Apple's push entitlement is restricted, and macOS refuses to launch an app that claims it without a matching embedded profile. Generation stops without the profile. `leptoskit build --platform macos` embeds it at `Contents/embedded.provisionprofile` and signs with the identity in `LEPTOSKIT_MACOS_IDENTITY`, refusing to ad-hoc sign; `--release --unsigned` builds without the push entitlement. `leptoskit publish macos` embeds the profile before signing with the Developer ID identity. This follows Apple's signing rules and has not been run against a real Apple developer account. Apps without `aps-environment` generate and sign exactly as before.

**Web.** The receiver worker claims the pages already open when it activates, so a click can route the tab a person enrolled from, and a click on an action button adds the button's id to the opened address as `lka`.

The guide's samples no longer stop on iOS and macOS at `configure_channel` or enroll after a refused permission, and it now covers Web Push on iPhone and iPad needing a Home Screen install, combining the receiver with an app's own service worker, which `aps-environment` value an iOS build wants, and the entitlement a time-sensitive push needs.

- **Publish to the Solana dApp Store.** `[publish.solana]` adds Solana Mobile's store for Seeker and Saga phones to `leptoskit publish`: without `--submit` the run builds the release-signed APK with your dApp Store keystore, checks the listing text and images, the signing key (which must differ from Google Play's), the `arm64-v8a` build target, and the publishing wallet's balance (0.016 SOL minimum, through one RPC call that may only warn on an outage), and sends nothing, because Solana Mobile's official `dapp-store` tool has no draft stage; with `--submit` it runs that tool against the Publisher Portal with the APK, the wallet keypair, and "What's New" from `store/en-US/release_notes.md`, the portal API key held only in that one tool's environment. The keystore reuses the release-signing variables under `LEPTOSKIT_SOLANA_*` names, `leptoskit publish credentials` lists the six new credentials, and the generated release workflow sets up Node and decodes the keystore for it. _Owner:_ Ifiok Jr. · _Introduced in:_ [78d16fe](https://github.com/leptoskit/leptoskit/commit/78d16feec6021830c6a57befe95ca0eb4b06bae9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### `[rpc].path` and `[rpc].live_path` decide where routes serve

_Owner:_ Ifiok Jr. · _Introduced in:_ [8bd1891](https://github.com/leptoskit/leptoskit/commit/8bd1891b8d987c9abe19128343e7107d706ecd88) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`RpcConfig.path`, `live_path`, and `transports` were accepted and validated but no server read them: every app served `/rpc` and `/live` whatever the config said. Now they decide the mounts, once, at the app's entrypoint.

The generated app reads `[rpc]` from `leptoskit.toml` and applies it: operation routes serve at `path` (with the JSON routes kept on the legacy `/api` prefix while JSON is a transport), and `Server::rpc_config` carries the resolved live mount through `Server::live`. `Live` takes the same config, so a router built by hand mounts the socket at `live_path` — `/live` while the config stays at its defaults — with its server-sent events and frame posts right next to it. `path` without `live_path` moves the socket to `{path}/live`; an explicit `live_path` mounts it anywhere.

`leptoskit rpc spec` exports the configured live mount, so regenerated clients open their socket where the app serves it. Generated HTTP calls still name the compile-time `/rpc/<op>` route: keep the default `path` when generated clients call the app directly, and use a custom one behind a proxy or gateway that remounts the prefix.

#### Wearable and smartwatch support across watch OSes and BLE

_Owner:_ Ifiok Jr. · _Introduced in:_ [5b1f3ba](https://github.com/leptoskit/leptoskit/commit/5b1f3ba88e456a3bd5b427603bda36022781444d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Adds sensor-first wearable application APIs, watch host packaging, and wearable biometric/companion/BLE plugins:

- **`leptoskit_watch`**: adds `WatchKind::HarmonyOs`, Samsung Galaxy Watch and Huawei Watch viewport presets, and the sensor-first `WearableApp` API (`WearableStream`, `SamplingPolicy`, `DeliveryMode`, `WearableStatus`, `WearableSurfaceMode::AutoStatus` / `Custom`, and per-OS `required_permissions()`).
- **`leptoskit_plugin_health`**: adds `SkinTemperature`, `ActiveCalories`, `Distance`, and `FloorsClimbed`; enables `HealthKit` on watchOS alongside iOS; adds HarmonyOS `HealthPlugin.ts` (`@kit.HealthServiceKit`).
- **`leptoskit_plugin_wearable`**: new direct on-watch live & passive biometric sensor plugin covering Wear OS Health Services (`PassiveMonitoringClient`, `MeasureClient`, `SensorManager`, plus optional Samsung Health Sensor SDK runtime hook), watchOS (`HKWorkoutSession`, `HKLiveWorkoutBuilder`, `HKObserverQuery`, `CMPedometer`), and HarmonyOS Wearable (`@kit.SensorServiceKit`).
- **`leptoskit_plugin_watch_sync`**: new bidirectional phone ↔ watch companion sync plugin over Apple `WatchConnectivity`, Android/Wear OS Wearable Data & Message Layer, and Huawei Wear Engine.
- **`leptoskit_plugin_ble`**: new BLE GATT central plugin (`CoreBluetooth`, Android/Wear OS `BluetoothGatt`, HarmonyOS `@kit.ConnectivityKit`) with pure-Rust Bluetooth SIG decoders for Heart Rate + RR-intervals/RMSSD, Pulse Oximeter (`SpO2`), Health Thermometer, Battery, Running Speed & Cadence, and Cycling Power.
- **HarmonyOS plugins**: adds ArkTS implementations for `battery`, `thermal`, and `pedometer`.
- **`leptoskit_config` & `leptoskit_cli`**: adds `[native.wearos]`, `[native.watchos]`, and `[native.harmonyos]` configuration tables; upgrades `wearos` to build Android APKs with Wear OS manifest transformation (watch feature, standalone metadata, tiles/complications); upgrades `watchos` to generate watchOS Xcode build files and invoke `xcodebuild`; updates HarmonyOS host generation to emit configured `deviceTypes` (including `"wearable"`) and `requestPermissions`.

#### Describe independently configured applications

_Owner:_ Ifiok Jr. · _Introduced in:_ [b47bc2e](https://github.com/leptoskit/leptoskit/commit/b47bc2e41920c89e7382665a7fccab1c9508de9d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Add a separate `leptoskit.workspace.toml` manifest and `lk workspace explain` / `check`. Each application references its own configuration. Startup dependencies are validated independently of call bindings, so bidirectional calls do not become readiness cycles. Unknown references, escaping paths, repeated configurations, conflicting managed identities, and duplicate binding variables fail before a build starts.

The versioned report exposes only selected configuration and environment variable names. It explicitly marks artifacts, API compatibility, database ownership, service identity, and deployment as not checked. Workspace inspection runs no plugin programs or build tools. Image creation, binding injection, change impact, and release orchestration remain future consumers of this graph.

#### Augmented and virtual reality, and Meta Quest apps

_Owner:_ Ifiok Jr. · _Introduced in:_ [996f9b1](https://github.com/leptoskit/leptoskit/commit/996f9b1814996e5f6b3f565803d53266c3359e78) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The new `leptoskit_xr` crate and its `xr` plugin put an app in the real world. Start a session in the best mode the device has — `PhoneAr` through ARKit on iOS and ARCore on Android, `ImmersiveVr` and `ImmersiveAr` on headsets through OpenXR, WebXR in the browser, or `Orientation`, which turns the view with the phone on any device — and read a stream of frames: where the viewer is, each view's projection, the floors, tables, and walls found so far, pinned anchors, the room's light, and controllers and hands. Hit tests find where a tap or a controller's ray meets the real world, against planes and, on phones that measure it, the depth of the room. The camera and depth pictures stay in the native app for the renderer, and the frames your code receives are capped at `[native.plugin-options.xr] max-frame-rate`, always the newest. A recording replays a session exactly, for tests and simulators, with `replay = "…"`.

`leptoskit build --platform quest` builds the Android project as a Meta Quest app, with the manifest Horizon OS expects: OpenXR, head tracking, optional hand tracking and passthrough, the supported headsets, and a full-screen immersive launcher. `[native.quest]` configures it, and `leptoskit dev --platform quest` installs onto a connected headset.

With the `3d` feature, `host::scene3d::draw` draws a `leptoskit_3d` scene into a session: the camera picture behind it, real-world depth hiding what is behind real things, and one view per eye on a headset.

The backends build for their platforms but have not yet run on a device, so treat them as experimental.

### Fixes

- **Keep graph placement separate from application frontends.** Graph artifact placement uses `[infra.frontends.<name>]`. Application build frontends keep their existing top-level `[frontends.<name>]` contract. This avoids colliding configuration types when named application targets and deployment graphs are used in the same toolkit. Graph unit identifiers such as `frontends.docs` and all ownership, route and recovery checks are unchanged. _Owner:_ Ifiok Jr. · _Introduced in:_ [7c788ae](https://github.com/leptoskit/leptoskit/commit/7c788ae0d8522dc8f0576961ef4bcb9121603f70) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **More ergonomic multi-frontend scaffold.** `--frontends` alone scaffolds landing, app, and admin. Ports are stable per kind. The product app under `apps/app` uses the workspace name as its Cargo package. Frontend names trim whitespace and accept ASCII case; `ApplicationKind` gains `FromStr`, `Display`, and helpers used by the scaffold. Each frontend app uses the same file-router defaults as a normal `leptoskit new`. _Owner:_ Ifiok Jr. · _Introduced in:_ [fa8c81a](https://github.com/leptoskit/leptoskit/commit/fa8c81afb142de65ec3b1f0908c787ac164cb306) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Launch iOS and Android apps in upright portrait.** Set `orientation = "portrait"` under `[native]` to request upright portrait in the generated Android launcher manifest and the iOS app's supported orientations for iPhone and iPad. The setting also works with app-owned native wrappers and takes effect when you rebuild the native app. On iPad it requests full-screen compatibility. Omit the setting to use the host's current orientation declarations. _Owner:_ Ifiok Jr. · _Introduced in:_ [57a99d2](https://github.com/leptoskit/leptoskit/commit/57a99d2aca373ce6b98cd47fc3bc95441ee8c868)

#### Accept managed registries with explicit ports

_Owner:_ Ifiok Jr. · _Introduced in:_ [b47bc2e](https://github.com/leptoskit/leptoskit/commit/b47bc2e41920c89e7382665a7fccab1c9508de9d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Managed image configuration accepts a registry hostname with a numeric port and an image repository under that registry. Invalid ports, embedded credentials, paths in registry authorities, and tagged image repositories remain rejected.

Verified image packaging accepts `--service <infra.name>` to include Kamal’s required service label in the independently pinned image configuration. Reusing an image checks the label along with the rest of that configuration.

Deployment accepts Docker’s null defaults for absent Podman `Cmd`, `OnBuild`, and `Volumes` inspection fields while still requiring the exact content-addressed image ID. Non-null changes remain rejected.

#### Immersive sessions from Meta Quest panel apps

_Owner:_ Ifiok Jr. · _Introduced in:_ [e897f31](https://github.com/leptoskit/leptoskit/commit/e897f31c27dbc9cb0c39378f56f705e9ef8e83f8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A Quest app now draws its 3D scene into the headset. Start an `ImmersiveVr` or `ImmersiveAr` session and choose the scene with the new `Session::present(Some(scene_id))`: each eye sees the scene from the player's eye, over passthrough in `ImmersiveAr`. An app built with `[native.quest] immersive = false`, a 2D panel, opens an immersive activity over the panel for the session and comes back to the panel in Horizon Home when the session ends, while its code keeps running and receiving frames.

`leptoskit build --platform quest` declares that activity in every Quest app, marks a panel app's launcher with Horizon OS's 2D category and targets Horizon OS v69, and turns on `leptoskit_xr`'s new `quest` feature (or any async plugin's `quest` feature). For hosts that draw scenes themselves, `leptoskit_3d::host::Hub::draw_scene` draws a scene on another device, such as a headset's, and `Hub::forget_device` moves scenes off it again.

None of this has run on a headset yet.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_config: project configuration

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_config` loads and validates `leptoskit.toml`: app identity and platforms, server and build settings, native targets and plugin grants, code push channels, routes, translations, the database, sign-in, infrastructure, browser extensions, store publishing, plugins, formatting, and lint settings.

The CLI, build pipeline, dev server, and native hosts all read the same typed configuration, so they agree on what the app is. Unknown keys fail at load time instead of being ignored. The schema is versioned (version 0, unstable until version 1); `leptoskit migrate` upgrades an older file, and the `schema` feature generates its JSON Schema.

### Features

#### Try native plugins written only in Rust

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #506](https://github.com/leptoskit/leptoskit/pull/506)

Set `native.experimental-rust-plugins = true` in `leptoskit.toml` to use the experimental pure-Rust `clipboard` and `haptics` plugins on iOS, macOS, and Android in place of their Swift and Kotlin versions. Without the setting, builds keep the Swift and Kotlin versions.

A plugin of your own can do the same in its `[package.metadata.leptoskit.runtime]` tables. With `rust-context = true`, its factory receives a `leptoskit_bridge::AppContext`, whose `platform()` lends the host's native handles: the `JavaVM` and app `Context` on Android, and the on-screen view controller on iOS and macOS. With `rust-main-thread = true`, its calls run on the platform's UI thread, which UIKit, AppKit, and most Android UI APIs require (`App::install_main` installs such a plugin by hand). Mark a platform's registration `experimental = true` to use it only when the setting is on.

- **Theme tokens in leptoskit.toml and deeper CSS var().** `[theme.colors]` and `[theme.lengths]` in `leptoskit.toml` name design tokens that `Theme::install_maps` loads into the process-wide Theme map. Arbitrary color and length utilities accept `var(--name)`, one nested `var()` fallback, and `/opacity` on color vars. The web adapter prepends `Theme::css()` so the browser sees the same `:root` custom properties native resolves through Theme. Tailwind `@theme` / `tailwind.config` files remain unsupported. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #538](https://github.com/leptoskit/leptoskit/pull/538)

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
