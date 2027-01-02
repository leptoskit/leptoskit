# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## Unreleased

### Features

#### Generated hosts deliver app-shortcut launches

New iOS, Android, and macOS hosts call `noteLaunch` for home-screen quick actions, launcher shortcuts, and dock-menu picks when `app-shortcuts` is selected.

Android activities use `singleTop` so a warm shortcut launch reaches `onNewIntent`.

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Breaking changes

#### Run local Android apps with apksim

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2007](https://github.com/leptoskit/leptoskit/pull/2007)

With Google’s Android CLI on an Apple Silicon Mac or x86-64 Linux, `lk dev --platform android` and `lk device boot` can start one APK without a VM. Screenshots, input, snapshots, hot reload and DevTools use the running instance. Use `--android-runtime emulator` for a full Android virtual device.

You can switch projects without shutting down apksim. Starting a different app stops the previous one. Debug Android builds for arm64 on Apple Silicon Macs use mio’s pipe waker so DevTools can finish a hot reload.

`lk test run` runs self-terminating test APKs in apksim. Standalone test programs still need a device or emulator with a shell.

**Breaking Rust API change.** Add `android_runtime: None` to `cli::Command::Dev`, `dev::Options`, `testing::RunArgs`, `device::DeviceCommand::Boot` and `control::Step::StartEmulator`. Wrap an existing boot ID in `Some`, or use `None` for local Android. Handle `inventory::DeviceKind::AndroidApksim` in exhaustive matches.

#### Start mobile devices in the background

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1983](https://github.com/leptoskit/leptoskit/pull/1983)

`leptoskit dev` and `leptoskit device boot` now start Android emulators and iOS simulators without opening a window. Screenshots still work. Pass `--headful` to see a new device, or set `target.headless` to `false` in a control document. On SSH the window opens on the remote host.

`dev` prints the device ID and the command to shut it down. Running devices stay as they are. Android tests also skip the boot animation when they start an emulator.

On Apple Silicon Macs, new local headless Android emulators use the host GPU at 30 Hz. Set `LEPTOSKIT_EMULATOR_PROFILE=full` to keep the usual renderer and refresh rate without opening a window.

**Breaking Rust API change.** When constructing `leptoskit_cli`'s `dev::Options`, `cli::Command::Dev` or `device::DeviceCommand::Boot`, add `headful: false` for the new default. Use `headful: true` to keep the previous visible `dev` launches. In exhaustive patterns, bind `headful` or use `..` to ignore it.

#### Record a mobile screen on demand

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1983](https://github.com/leptoskit/leptoskit/pull/1983)

Run `lk device record clip.mp4 --device emulator-5554 --seconds 5` to capture a local Android phone or emulator. For an iOS simulator, use its UDID and a `.mov` path. Both work without a window. The `device_record` step saves the clip as an artifact in JSON and MCP control runs.

**Breaking Rust API change.** If you match these enums exhaustively, add an arm for `leptoskit_cli::device::DeviceCommand::Record { target, path, seconds }` or `leptoskit_testing::control::Step::DeviceRecord { seconds }` in the corresponding match.

### Features

#### Commands on a Mac go to the app you used last

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1811](https://github.com/leptoskit/leptoskit/pull/1811)

Every command on a Mac had to name its app, and `lk device open TextEdit --kind macos --show` failed because it didn't. Now `open` is enough: the commands after it, from the same directory, are for that app. `--app` turns to another one. Documents and the MCP tools do the same after an `open_app` step.

- `lk device enter-text "Save As" "/Users/ada/Notes/list"` saves a file under a full path. It goes to the folder and then types the name. Before, macOS opened its field for a folder in the middle of the path, and the file got a name such as "Users/ada/Notes/list".
- `lk device press-key shift+right --times 6` presses a key several times, and so does `"times": 6` in a `press_key` step.
- A screenshot shows only the app's windows, and no longer the whole screen with everything else in grey. On a large screen, or with two of them, an app was too small in it to read. It has one pixel for each point and says what to add to a place in it to click there. The one with all of a Retina screen's pixels is beside it, with `-2x` in its name.
- `tap "Save As…"` holds `option` for menu items that show only then. Before, the click hit "Duplicate", which is in the same place.
- `tap --at -201,-730` clicks on a screen to the left of the first one, or above it. The command line took such a place for an option.
- A snapshot after a click on a Mac says when nothing changed, and that the app may list the element in the wrong place. Apple's Chess does that with its squares.
- A snapshot keeps the line breaks of a text, as `\n`. Before, all its lines ran together.
- `tap "closed"` on a word inside a text says which input has it, and how to select it there with `cmd+f`.
- A command for an Android device no longer waits until Xcode's tools have listed their simulators and iPhones. On one Mac that took 23 seconds each time.
- `lk device list` says that commands on a computer need an app.
- `tap "Three"` finds the calculator's key "3", because a snapshot shows its id: `button "3" id=Three`.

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

#### A project's logo from the app's own icon

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1843](https://github.com/leptoskit/leptoskit/pull/1843)

When `lk cloud deploy` or `lk cloud launch` ships a project that has no logo, the CLI now uses the app's icon as its logo once the deployment is accepted, and says so on one line: `Used assets/icon.svg as the project's logo. Change it in the project's settings.` It looks at `app.icon` or `[app.icons]`, then `[app.icons.web].favicon`, then `icon.svg`, `logo.svg`, `favicon.svg`, `apple-touch-icon.png`, `icon.png`, `logo.png` and `favicon.png` in the app's folder and its assets and public folders. A PNG from 32 pixels or an SVG of any shape is drawn whole on a clear 256-pixel square.

It never replaces a logo, and after someone removes a project's logo deploys don't bring it back until someone sets one again. An icon outside the project, over 10 MB, or one that can't be drawn is skipped, with one line saying why when it's the one `leptoskit.toml` names; an SVG never reads other files while it's drawn. Nothing about the logo fails, slows or changes a deploy, and `--json` output is the same as before.

The control plane has a new mutation, `suggest_project_picture`, which needs the `Deploy` permission (so a `deploy` token may call it) and answers `SuggestedPicture { used, project }`, and projects remember when their logo was removed. An SVG app icon that isn't square is now centred in the generated icons instead of drawn from the top-left corner.

- **Add lk cms CLI, MCP tools, and slot inventory.** Adds the `lk cms` command group (`init`, `audit`, `list`, `get`, `set`, `publish`, `rollback`, `export`, `import`), six developer MCP tools (`cms_audit`, `cms_list`, `cms_get`, `cms_set_draft`, `cms_publish`, `cms_rollback`) in `lk mcp`, and `leptoskit_lint::discover_cms_slots` for pre-deploy typed-slot audits and orphaned store-key detection. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1924](https://github.com/leptoskit/leptoskit/pull/1924)
- **Add CMS releases, self-host Cloud, and infra init/up CLI.** Expand `lk cms` with `add`, `create`, `update`, `unpublish`, `history`, `diff`, `preview`, `release`, `redirect`, `media`, `promote`, `schema`, and `studio`, and add six matching `lk mcp` CMS tools (`cms_search`, `cms_diff`, `cms_history`, `cms_create_preview_url`, `cms_release_publish`, `cms_redirect_add`). Add Phase 6 deployment ergonomics: `lk cloud self-host init|up`, `lk cloud launch --template`, `lk cloud eject`, `lk infra init|up`, and `lk new --template`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1935](https://github.com/leptoskit/leptoskit/pull/1935)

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

#### See and resolve crashes in the admin and with `lk crashes`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1970](https://github.com/leptoskit/leptoskit/pull/1970)

The admin's Analytics area has a Crashes page. It lists the crashes your app reported, grouped by cause, the latest first. A crash's page shows its stack, its versions, and its newest reports, and there you can resolve, ignore, or delete it.

`lk crashes` shows the same in the terminal while `leptoskit dev` runs in your project:

```sh
lk crashes
lk crashes show <id>
lk crashes resolve <id> --version 1.4.1
```

`lk mcp` has a `crashes` tool, so your coding agent can read them. It can't change them.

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

- **Agents can double-click.** `lk device double-tap "Report"`, or `double-click`, taps an element twice in a row: on a Mac it opens a file in Finder or selects a word in a text, on a phone it zooms in on a map or a photo, and a web page gets a `dblclick`. `--at 120,300` does it at a place. In documents and for the MCP tools the steps are `double_tap` and `double_tap_point`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1811](https://github.com/leptoskit/leptoskit/pull/1811)

#### Add enforced native/desktop host verification, containerized reproducible Wasm guest builds, and out-of-page browser extension verification:

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1801](https://github.com/leptoskit/leptoskit/pull/1801)

- Explicit fail-closed `GuestVerificationMachine`, immutable `HostVerificationStatus`, `AllowedPluginsPolicy`, and `wasm32`-compatible `BrowserVerifier` in `leptoskit_codepush::verify`.
- Host-owned `PluginPolicy` allowlist enforced inside `leptoskit_wasm` (`resolve` and `submit`) and automatically preserved across `WasmHost::replace_guest` code-push updates.
- Verified desktop code push unlocked in `leptoskit_cli` (`rust_desktop`) when `[codepush.provenance]` is valid, emitting host-owned provenance pins and `PluginPolicy` enforcement into generated `registrant.rs`, plus host-owned GTK4 verification chrome in `leptoskit_gtk::verification`.
- Containerized offline double-build Wasm guest builder `lk verify guest-build` for reproducible `wasm32-unknown-unknown` bundles.
- Out-of-page verification badge and report helper in `leptoskit_extension::verify`.

#### One Apple push key for all your apps

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1989](https://github.com/leptoskit/leptoskit/pull/1989)

An organization on LeptosKit Cloud can store its Apple push key once:

```sh
lk cloud notifications apple-key set --team-id DEF4567890 --key-id ABC1234567 < AuthKey_ABC1234567.p8
```

Each of its apps that sets `LEPTOSKIT_NOTIFICATIONS_APNS_TOPIC` and no key of its own is then pushed with it. An app that names another Apple team isn't, and no other organization ever is. The key is encrypted and can't be read back. Only an owner or an admin can set it. A script needs an API token with the new `shared_keys` scope, which does nothing else.

The notifications service now also accepts an APNs key that lost its line breaks, as a one-line secret field leaves it.

- **Drag an icon or a row somewhere else.** `lk device drag "@e3" 200,640` picks something up and puts it down elsewhere: an app's icon, a row of a list, or a card on a website. Each end is a ref, visible text, or a point, and `--before` or `--after` puts a row between two others in its list. `swipe` can't do that, because it moves at once and the page scrolls instead. On a website the pointer moves in small steps, so pages that follow it themselves notice the drag too. Agents have the same step as `drag` in `lk mcp serve`. On Android the finger keeps still long enough at the end for the newest Chrome to drop a card. A slow `swipe` through a driver, as on an iPhone, no longer takes twice the time it was given. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)
- **Plan a release from a reviewed Git tree.** Use `lk release plan --request-sha256` with `--merged-commit` to plan from a request approved before the merge commit existed. The planner checks the request bytes, checked-out commit and Git tree before comparing the candidate with the shipped build. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1518](https://github.com/leptoskit/leptoskit/pull/1518)
- **Stage a signed guest update for one native build.** Use `lk release deliver` with an approved request digest and a rollout policy to stage the verified guest in a local release store. An identical retry resumes an interrupted delivery. The command never uploads files. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1518](https://github.com/leptoskit/leptoskit/pull/1518)

#### Send yourself a test notification

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1977](https://github.com/leptoskit/leptoskit/pull/1977)

`lk cloud notifications test` sends a test notification to your own devices in an app on LeptosKit Cloud. If none of them gets it, the command stops at the step that failed and says what to do:

```text
ok      LeptosKit Cloud serves this app's notifications
ok      You have an account in the app
ok      The notifications service took the test
failed  You have a device with notifications on
        you have no device with notifications on in this app: open it on the device, sign in, turn notifications on there, and run this again
```

It finds your account in the app by an address you have confirmed on LeptosKit Cloud and in the app, and can't send to anyone else. The text is fixed and shows nothing from your app. An API token can't send one.

#### Set code push independently for each app target

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1518](https://github.com/leptoskit/leptoskit/pull/1518)

Use `[targets.<name>.codepush]` to replace the app-wide settings for one target. Keep store targets disabled and opt in to a strict internal iOS or Android track, or a direct Android track. The release planner and evidence checks use the target's policy at each commit. Targets without an override retain the existing root settings.

Rust callers using exhaustive `TargetConfig` literals need to add `codepush: None` to keep the app-wide policy.

#### Turn push on at Apple from the command line

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1991](https://github.com/leptoskit/leptoskit/pull/1991)

An iPhone app that signs by hand had to get the Push Notifications capability in Apple's developer account by hand. Turning it on there makes the app's provisioning profile invalid, so the next release could fail to sign.

`lk publish apple-push` now does both steps: it turns the capability on for the app's bundle ID and creates the profile that replaces the old one.

```sh
lk publish apple-push --out ~/keys/demo-push.mobileprovision          # lists the changes
lk publish apple-push --out ~/keys/demo-push.mobileprovision --apply  # makes them
```

- Without `--apply` it only reads from Apple, and lists each change and every profile that becomes invalid.
- It deletes nothing at Apple and never overwrites a file. The new profile's file is refused inside the project's repository.
- A second run finds push on and the new profile active, and changes nothing.

The push setup guide, under "Turn push on at Apple", has the order that keeps releases working while the profile is replaced.

#### Audit a project with `lk verify audit`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1796](https://github.com/leptoskit/leptoskit/pull/1796)

Add anti-obfuscation lint rules, project safety auditor (`lk verify audit`), verification MCP tools, and agent auditing skill reference:

- `leptoskit_lint`: implements six opt-in anti-obfuscation rules (`no_dynamic_eval`, `no_opaque_inline_js`, `no_unpinned_external_assets`, `no_raw_env_secret`, `no_response_cloaking`, `no_opaque_build_script`) wired to `[lint].auditability`, plus the explicit `AuditMachine` project auditor (`audit_project`) that cross-checks `Cargo.lock` telemetry crates against `[verify.capabilities].tracking`.
- `leptoskit_cli`: adds `lk verify audit`, adds four verification MCP tools (`verify_live_site`, `verify_deployment_policy`, `audit_project_safety`, `verify_receipt`), and embeds the new `verification-and-auditing` reference in `lk skill`.

#### Declare what `lk verify` checks in `leptoskit.toml`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1793](https://github.com/leptoskit/leptoskit/pull/1793)

Added `[verify]` and `[verify.capabilities]` configuration in `leptoskit.toml` alongside `[lint] auditability` anti-obfuscation rule knobs so projects declare their repository, trusted deployment keys, transparency log, tracking posture, egress allowlist, and secret purposes in one place.

Added `leptoskit_codepush::verify` with reusable, `wasm32`-compatible DSSE signing, RFC 6962 Merkle transparency log inclusion and consistency proofs with an anti-equivocation monitor, canonical frontend asset and capability manifests with SHA-384 SRI, and an explicit observable `VerificationMachine` state machine deriving `TrustLevel` strictly from verified claims.

Upgraded `lk verify deployment` to support Deployment Policy v3 (binding frontend asset trees, API specs, capability manifests, and transparency checkpoints) with `--json` state-machine output, added `lk verify init`, and allowed `lk verify build` to derive recipes automatically from `[verify]` in `leptoskit.toml`.

#### Add Trust Score (`lk verify score`), endpoints, and MCP tool

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1873](https://github.com/leptoskit/leptoskit/pull/1873)

Added a deterministic, fail-closed, anti-gaming 100-point Trust Score (`TrustScoreMachine` and `TrustScoreReport`) across four pillars (Codebase Auditability & Honesty, Verifiable Routes/Contracts/Hardening, Reproducible Supply Chain & Transparency, and Deployment & Runtime Attestation) with major boosts for verifiable routes and `LeptosKit` Cloud `[cloud.verify]` deployments:

- `leptoskit_codepush::verify::trust_score`: `wasm32`-compatible `TrustScoreMachine`, 100-point rubric, anti-gaming penalties/caps (`capability_mismatch`, `response_cloaking`, live verification failure, inflated remote `trust-score.json`), and prioritized `UpgradeRecommendation` steps.
- `leptoskit_axum::verification`: `VerificationAssets::with_trust_score` / `.with_trust_score_file` serving `/.well-known/leptoskit/trust-score.json` tagged `self_reported`.
- `leptoskit_cloud::server::verify`: `CloudWitnessService::set_origin_trust_score` and edge-owned `/.well-known/leptoskit/trust-score.json` tagged `platform_witnessed`.
- `leptoskit_cli`: `lk verify score [PATH]` (offline + live `--origin`, `--cloud-witness-key`, `--write-artifact`, `--min-score`, `--json`) and `verify_trust_score` in `lk mcp`.

#### Verify a live site with `lk verify live`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1795](https://github.com/leptoskit/leptoskit/pull/1795)

Add end-to-end live web verification, Subresource Integrity (SRI), strict CSP, well-known verification routes, and RFC 9421 / RFC 9530 signed HTTP receipts:

- `leptoskit_codepush::verify::receipts`: `wasm32`-compatible RFC 9530 `Content-Digest` and RFC 9421 Ed25519 HTTP Message Signatures with request-nonce binding and the explicit fail-closed `ReceiptMachine` state machine.
- `leptoskit_web`: Subresource Integrity (`integrity="sha384-..."`, `crossorigin="anonymous"`, and SRI-checked Wasm `fetch`) on `ShellOptions`, plus the deterministic strict `ContentSecurityPolicy` builder.
- `leptoskit_axum`: `verification_router` serving `/.well-known/leptoskit/*`, `strict_csp_from_capabilities` / `strict_csp_layer`, and `signed_receipts_middleware` (`ReceiptSigner`).
- `leptoskit_cli`: `lk verify live <origin>` verifying signed policies, Merkle transparency proofs, live served frontend asset hashes, HTML CSP/SRI posture, capability manifests, and signed HTTP receipts.

#### Your app's fonts on Linux and Windows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1880](https://github.com/leptoskit/leptoskit/pull/1880)

Text on Linux and Windows is now drawn and measured in the fonts `[theme.fonts]` declares, chosen with the same `font-[var(--name)]` class as everywhere else. Before, both drew every text in the system font and said nothing. An app you already have needs no change to its own files: build it again. Its texts take the room the font needs, so lines can become longer or shorter than they were.

Not supported yet:

- Windows draws a variable font at the one weight its file starts at, so `font-bold` changes nothing there. Declare a file for each weight you use. Linux draws every weight of a variable font.
- Windows refuses a font whose own family name is longer than 31 characters, and draws the system font.
- HarmonyOS, watchOS and the terminal still draw the system font.

### Fixes

- **Find a heading that its page or section is named after.** `lk device tap "Making tea"` said that two elements matched when a web page had the same title as its heading, and `"Done"` did when a section was named after the heading in it. The heading counts now, and a second one beside it is still a question. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)

#### A Mac app stays open between commands

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1778](https://github.com/leptoskit/leptoskit/pull/1778)

Every `lk device` command with `--kind macos` started the app anew and quit it afterwards, and what wasn't saved went with it. Now a command works with the app as it is, and leaves it open.

On a Mac whose screen is locked, a command says so after ten seconds. It had tried for a minute and then said that the driver's process had probably crashed.

#### Read and use web pages in the newest Chrome on Android

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)

Since version 158, Chrome on Android keeps what is on a web page from every program but a screen reader. `lk device snapshot` showed only its toolbar there, and no step found a button or an input on the page. LeptosKit now asks the page itself, over the connection that `chrome://inspect` uses: it reads headings, texts, buttons, inputs, drop-downs, boxes, and sliders, and types into the page in any language. A page's own question, such as "Delete this project?", stays open meanwhile, and what a form says about a wrong input is there to read as well.

Before version 158, a page that was opened five seconds after the first look could show its title and nothing else. It is read the same way now, without a trip to the home screen. Where an app's web view has no such connection, LeptosKit still makes that trip, and it no longer fails on Android 10 to 13.

In the Chrome of 2021 that the emulators of Android 11 and 12 come with, an input went missing from the snapshot once it was tapped, and text such as "Zoë" could not be typed into one. Both work now, there and in the versions since.

- **Any character can be typed into a Mac app.** `lk device enter-text` and `type-text` with `--kind macos` got most characters outside of ASCII wrong: "Zoë" could become "Zoe" in Safari, and "→", Russian, Japanese, and emoji became other characters in every app. A line with such characters is now pasted. What you had copied before is on the clipboard again as soon as the app has taken the text. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1781](https://github.com/leptoskit/leptoskit/pull/1781)

#### Faster apksim control, view trees, and emulator fallback

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2008](https://github.com/leptoskit/leptoskit/pull/2008)

Driving an Android app on `apksim` now reads the same labels, controls, popups, and scroll bounds as the Android Emulator, runs significantly faster, and falls back cleanly to the Android Emulator if automatic startup fails.

- `apksim` snapshots now read droidsim's `desc` content descriptions, normalize LeptosKit Android widget classes (`NativeLabel`, `PressButton`, `PressFrame`, `NativeTextArea`, `NativeNumberField`, `NativeCheckBox`, `NativeSlider`, `NativeScrollView`, `NativeSelectSpinner`), emit display dimensions on `<hierarchy>`, show only focused popup/dialog windows with clickable `ListView` rows, and clip `ScrollView` descendants to the visible viewport so partially scrolled fields do not tap behind bottom bars.
- Multi-step `lk device` journeys cache the resolved `apksim` instance and display size seeded from snapshots, combine `CTRL+A` + `DEL` into a single clear call (skipping clearing when a field is already empty), support multiline `\n` text entry, preserve Unicode/emoji on headless Linux hosts with non-UTF-8 locales, clean up ephemeral `lk-*` sandboxes on shutdown, and return a clear message pointing to `lk device open` when no app is running yet.
- Automatic Android launches (`lk dev` and `lk device boot` without `--android-runtime`) now fall back to the default Android Emulator if `apksim` fails to boot, `ANDROID_HOME` no longer shadows `ANDROID_SDK_ROOT` or `PATH` when stale, and `lk doctor` reports emulator fallback status when the Android CLI or `apksim` is unavailable.

#### Default Axum compression, smart static caching, and web SSR

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1898](https://github.com/leptoskit/leptoskit/pull/1898)

Turns on dynamic Brotli/Gzip compression and tuned HTTP/2 windows by default for Axum servers, upgrades static and SPA caching, shrinks SSR HTML/CSS/hydration payloads, adds LIS keyed DOM reconciliation, and re-exports `leptoskit::wire`:

- **`leptoskit_axum`**: Auto-mounts `compression_layer()` in `serve_listener_with` (skipping `1xx`/`204`/`304`, `Content-Digest`, and already-compressed responses), configures 2 MiB stream / 4 MiB connection / 64 KiB frame HTTP/2 windows, adds `is_content_hashed_asset` + `StaticCacheControl` (`immutable` for hashed assets, `must-revalidate` for unhashed assets), and upgrades `SpaFallback` to async cached `index.html` + `.br`/`.gz` serving with weak `ETag`, `304`, and `HEAD` body suppression.
- **`leptoskit_web`**: Embeds non-string JSON hydration payloads directly without double-encoding/`\"` escaping (with backward-compatible zero-dependency parsing in `dom.rs`), omits duplicate inline Tailwind CSS on SSR when `static_tailwind` is enabled, deduplicates multi-native stylesheets, trims CSS `f32` precision noise to 4 decimal places, caches release `theme_head` reads via `OnceLock`, uses `O(N log N)` LIS keyed list reconciliation, and batches overlay layout reads/writes with rAF-throttled scroll teardown.
- **`leptoskit` and `leptoskit_cli`**: Re-exports `leptoskit_wire` as `leptoskit::wire` (`wire` and `rpc` features), routes `leptoskit serve` proxies through `leptoskit_axum::serve_listener`, and applies `CARGO_PROFILE_RELEASE_PANIC=abort` and `CARGO_PROFILE_RELEASE_STRIP=symbols` (preserving build-override strip safety) on default release Wasm builds.

#### Clarify linked LeptosKit Cloud shipping guidance in the embedded `lk skill` and Cloud docs:

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1889](https://github.com/leptoskit/leptoskit/pull/1889)

- Distinguish `lk cloud link` (writes `[cloud]` in `leptoskit.toml` only) from automatic deployment; linked repos ship through their configured branch/merge flow and release CI when present, otherwise through an explicit `lk cloud deploy` from the merged checkout (Cloud does not deploy from Git pushes yet).
- Document checking `lk cloud --help` and subcommand help, supported deploy/status/deployments/logs/rollback commands, verifying the newest deployment is live and checking `lk cloud status` readiness before any health claim, preserving a prior live release, and rolling back only for an unhealthy or wrong live release when a prior live deployment exists.
- State that app agents must not request Kubernetes access, patch cluster resources, or administer managed Postgres directly; store secret values in Cloud secrets (never the repo or `leptoskit.toml`), document managed Postgres `PGSSLROOTCERT` handling, and escalate unresolved platform issues through Cloud with safe deployment evidence.
- Add reusable blind-agent eval scenarios with scoring and failure criteria in `docs/agents/cloud-agent-evals.md` (normal merge, failed rollout, misleading proposed infra fix, managed database CA, app bug, unconfigured CI).

- **Name a project's logo file the same way on Windows.** `lk cloud deploy` and `lk cloud launch` say which file they used as a project's logo, and why an icon you configured can't be one. On Windows they wrote that file as `assets\icon.svg`. They now write `assets/icon.svg`, as `leptoskit.toml` does and as they do on macOS and Linux. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1892](https://github.com/leptoskit/leptoskit/pull/1892)
- **Explain managed Cloud rollout conflicts.** When a release fails rolling out with a Cloud-managed rollout conflict, `lk cloud deploy` now reports it as a rollout conflict rather than an app startup failure. It keeps the previous live status accurate, points to `lk cloud status` and `lk cloud deployments` with the same target flags, and refers persistent conflicts to LeptosKit Cloud support with the deployment number, without advising an app fix, a redeploy, or a rollback. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1887](https://github.com/leptoskit/leptoskit/pull/1887)
- **Update embedded CMS skill and deployment guides.** Updated the offline-embedded `lk skill` references (`SKILL.md`, `cms-and-content.md`, and `cloud-and-infra.md`) and public guides so coding agents and developers have exact documentation for all 21 `lk cms` subcommands, all 12 CMS MCP tools, `#[derive(cms::Block)]` / `cms::Zone`, snake_case Cloud CMS scopes (`cms_read`, `cms_draft`, `cms_publish`), `lk cloud self-host init|up`, `lk cloud launch --template`, `lk cloud eject`, `lk infra init|up`, and production edge cases. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1937](https://github.com/leptoskit/leptoskit/pull/1937)

#### `lk db` finds the tables of an app with a dash

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1798](https://github.com/leptoskit/leptoskit/pull/1798)

`lk new my-app --db` makes the crate `my-app_db`, but `lk db migration create` and the other database commands asked cargo for `my_app_db` and stopped with "cannot specify features for packages outside of workspace". They now use the crate that's there. Setting `crate = "my-app_db"` under `[db]` is no longer needed.

- **Notice when a command fails on a Mac behind Tailscale SSH.** Tailscale's own SSH server on a Mac reports that every command succeeded. On such a remote, `lk device` took a failure for an empty answer: an Android device's first snapshot ended with "accessibility tree XML was empty", because LeptosKit never learnt that its helper wasn't there yet. The exit code now comes back in words as well, so failures on every `ssh://` remote are noticed and explained. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)

#### Apps without a Dockerfile go live on Cloud again

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1786](https://github.com/leptoskit/leptoskit/pull/1786)

With `lk` 0.5.2, an app without a Dockerfile of its own was built on LeptosKit Cloud but never started. The generated Dockerfile ended with `USER app`, and Kubernetes can't tell from a name that a container doesn't run as root. It ends with the user's number now. Cloud also writes that number for you when a Dockerfile creates its user with one, so a Dockerfile you generated earlier works as it is.

An image that runs as root, or names a user Cloud can't look up, fails its deployment at once and says what to change. It had waited ten minutes first.

`lk cloud deploy` prints each line of the build log once. While a release rolled out, it printed the last page again every two seconds.

- **Check the installed app before opening mobile updates.** Generated iOS and Android hosts now compare an enabled release track with the installed package identifier, version, build number and platform. If they differ or the host cannot read the identity, the app runs its bundled guest without checking for updates or activating a staged release. Rollout checks report that the service is unavailable so the app cannot mistake an identity failure for disabled protection. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1520](https://github.com/leptoskit/leptoskit/pull/1520)
- **An interactive snapshot says that there are texts.** `lk device snapshot --interactive` prints only what can be acted on. It now ends with a line that says so when there are texts as well, and its hash changes when one of them does. Before, a page that answered a tap with a text looked unchanged, and an agent tapped a second time. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)

#### Sign an iPhone release by hand with Swift packages

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1953](https://github.com/leptoskit/leptoskit/pull/1953)

`leptoskit build --release --platform ios` with manual signing failed when a plugin's Swift package carried resources, as RevenueCat's does:

```text
error: RevenueCat_RevenueCat does not support provisioning profiles, but provisioning profile Notes App Store has been manually specified.
```

The team, identity and profile went to every target in the build. Now only the app's own target gets them. Automatic signing works as before, and an app whose plugins use CocoaPods still needs it.

#### Fields under an iPhone's keyboard stay reachable

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)

A tap on a field that the keyboard hides could press the page's own "Done" instead, which saved a new contact half filled in. It happened while the keyboard was still below the screen, sliding in or with a hardware keyboard attached: a bar as large as the page then counted as the bar on top of the keys. LeptosKit now ignores such a keyboard and such a bar, and closes the keyboard only with a "Done" that belongs to it.

`lk device snapshot` also left out what the keyboard hides on a page that lies over another one. It shows it again, marked `under-keyboard`.

#### Text typed into a Mac app keeps all its letters

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1811](https://github.com/leptoskit/leptoskit/pull/1811)

Programs that listen to the keyboard, such as launchers and dictation tools, can swallow a letter while LeptosKit types: "Dear Ada" arrived as "DearAda". `lk device enter-text` now compares what the input shows with the text, and types it again if letters are missing. If the input leaves them out itself, as one for numbers does with spaces, the answer says what it shows.

`--device host`, as `lk device list` calls the computer, and no `--device` at all now share their refs. The error of a command that names no app says to add `--app`.

- **Mac apps are found by name on another Mac too.** `--app TextEdit` and `lk device open TextEdit` now also work on a Mac that you reach with `--remote`, where only the bundle id did. `lk device apps --kind macos` lists the apps of a Mac. A name that no app has is an error that lists the choices. Before, macOS asked the person at the Mac to pick an app, and the command waited for that. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1782](https://github.com/leptoskit/leptoskit/pull/1782)

#### Control a Mac's apps the way a person does

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1778](https://github.com/leptoskit/leptoskit/pull/1778)

`lk device` and the MCP server now work with Apple's own Mac apps, such as TextEdit, Finder, Preview, Calculator, and System Settings:

- A snapshot shows what a person sees: windows from front to back, rows by their names, inputs by the words in front of them, and a menu only while it is open. It used to list every item of every closed menu, and most controls had no name.
- `hold` is a right click, `enter-text` picks from pop-up menus and moves sliders, `scroll` turns the wheel, `back` presses `cmd+[`, and `delete` deletes backwards, as the key on a Mac does.
- An error about an item of a closed menu says which menu it is in, and a menu that is longer than the screen scrolls to the item you tap.
- `lk device open-url` opens links on a Mac, with `--app Safari` in the app you name.
- A screenshot shows only the app that you named. The rest of the screen is grey, so other windows stay private.

The guide has a section on [Mac apps](https://leptoskit.dev/docs/controlling-devices#mac-apps).

- **Speed up verification auditing, crypto, and live checks.** Fuses parallel directory walking with per-file auditing in `leptoskit_lint`, adds an ASCII SIMD pre-filter with localized escape decoding, and introduces a zero-allocation Rust lexical `unsafe` counter that skips full `syn` parsing on `unsafe`-only files with automatic fallback. Eliminates intermediate heap allocations across `leptoskit_codepush` Merkle proof verification, manifest digesting, and HTTP receipts, uses zero-copy `HeaderValue` transfer in `leptoskit_axum` and zero-allocation `HashMap` origin lookups in `leptoskit_cloud`, collapses `lk verify live` into two network RTTs, and overlaps local workspace auditing with remote live probes in `lk verify score`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1893](https://github.com/leptoskit/leptoskit/pull/1893)
- **Speed up full-stack verification and auditing.** `MerkleLog` now maintains an aligned power-of-two subtree cache so root hashes, inclusion proofs, and consistency proofs run in O(log N) time with wire-identical serialization. `leptoskit_lint::audit_project` and `audit_project_with_signals` parallelize Rust file scanning with Rayon, combine anti-obfuscation and `unsafe` walks, and use a sound pre-filter with single-pass Trust Score signal collection. `leptoskit_axum` and `leptoskit_cloud` serve verification endpoints as pre-serialized zero-copy `Bytes`, and `lk verify live`, `lk verify score`, and bundle hashing parallelize independent HTTP fetches and SHA-256/SHA-384 hashing. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1885](https://github.com/leptoskit/leptoskit/pull/1885)

#### Guard app-wide recovery across mobile scenes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1519](https://github.com/leptoskit/leptoskit/pull/1519)

On iOS and Android, call `leptoskit::guest::rollout::capture_recovery` before saving or reconciling all scenes. Pass the captured receipt to `saved_or_recovered_with` only after the save is durable. A new grant invalidates the receipt even if the operation finishes during the save. Capture again and reconcile the newer work before acknowledging it.

An older host cannot acknowledge a guarded save. An explicitly disabled host returns `RecoveryCapture::Disabled`. Keep `saved_or_recovered` for single-owner flows that exclude new grants through acknowledgement.

- **Verify native app identity in release evidence.** `lk release evidence` verifies the generated iOS bundle identifier and version placeholders. Android builds can use the literal `.kitdebug` suffix in the debug build type while keeping the approved release application ID. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1520](https://github.com/leptoskit/leptoskit/pull/1520)

#### Real-time 3D rendering, characters, water, and game hosts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

`leptoskit_3d` and `leptoskit_game` add real-time desktop (`GameWindow`) and browser (`GameCanvas`) hosts, animated characters with foot placement, facial morphs, speech, eye gaze, and hand IK, interactive water with wakes and buoyancy, physical sky, environment probes, local exposure, AgX tone mapping, contact shadows, reloadable assets, and GPU/CPU performance optimizations. `leptoskit_cli` updates its bundled game-host skill reference.

**Breaking Rust API changes (`leptoskit_3d`).** `ProceduralMaterial::subsurface` now takes a third `depth: f32` argument, and `Ktx2Format::from_vk_format` is no longer `const`. New variants were added to `gltf::LoadError`, `ktx2::Ktx2Format`, `protocol::Backdrop`, `protocol::Op`, and `protocol::ToneMapper`. Struct literals or exhaustive patterns on `Asset`, `CsmCascades`, `PostProcessConfig`, `ShadowConfig`, `FrameStats`, and `gltf::json` structs (`Animation`, `Image`, `Material`, `MaterialExtensions`, `MaterialSpecular`, `MaterialVolume`) should use `Default::default()` / `..`.

**Breaking Rust API changes (`leptoskit_game`).** Removed `hierarchy::propagate_transforms`, `sim::post`, and `sim::clear_posts` (use `GameApp::sender` / `RunningGame::sender` or `GameSender` instead). New variants/fields were added to `Error`, `ecs::schedule::Stage`, `physics::PhysicsRaycastHit`, and `render3d::Render3dSettings`.

- **An example that sends one push through Apple.** `cargo run -p leptoskit_notifications --features service --example send_apple_push -- apple …` sends one push to one iPhone, with the same code the notifications service uses, and prints Apple's status and `apns-id`. It reads the key, its ID, and the team ID from files, and never prints them. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1959](https://github.com/leptoskit/leptoskit/pull/1959)
- **See whether a box on an Android page is ticked.** Chrome on Android tells only a screen reader whether a checkbox, a radio button, or a switch on a web page is on, and how far a slider goes. `lk device snapshot` therefore showed a ticked box as an empty one, and an agent ticked it again and again. LeptosKit now asks the page itself. Where that isn't possible, as in the web view of most apps, the box says `state unknown`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1761](https://github.com/leptoskit/leptoskit/pull/1761)
- **Keep what is typed in auth fields on the web.** Text fields in the drop-in auth screens, the auth pages and notes app written by `leptoskit new` and `leptoskit generate auth`, and the MCP personal access token form snapped back to their last drawn value on the web, one keystroke at a time. They keep what is typed now. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1789](https://github.com/leptoskit/leptoskit/pull/1789)

#### Overhaul full-stack verification documentation and the embedded `lk skill` references based on blind agent evaluations:

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1869](https://github.com/leptoskit/leptoskit/pull/1869)

- Align every `lk verify` CLI command (`init`, `build`, `reproduce`, `sign` Policy v3, `live`, `audit`, `guest-build`), `TrackingPolicy` enum values (`snake_case`), and all 13 lint rules across `docs/src/guide/` and `skills/leptoskit/` (synced into `crates/leptoskit_cli/skill/`).
- Document `[cloud.verify]` in `41-leptoskit-cloud.md`, `03-configuration.md`, `30-verifying-releases.md`, `SKILL.md`, and `cloud-and-infra.md` as the expected and recommended production setup on LeptosKit Cloud (opt-in, `enabled = false` by default).
- Document compiling Axum `verification_router`, `strict_csp_layer`, `ReceiptSigner`, `ShellOptions::integrity_map`, Policy v3 JSON, desktop provenance/`PluginPolicy` enforcement, browser extension origin verification, and exact `lk mcp` verification tool schemas.

#### Web push needs no keys on LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1957](https://github.com/leptoskit/leptoskit/pull/1957)

Each environment with hosted notifications now gets a Web Push key pair of its own when it deploys. You no longer generate one or set any `LEPTOSKIT_NOTIFICATIONS_WEB_PUSH_*` variables, and a pair you already set is still used.

- `browser::EnrollOptions::from_service()` asks the notifications service which public key to subscribe with, wherever the service runs. The new `web_push_key` query answers the same to your server.
- On LeptosKit Cloud, a push provider that is only half set up turns off that provider alone. The inbox and the other providers keep working, and `lk cloud notifications` says what is missing. Before, the whole service stopped for that environment.
- A service you run yourself still refuses to start when a provider is half set up. Its message about `LEPTOSKIT_NOTIFICATIONS_APNS_ENVIRONMENT` no longer repeats the value.
- `PushConfig::each_from_vars` and `PushRuntime::build_each` read each provider on its own, for a host that serves many apps.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

#### Give every pull request a preview

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1677](https://github.com/leptoskit/leptoskit/pull/1677)

`lk cloud preview setup` writes a GitHub workflow that runs each pull request's version of the app at an address of its own on LeptosKit Cloud:

```sh
lk cloud preview setup --from staging
```

One comment on the pull request has the address, a code to scan with a phone, and a link to the app without the change. It is kept up to date with each commit. The preview is removed when the pull request closes.

`lk cloud preview deploy` and `lk cloud preview remove` do the same from a computer or another CI.

#### Agents find device control, and what is off the screen

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1752](https://github.com/leptoskit/leptoskit/pull/1752)

Agents that use the CLI or its MCP server are now told that LeptosKit controls devices: any app on simulators, emulators, phones, and desktops, and websites. `lk skill show device-control` has it on one page, `lk mcp serve` explains it when an agent connects, and `lk device --help` begins with the loop to follow and the commands used most.

```sh
lk skill show device-control
```

A step that names something beside the screen, further down the page or on another page of an iPhone's home screen, now scrolls to it first. `scroll-to "Settings"` on the home screen goes to the page with Settings instead of opening the search.

#### Tell TalkBack about roles and states

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1569](https://github.com/leptoskit/leptoskit/pull/1569)

In a generated Android app, TalkBack now hears each element's role, its place in a list, and whether it is checked, pressed, selected, expanded, required, invalid, or read-only. A person can expand and collapse a control with TalkBack's own actions. Dialogs announce themselves by name, and a named link or picture reads as one item.

Apps built on the `leptoskit_android` backend get the same. Before, that backend ignored every role, state, and live region, and swapped the expand and collapse actions.

`Status` and `Alert` announce their changes in generated apps without `aria_live`. HarmonyOS reads an element's description and value text, and a named link or picture as one item.

#### Android screens are read five times faster

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1756](https://github.com/leptoskit/leptoskit/pull/1756)

`lk device snapshot` and the steps that look for an element take about half a second on Android where they took three, and they also read a screen that never stands still, such as a running timer or the "About phone" page, where `uiautomator` gives up. The snapshot now tells where a slider is, what is a heading, whether a menu is expanded, the suggestions that lie over an app, and what the keyboard covers.

Text in any language and emoji, `source`, and the names of the apps need no driver on Android any more: `lk device open "YT Music" --device <ID>` opens the app that has this name under its icon. LeptosKit puts a small helper in the device's `/data/local/tmp` for this, and installs nothing.

The first start of an app on a slow emulator no longer fails after two seconds, and neither does one that begins by asking for a permission. When an app really doesn't come to the front, the error says what is there instead.

- **Host signed CLI downloads with your Cloud app.** Set `[cli.publish].provider` to `"cloud"` and pin your public key. Run `lk cli publish` to stage a release and `lk deploy` to verify it and serve downloads at `/assets/cli/index.html`. Local, S3 and GitHub releases also include the download page. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1502](https://github.com/leptoskit/leptoskit/pull/1502)

#### Build and ship an app command-line client

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1501](https://github.com/leptoskit/leptoskit/pull/1501)

Use `lk cli enable`, `generate`, and `publish` to turn scoped, annotated RPCs into grouped commands with login and offline discovery. Use `[cli].operations` to narrow the selection. The optional native release workflow uses `lk cli spec` to share only the selected operations and schemas across Linux, macOS and Windows builds.

Publish checksummed archives and a signed manifest locally, to S3 or to GitHub Releases. The CLI keeps the signing seed out of the environment of build tools, plugins, the server and upload commands.

- **Inspect command trees offline.** Run `lk snapshot` or append `--snapshot` to a command to get its options and subcommands as MonoChange JSON. Generated RPC CLIs support the same discovery commands without signing in or contacting a server. If you keep an existing generated CLI manifest, add `monochange_snapshot = "0.1.4"` to its dependencies when regenerating. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1494](https://github.com/leptoskit/leptoskit/pull/1494)

#### Check and download signed app CLI releases

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1504](https://github.com/leptoskit/leptoskit/pull/1504)

Pin `[cli.publish].public_key` to give the generated CLI an `update --check` command. Use `update --download PATH` to save a verified newer archive for the current platform without installing or running it. Cloud builds use the embedded origin by default. Other hosts can supply `--manifest-url`.

For every provider, `lk cli publish` now stops before building if the signing key differs from the pinned public key. Dry runs still use a temporary key.

#### Submit signed iOS and Mac App Store releases

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1522](https://github.com/leptoskit/leptoskit/pull/1522)

Use `lk publish apple` to check a verified IPA or Mac App Store PKG, upload it once and submit the exact build for manual release. Use `--resume` after an interrupted upload. Developer ID downloads still use `lk publish macos`.

The command checks the distribution signature, signing team, embedded App Store profile and disabled CodePush before reading upload credentials. It leaves live privacy policies untouched.

#### Tell VoiceOver about roles and states

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1578](https://github.com/leptoskit/leptoskit/pull/1578)

In a generated macOS or iOS app, VoiceOver now hears the role, states, description, and value text you declare with ARIA: headings, links, tabs, toggle buttons, custom checkboxes and switches, selected and expanded items, dialogs, lists, and landmarks. `Status` and `Alert` announce their changes.

A named view that holds other elements stays a group you can move into, so its contents are no longer hidden from VoiceOver. A named link or picture reads as one item. An `Image` with a description is found on iOS, and one without is skipped.

Apps built on the `leptoskit_appkit` and `leptoskit_uikit` backends get the same. A checkbox on iOS says "on" and "off" as a switch does, and a radio button says that it is selected.

#### Install the released CLI in generated Dockerfiles

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1528](https://github.com/leptoskit/leptoskit/pull/1528)

`leptoskit generate deploy` writes a Dockerfile that downloads the released `leptoskit` binary and checks its checksum, instead of compiling the CLI with `cargo install`. The first image build of an app is several minutes shorter. The binaryen download is now pinned by checksum too, as esbuild's is.

An existing Dockerfile keeps its `cargo install` line until you run `leptoskit generate deploy --force`.

#### Cancel a Cloud deployment, and read clearer refusals

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1545](https://github.com/leptoskit/leptoskit/pull/1545)

`lk cloud cancel <number>` stops a deployment that is still queued or building, before it changes what the environment runs.

`lk cloud env update --process <name>` changes the scale of one of an environment's services. Without it, the app's scale changes, as before.

When Cloud refuses something, `lk` now prints the server's own sentence and the command to run next, with the organisation, project, environment and `--url` you typed already filled in.

#### Deploy apps that use PostGIS or pgvector to LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1621](https://github.com/leptoskit/leptoskit/pull/1621)

An app whose migrations run `CREATE EXTENSION IF NOT EXISTS postgis`, `vector` or `pgrouting` now deploys to LeptosKit Cloud without help from the cluster's operator, on a cluster whose Postgres image has them. Only a superuser may create these extensions, so the first migration used to fail.

`lk cloud deploy` reads the extensions from `[db].migrations`, and the cluster worker creates them as the administrator before the app starts. They go in a schema named `extensions` that the app's role can use but not change, on the database's search path. An extension that was added by hand stays where it is.

Backups of such a database can be restored too. `lk cloud db restore` used to fail on the extension, and now creates it in the new copy first.

- **Deploy whole apps without a Dockerfile.** `lk deploy` now generates a Dockerfile for an app that has none and sends it with the source, so the hosted build includes the browser bundle and the app's services. Before, such an app was built as its server alone. Nothing is written to your project, and a Dockerfile of your own is still used as it is. If one can't be generated, `lk deploy` says why. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1531](https://github.com/leptoskit/leptoskit/pull/1531)

#### See whether a cloud's workers are working

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1744](https://github.com/leptoskit/leptoskit/pull/1744)

`lk cloud operator workers` lists the workers paired with a cloud and when each last asked for work, and `lk cloud operator jobs` lists what waits for them:

```sh
lk cloud operator workers
lk cloud operator jobs
```

A running worker asks all the time, so one that hasn't for a few minutes is stopped or can't reach the cloud. A deployment that no build worker picked up now points operators to this list.

#### Move a Cloud project to another organisation

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1562](https://github.com/leptoskit/leptoskit/pull/1562)

`lk cloud project transfer notes --to acme --confirm notes` moves a project, such as one of your own, to another organisation where you may make projects.

- Everything in it moves too: environments, secrets, databases and their backups, domains, notifications and history. What it runs keeps running at the same addresses, and nothing restarts.
- The new organisation's roles decide who can see it. The roles people had on the project and the API tokens bound to it stop working.
- What it uses from then on is on the new organisation's bill.
- It's refused while a deployment or backup is under way, and when the project doesn't fit the new organisation's plan. `--slug` gives it another slug when its own is taken there.
- The command also changes the link in the folder's `leptoskit.toml`.

Run the Cloud migrations before upgrading.

#### Give people roles on single Cloud projects

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1561](https://github.com/leptoskit/leptoskit/pull/1561)

Someone in an organisation can now have a role on one project: admin, developer or viewer. It adds to their role in the organisation, and the stronger of the two counts.

- The new contributor role is for people from outside the team. A contributor sees only the projects they're given, and not who else is in the organisation.
- `lk cloud project access` lists who can see a project and why. `lk cloud project grant <email> --role developer` gives someone a role on it, and `lk cloud project revoke <email>` takes it back. `lk cloud org access` lists every such role in an organisation.
- `lk cloud org invite acme cy@example.com --role contributor --on web:developer` invites someone to the projects they're for. The email names them.
- A project's admins say who works on it, without being admins of the organisation.
- Each request now finds out what its caller may do with one database query. It took up to four before.

Run the Cloud migrations before upgrading.

#### Per-environment Test & Seeding MCP for LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1612](https://github.com/leptoskit/leptoskit/pull/1612)

LeptosKit Cloud deployments now provide a dedicated, per-environment Streamable HTTP MCP (`2026-07-28`) endpoint (`/api/{org}/{project}/{env}/test-mcp`) so AI agents and QA teams can create synthetic test users, sign in via one-time browser links or short-lived bearer tokens, read intercepted verification emails, seed backdated historical data with typed `#[mcp::fixture]` handlers, call app RPCs under real row-level security, and clean up entire test runs—while strictly isolating real customer accounts and keeping production locked behind a three-key defense.

- **`leptoskit_db`:** Added `Id::at(Timestamp)` for backdated UUIDv7 primary keys and `insert_row` / `insert_rows` for seeding rows with explicit IDs.
- **`leptoskit_config`:** Added `[cloud.test_mcp]`, `[cloud.test_mcp.production]`, and non-production `[cloud.environments.<name>].test_mcp` configuration with updated JSON schemas.
- **`leptoskit_auth`:** Added `auth.test_accounts` synthetic-user tracking, `Purpose::TestSignIn` one-time sign-in links (`/auth/test-sign-in`), in-memory `TestInterceptMailer` / `TestMailbox` isolation, fail-closed `TestEnvironmentKind` detection from `LEPTOSKIT_ENVIRONMENT_KIND`, and `/auth/test/*` platform endpoints that refuse real accounts (`403 not_synthetic_account`).
- **`leptoskit_mcp` & `leptoskit_mcp_macros`:** Added `#[mcp::fixture(canary = ..., environments = [...])]`, `FixtureCx` (`create_user`, `require_synthetic`, `backdate_days`/`backdate_hours`, `id_at`, `insert_row`/`insert_rows`, `as_synthetic`), and `TestHarness` (`/_leptoskit/test/*`).
- **`leptoskit_cloud`, `leptoskit_cli` & `leptoskit_cloud_app`:** Added `LEPTOSKIT_ENVIRONMENT_KIND` release injection, environment-bound `test_data` / `test_canary` API tokens, per-environment `EnvironmentTestPolicy` (`Disabled`, `Enabled`, time-boxed `Window`, bounded `Canary`) requiring Owner/Admin fresh-MFA on `Production`, the Streamable HTTP Test MCP server, `lk cloud test {status, enable, disable, token create, mcp-config}`, read-only `cloud_test_status` in `lk mcp`, and the Console UI Test & Seeding MCP card.

- **Publish a signed rollout without replacing the release.** Use `lk codepush rollout` to pause, resume, expand or withdraw the latest release and set security deadlines. Publish and pull keep the signed policy with its release in one index. Rust hosts can fetch both with `CodePushClient::latest_with_rollout` even when the release is already installed. Legacy checks refuse governed indexes. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1513](https://github.com/leptoskit/leptoskit/pull/1513)

#### Drive phones with refs that stay valid

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1746](https://github.com/leptoskit/leptoskit/pull/1746)

`lk device snapshot` prints refs such as `@e3`, and every later command takes them, on iPhones as on Android:

```sh
lk device snapshot --device "$ID" --app com.example.app
lk device tap @e3 --device "$ID" --show
lk device enter-text @e5 "ada@example.com" --device "$ID"
```

Before it touches an element, a command finds where that element is now. It scrolls it out from under the keyboard, and it taps a wide settings row on its switch. `--show` prints the screen afterwards.

- An app, a text, a URL, and a colour mode are plain arguments: `open com.example.app`, `type-text "Ada"`, `open-url https://example.com`, `appearance dark`. The options still work.
- New commands and steps: `press-key`, `scroll`, `scroll-to`, `hold`, `back`, `rotate`, and `swipe`; `tap --at X,Y`; `screenshot --out PATH`.
- `lk device run` takes the file as its argument, a file with only the steps, and the target as options. A locator can be `"@e3"` or `"Save"`, and an application `"com.example.app"`.
- `enter_text` by ref replaces the text of the input. It used to add to it.
- Android finds elements by text and id, types, and presses keys without Appium.
- Snapshots leave out scroll bars, keyboard keys, and what a sheet covers, and say what is further down the page.

#### Control phones faster, by app name, in plain words

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1751](https://github.com/leptoskit/leptoskit/pull/1751)

An action that prints the new screen takes 3 to 5 seconds on an iPhone simulator, where it took 8 to 22. The accessibility tree is read as JSON, which WebDriverAgent writes much faster than XML, and a session opens without collecting the device's log.

```sh
lk device apps --device "$ID"
lk device open Settings --device "$ID" --show
lk device enter-text Volume "70%" --device "$ID"
```

- `lk device apps` (`list_apps` in a document) lists the installed apps. Every command that takes an app also takes its name.
- `enter-text` sets sliders, and the wheels of an iPhone's date and time pickers.
- `snapshot` lines up everything on one level, calls headings `heading`, keeps the name of a card that is partly scrolled away, and gives a web page's drop-down a ref.
- `swipe 200,600 200,200` and `screenshot home.png` work without options.
- The MCP tools `control`, `snapshot`, and `read_logs` answer in plain text in place of JSON, with up to four screenshots as pictures. A run that takes longer than 50 seconds answers "Not done yet", and the same call again returns its result.
- When no Appium server answers, the error comes after 10 seconds and says how to install and start one. When a Mac asks for a password before its apps may be controlled, the error says so.
- `rotate` turns the phone back and says why when the app on the screen has only one orientation.

#### Add DirectHost direct-native runtime and iOS AOT support

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1486](https://github.com/leptoskit/leptoskit/pull/1486)

- Add `leptoskit_native::DirectHost` (re-exported from `leptoskit::native` and `leptoskit::prelude`) to render portable Rust views directly onto `NativeSurface` without linking `wasmi`, `wasmtime`, or the Wasm wire ABI. Supports reactive signals, bindings, `For`/`Show` regions, `remember` screen state, `direct::viewport()`/`direct::unchanged()`, and `Element::memo` subtree skipping.
- Skip Wasm guest compilation and `app.wasm`/`app.cwasm` bundling in `leptoskit native build` for Linux, Windows, and TUI desktop runners that mount through `DirectHost`.
- Export `leptoskit::wasm` when `leptoskit/compiled-only` is enabled, and configure Wasmtime explicit bounds checks (`signals_based_traps(false)`, zero guard reservation) for `aarch64-apple-ios` and `aarch64-apple-ios-sim` via `leptoskit_wasm::precompile_ios`.
- Add the `screen-direct.*` native benchmark suite to `leptoskit_bench` to compare direct-native execution alongside `wasmi` and `wasmtime` across all native targets (including iOS).

- **Enforce signed rollouts for native tracks.** Sign a rollout before publishing to a strict native track. The installer remembers policy changes across restarts, stages eligible updates silently and checks permission again at cold start and health confirmation. Hosts can report protected work and snooze interruptions. Apps without native tracks keep their existing lifecycle. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1514](https://github.com/leptoskit/leptoskit/pull/1514)

#### Review the native app on a phone

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1643](https://github.com/leptoskit/leptoskit/pull/1643)

`lk review --phone` builds the native app of both versions for the LeptosKit app on your phone. Scan the code, and the app in your hand switches between before and after when you or the agent do so on the computer, and stays on the screen you were on.

The phone tells the review what it shows. The page follows it from screen to screen, lists what is different there, and outlines it in the native app. Press **Comment** on the computer and tap an element on the phone to say something about it.

Away from your network, `lk review --host my-mac.tail1234.ts.net` puts your computer's Tailscale name in the link. The LeptosKit app takes addresses of a Tailscale network now.

A server that offers development guests can name a DevTools hub with each one, in the `leptoskit-devtools` header (`leptoskit_codepush::dev::HUB_HEADER`). An app reports to it while it runs that guest, through `Reporter::source_to`. It has to be a path on the server the guest came from. Debug builds of an app with the `dev-client` plugin include the reporter.

#### Guided reviews of a change with `lk review`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1640](https://github.com/leptoskit/leptoskit/pull/1640)

`lk review` runs your app before and after a change, side by side, and shows you around. Both versions are the app itself: tap through either one, and the other follows. The page lists what is different on the screen you have open and outlines it in both.

```sh
lk review --open       # this branch, with the edits you haven't committed
lk review --pr 42      # a pull request, without touching your files
lk review --expose     # also on your phone, with a code to scan
```

Press **Comment** and tap an element to say something about it. An agent gets your words with the element, the screen, and the line of code, through `lk review wait` or the new MCP tools `review_status`, `review_wait`, `review_act`, and `review_plan`. When it changes the code, the page in front of you loads the new build.

A tour says what changed and what to try, step by step. It is a small TOML or JSON file, or a code block marked `leptoskit-review` in a pull request's description.

The new `leptoskit_review` crate holds the tour, the conversation, and the comparison of two element trees. Apps report one more DevTools capability, `Annotations`, and draw labelled outlines when they get `Command::Annotate`.

#### Run app-owned Rust services on HarmonyOS

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1540](https://github.com/leptoskit/leptoskit/pull/1540)

HarmonyOS apps run app-owned Rust services (`rust-service-factory`), which the build used to leave out with a warning. The generated page starts the service before the guest, pumps when the service has an answer, and lets its work finish after the page closes. A project with its own `Index.ets` adds one line before `runtime.start`:

```ts
runtime.activate(() => this.wake());
```

`wake` is the current template's method that pumps and publishes. Starting the guest without it now fails with "the app's Rust service must be activated before the guest starts" on every platform, where the message used to blame the viewport.

- **Hear about new health data on iOS and watchOS.** `guest::Health::wait_for_change` waits until any of the given types is written to, and says which. HealthKit wakes the app in the background for it, so generated iOS apps call `HealthPlugin.registerLaunchHandlers()` at launch and are signed with the HealthKit background delivery entitlement. A project with its own `App.swift` adds the call to `application(_:didFinishLaunchingWithOptions:)`. Other platforms answer `Unavailable`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1540](https://github.com/leptoskit/leptoskit/pull/1540)

#### Keyboard shortcuts and `on_key` on Mac, iPhone and Android

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1598](https://github.com/leptoskit/leptoskit/pull/1598)

Generated Mac, iPhone, iPad and Android apps now hear the keyboard. `on_key` gets each key press before the focused control acts on it, and `use_shortcut` runs wherever focus is, as on every other platform. The arrow keys work in `Tabs`, `RadioGroup` and `Menu`. iPhone, iPad and Android hear a connected keyboard, not the one on the screen.

A pressable on iPhone and iPad can now take the keys of a connected keyboard, and shows a ring while it has them. Space and Return press it.

`on_focus` and `on_blur` now also run when the app moves focus itself, such as with a `FocusRequest`.

`F1` to `F12` have the names browsers give them.

#### Keyboard shortcuts and `on_key` on Linux and Windows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1592](https://github.com/leptoskit/leptoskit/pull/1592)

Linux and Windows apps now hear the keyboard. `on_key` gets each key press before the focused control acts on it, and `use_shortcut` runs wherever focus is, as on the web. The arrow keys work in `Tabs`, `RadioGroup` and `Menu`, and the arrow keys, Enter and Escape work in a `ComboBox` on Linux.

Shortcuts also run in terminal apps, where `Shortcut::primary` means Ctrl on every computer, and `F1` to `F12` reach `on_key` there.

A new app has this from the start. An app made with an earlier version keeps its own `linux/src/main.rs` and `windows/src/main.rs`: compare them with a newly generated app and add the `set_key_listener` call. An app that hosts `GtkBackend` or `WindowsBackend` itself does the same:

```rust
backend.set_key_listener(move |node, key| {
	surface.dispatch_event(node, &NativeEvent::Key(key.clone()))
});
```

On Linux, a menu that was opened a second time closed again at once. It now stays open.

A recorded trace no longer shows the letters a person typed when it is set to hide text.

- **Package a sandboxed macOS app for App Store Connect.** Use `lk native build macos --release --unsigned --build-number` with a fixed build number, then `lk native package-mac-app-store` to sign a single-executable app and create a verified installer for separate upload. The command requires reviewed sandbox entitlements, a matching distribution profile and both Mac App Store signing identities. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1510](https://github.com/leptoskit/leptoskit/pull/1510)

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

#### Open a review in the LeptosKit app from a link

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1669](https://github.com/leptoskit/leptoskit/pull/1669)

With `lk review --phone`, the review's page has **Open in the app** on a phone. One press goes from the browser to the LeptosKit app, which runs the native app before and after the change. So one code is enough: scan it with the phone's camera, look around in the browser, and go on in the app.

The link is `leptoskit://open?url=<address>`, and any page can have one. The LeptosKit app names the computer it leads to, and waits for a press on **Open**. Build the app again from `examples/dev_client` to have it.

#### Open a shared review by signing in

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1673](https://github.com/leptoskit/leptoskit/pull/1673)

The link that `lk review --share` prints has a key in it, so it opens the review for whoever reads it. Now the address without the key works too. It has people sign in to LeptosKit Cloud, and opens for the person who shares the review and for everyone who may deploy the project. So it can go on a public pull request:

```text
https://r-….example.com          the guided review
https://r-….example.com/before   the app without the change
https://r-….example.com/after    the app with it
https://r-….example.com/code.svg a code to scan, for a comment
```

The console's new page `/review` asks before it opens one. Behind it are two operations, `open_review` and `admit_reviewer`. A relay of your own knows nobody, so its reviews still open only with the key.

- **Upload a signed Play bundle for draft or managed review.** Use `lk publish play-artifact` to verify a signed Android release with Code Push disabled. Upload a draft or submit an existing production app's update for review after the owner confirms managed publishing is on. The private receipt records the last verified status in `observed`. Use `--resume` to refresh it without repeating uploads or commits. The command flags immediate publication of a new submission so the owner can check Play Console. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1523](https://github.com/leptoskit/leptoskit/pull/1523)
- **Preflight Mac App Store, Microsoft Store and AppGallery.** Add preflight-only `[publish.mac_app_store]`, `[publish.microsoft_store]`, and `[publish.appgallery]` tables and check them with `lk publish --preflight`, reporting them in `preflight_only`. These store names require `--preflight`. To submit a signed package for a sandboxed Mac app, use the separate `lk publish apple --platform macos` command. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1511](https://github.com/leptoskit/leptoskit/pull/1511)
- **Check store listings before building a release.** Run `lk publish --preflight` to check local store files without credentials, builds or uploads. Pass `--json` to separate errors from warnings and manual checks in CI. An explicit build number must match the counter in `build.json` when present. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1506](https://github.com/leptoskit/leptoskit/pull/1506)

#### Put a guided review on its pull request

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1673](https://github.com/leptoskit/leptoskit/pull/1673)

`lk review --comment` writes the review's address on the pull request, with a code to scan and links to the app before and after the change:

```sh
lk review --pr 42 --comment
```

There is one comment. It is brought up to date when the review starts again, and says so when it stops. Whoever opens the links signs in first, so nothing in the comment lets anyone in by itself.

- **Capture iOS and Android release evidence.** Run `lk release evidence` from a clean checkout to prepare an unsigned native build and print the receipt path and digest for `lk release plan`. Automatic updates require a verified native track. The plan pins the shipped channel and host configuration together with the candidate Wasm and runtime files. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1517](https://github.com/leptoskit/leptoskit/pull/1517)
- **Plan native releases offline.** Run `lk release plan --input release.json` to compare a release commit with a shipped native build. The JSON decision identifies releases that need store review, rejects incompatible version choices and limits over-the-air updates to verified guest changes on permitted distributions. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1517](https://github.com/leptoskit/leptoskit/pull/1517)

#### Lead a guided review from the phone

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1664](https://github.com/leptoskit/leptoskit/pull/1664)

`leptoskit review --phone` now shows a card over the app on your phone, so you don't need the computer beside you. It says what changed at each step and what to try there, switches between **Before** and **After**, and takes comments: press **Comment**, tap an element, and write what should be different. After the last step you can approve the change or ask for more.

**Hide** folds the card away, and it can be dragged to the top of the screen. It follows dark mode and the text size of the phone.

The review decides what the card says and what its buttons do, with the new `Command::Panel` and `Event::Pressed`. The LeptosKit app on your phone needs to be built once with this version.

- **Check every supported RPC client baseline.** `lk rpc check --manifest rpc-clients.json` checks the current spec against every still-supported client protocol generation's frozen baseline, including the current generation, and enforces an explicit protocol minimum, staged deprecation, and retirement rules. Protocol generations stay independent of native app releases and code-push bundle versions. `--against` still checks one baseline. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1526](https://github.com/leptoskit/leptoskit/pull/1526)

#### Mirror controls, grids, and sideways scrolling

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1567](https://github.com/leptoskit/leptoskit/pull/1567)

In a right-to-left language, sliders and progress bars fill from the right on every platform, the web's `Switch` turns on towards the left, and the left arrow key raises a slider. Grids place their columns from the right on native platforms, as they do in a browser.

A sideways `ScrollView` starts at its right end and reaches everything in it. Its `scroll_offset` and its scroll events count from there too, so a sideways `VirtualList`, `DynamicVirtualList`, or `VirtualGrid` works in either direction without changes.

Generated Android apps declare `android:supportsRtl="true"`, without which Android ignores an app's direction. Set it to `false` in your own manifest to opt out. HarmonyOS apps align and shape right-to-left text.

The terminal now scrolls to a `ScrollView`'s `scroll_offset` and to a revealed element, and so do apps built on the `leptoskit_android` backend.

#### Give a review a link that opens anywhere

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1647](https://github.com/leptoskit/leptoskit/pull/1647)

`lk review --share` gives a guided review a public address, also when it runs on a computer nobody can reach, such as an agent's container. The page, the version before, and the version after each get a name at a relay. The link stays the same the next time you review that branch or pull request.

```sh
export LEPTOSKIT_RELAY=https://reviews.example.com LEPTOSKIT_RELAY_TOKEN=…
lk review --share
```

`lk review relay https://reviews.example.com` runs a relay on a server of yours, behind anything that ends TLS for the domain and the names right under it.

The new `leptoskit_relay` crate has both sides. The computer calls the relay, and one WebSocket carries every request back to it, with streaming bodies and WebSockets.

In the review, tapping an element now puts the cursor in the comment. Before, what you typed still went to the app.

#### Share a review through LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1667](https://github.com/leptoskit/leptoskit/pull/1667)

`lk review --share` needs no relay of your own any more. Sign in, and the review gets a link that opens anywhere:

```sh
lk cloud login
lk review --share
```

`LEPTOSKIT_RELAY` and `LEPTOSKIT_RELAY_TOKEN` still name another relay, which goes first.

`leptoskit-cloud-control relay` serves the addresses, at the origin `LEPTOSKIT_CLOUD_RELAY` names. It has no database and no secret: it checks the tickets that the new operation `share_review` gives a signed-in computer with the control plane's published keys. An API token needs the `deploy` scope for one. `leptoskit-cloud-platform` generates the relay beside the control plane, and an update of the cluster brings it.

`leptoskit_idp::verify_jwt` checks a token of a named type against a document of published keys, for a service that only has those.

#### `lk device` finds what is further down a page

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1756](https://github.com/leptoskit/leptoskit/pull/1756)

- On an iPhone, a snapshot tells what is further down a page that ends above a tab bar or a keyboard, as every LeptosKit app with tabs does. `lk device tap "Place order"` scrolls there. Before, such elements were missing from the snapshot, or were touched through the tab bar.
- `enter-text Donation 35%` sets an iPhone's slider to within a percent. It stopped a few percent off before.
- With words and a control of one name on the screen, such as "Media volume" over its slider, commands use the control.
- `tap --at`, `hold --at`, `swipe`, `pan`, `pinch`, and `screenshot` steps work on Android through `adb` alone. They asked for an Appium driver.
- Commands can be written the way the steps are: `lk device enter_text` and `scroll_to`, and also `type` and `press`.
- `lk skill show device-control` prints the page about all this. The installed skill pointed to it without having it.
- An input's value shows where its lines end, as in `value="First\nSecond"`. A line break looked like a space, so an agent took the input for a single line.

- **Submit a verified APK for Solana dApp Store review.** Run `lk publish solana-artifact --preflight` to verify the Android build, its dedicated signing certificate and disabled CodePush offline. On Unix, `--submit` requires explicit spending and release approvals, persistent private state and a protected executable digest for `solana-kit-publisher` 0.1.5 built from `4dea5e9f7c72e028e1b609fb17b89223163dbb4d`. Approval makes the release public immediately. Use `--submit --resume` only after an acknowledged interruption. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1524](https://github.com/leptoskit/leptoskit/pull/1524)

#### New projects are easier to read and to hear

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1584](https://github.com/leptoskit/leptoskit/pull/1584)

The app that `leptoskit new` makes had black tab labels on a nearly black bar on phones, white strips behind the status bar, and screens that ran under the tab bar with large text. Its tabs are now readable, its background covers the whole screen, and every screen scrolls.

Titles are headings, every control has a name for a screen reader, and the notes screen of `--db` and `--auth` projects announces when it is saving, saved, or failed.

- **New projects name every page and mark its main part.** Every page of a project from `leptoskit new` had the app's name as its title, and none had a main landmark, so tabs, history entries and screen readers couldn't tell the pages apart or skip to their content. Each screen has a title now, on the server and in the browser, set by a `title` function in the app crate's `src/lib.rs`. The scroll view in `_layout.rs` is the page's `<main>`, and so is the sign-in screen from `leptoskit generate auth`. The starters pass every check of axe, a common accessibility checker. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1641](https://github.com/leptoskit/leptoskit/pull/1641)

#### Build-time static Tailwind CSS and slimmer Wasm bundles

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1485](https://github.com/leptoskit/leptoskit/pull/1485)

- Extract static Tailwind utilities at build time into `pkg/leptoskit-tailwind.css` for release web and browser extension builds, stripping the runtime Tailwind parser, palette tables, and CSS emitter from the `.wasm` binary while automatically falling back when dynamic class parsing (`try_class`, `Tailwind::parse`, `leptoskit_agent_ui`, `leptoskit_auth_ui`) is used.
- Target-gate `leptoskit_yoga`'s layout solver, `leptoskit_native`'s `NativeSurface` / gesture arena, and `leptoskit`'s `config` / `plugin` crates off `wasm32` targets, and parse SSR hydration payloads without pulling `serde_json` into browser clients.
- Gate `--emit-relocs` on actual `#[lazy]` / `wasm_split` usage, make `schemars` optional behind `server` in scaffolded `shared` crates, and count `pkg/*.css` honestly in `BundleReport` and `size_bench.ts`.

- **Target updates to an eligible native build.** Set `[codepush.native_track]` with `distribution = "internal"` on iOS or Android, or `"direct"` on Android. Strict releases require a positive `--build-number` and cannot target mobile stores. Archive the generated `codepush.json` and point `baseline` at that file to release a compatible guest. Strict hosts reject updates for a different track, a different major or a version below the native baseline. Existing configurations keep their current channels. Rust callers constructing `UpdateConfiguration` directly can set `track: None` for the existing behavior. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1514](https://github.com/leptoskit/leptoskit/pull/1514)

#### Follow the text size people set on their device

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1582](https://github.com/leptoskit/leptoskit/pull/1582)

Text in an iOS, Windows, or Linux app now grows with the text size the person chose in their device's settings, as it already did in a generated Android app. The app measures the larger text and lays the screen out again, also when the setting changes while it runs.

A new iOS, Windows, or Linux app does this by itself, and so does an existing iOS app after its next build. In an existing Windows or Linux app, add a line to your host program before it calls `start`:

```rust
// linux/src/main.rs
if let Some(settings) = gtk::Settings::default() {
	host.set_text_scale(leptoskit::gtk::text_scale(&settings));
}

// windows/src/main.rs
app.set_text_scale(WindowsWindow::text_scale());
```

To follow a change while the app runs, call it again from `connect_gtk_xft_dpi_notify` on Linux, or when `WindowsWindow::take_settings_change` returns true on Windows.

`NativeSurface`, `WasmHost`, and `DirectHost` have `set_text_scale`, and `leptoskit_gtk::text_scale`, `WindowsWindow::text_scale`, `AndroidBackend::text_scale`, and `leptoskit_uikit::text_scale` read the setting. `UIKitHost` follows it by itself. `WidgetTester::set_text_scale(2.0)` shows a test what someone with text twice as large sees.

#### Write numbers, prices, and dates in every language

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1570](https://github.com/leptoskit/leptoskit/pull/1570)

A message can say how to write a placeholder, and each language does it its own way: `{total, number, ::currency/EUR}` is `€1,234.50` in English and `1.234,50 €` in German. There are formats for grouped numbers, percentages, currencies, short forms such as `1.2K`, dates, and times, for more than 600 locales. Flutter's `format` and `optionalParameters` in an `@key` entry work too. A date is a `leptoskit_l10n::DateTime`, and the `chrono` feature converts `chrono`'s types into it.

Messages can use `selectordinal` for places such as `1st` and `22nd`, and `offset:` in a plural.

**Changed:** `#` in a plural now groups large numbers the way the language does, so 1500 items read `1,500 items`. Run `leptoskit l10n` to rewrite your module. A plain `{count}` still shows the number as it is.

**Fixed:** plurals chose the wrong form for some numbers in Belarusian, Lithuanian, Latvian, and Icelandic, and a `many` form in French, Italian, Spanish, Catalan, or Portuguese never showed. The rules now come straight from Unicode's CLDR 49 and pass every sample it publishes, and the `intl_pluralrules` dependency is gone.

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

- **Android apps show ColorPicker.** A `ColorPicker` was blank in generated Android apps. It is now a button in the app's colour that opens a palette, with a field for any other `#rrggbb`. TalkBack says its label and its colour. Generated Android projects ship one more Kotlin file, `NativeColorButton.kt`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1632](https://github.com/leptoskit/leptoskit/pull/1632)

#### TalkBack skips empty texts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1741](https://github.com/leptoskit/leptoskit/pull/1741)

An empty `Text` in a labelled part of an Android app was a stop of its own: TalkBack said nothing there, and on Android 16 it read a guess at the whole screen. An app with a `ToastViewport` had two of them.

A radio button drawn by the app, as in `SegmentedControl`, now says "selected" as Android's own does, and not "checked".

#### Enter submits a field once, and TalkBack stays on it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1740](https://github.com/leptoskit/leptoskit/pull/1740)

In an Android app, pressing Enter in a text field moved focus to the whole page, and TalkBack read out everything on it. TalkBack now stays on the field. So does focus after Enter on a hardware keyboard, where the next Tab used to start from the top of the page.

On Android 15 and later, Enter on a hardware keyboard also submitted the field twice.

- **TalkBack returns to the field it was on.** When an Android app moved focus to a field, as a form does with the first one that is wrong, a password manager's suggestions opened over it. Once they closed, TalkBack went back to the button pressed before instead of the field and its error. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1748](https://github.com/leptoskit/leptoskit/pull/1748)
- **Android apps open a `Popover` again.** A generated Android app stopped when it opened a `Popover`, and so a `Menu` or `ComboBox`. The view the popover holds already had a parent, which Android's popup window refuses. It now opens. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1594](https://github.com/leptoskit/leptoskit/pull/1594)

#### Going back leads to the link that was opened

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1754](https://github.com/leptoskit/leptoskit/pull/1754)

In a native app, going back moved a screen reader's cursor to the heading of the screen, and someone in a long list had to find their place again. It now moves to the link they had followed, or to the heading when the link is gone. Links in a `For` are built later, and there it is still the heading.

`Arrival::lead_to` is new, for an app with a router of its own.

#### Fit text for people who turned on bold text

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1586](https://github.com/leptoskit/leptoskit/pull/1586)

Someone can ask their device for bold text everywhere. iOS and Android 12 and later then draw every label heavier, which also makes it wider.

- An iOS app measures its text again when Bold Text is switched on or off while it runs. Before, the heavier labels were cut off until the app was started again.
- On iOS, a `TextArea` placeholder that is longer than its line continues on the next one in apps built on `leptoskit_uikit`. Before, it ran out of its box.
- An Android app measures its text as heavy as Android draws it. Before, long labels lost their end.

An iOS host you wrote around a `NativeSurface` yourself calls `leptoskit_uikit::fonts_changed()` and then `refresh_text_measurer` when `legibilityWeight` changes. `UIKitHost` does this by itself.

#### Web pages in Android's Chrome stay readable

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1757](https://github.com/leptoskit/leptoskit/pull/1757)

Chrome stops telling what is on a web page five seconds after the first look at it, unless a screen reader is on. `lk device snapshot` then showed the toolbar and an empty page. LeptosKit now notices, takes Chrome to the background and back, and reads the page. What was typed and which input has the focus stay as they were.

An Android slider that isn't "clickable" gets a ref too, and its name means the slider even with the same words beside it. When a step does need an Appium driver on Android and none can start, the error says which steps don't.

- **Build the CLI once in a source checkout.** Building `leptoskit_cli` from a checkout compiled it again every time, even when nothing had changed, because its build script watched a file that only a release has. Cargo now reuses the finished build. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1769](https://github.com/leptoskit/leptoskit/pull/1769)

#### `ComboBox` works on every native platform

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1599](https://github.com/leptoskit/leptoskit/pull/1599)

An option of a `ComboBox` could not be picked with a mouse or a finger in a native app, only with the keyboard. It can now.

The list also took the keyboard away from its field on Windows and Android. On Windows it closed as soon as it opened, and on Android the field could not be typed in while it showed. On Linux the field selected its text when the list opened, so the second letter typed replaced the first. Typing now goes on while the list is open, and the arrow keys, Enter and Escape work, on iOS and Android with a keyboard connected.

This holds for any `Popover` whose `initial_focus` names an element outside it: focus stays with that element. A press elsewhere still asks to close it, and so does going to another app on Windows and the Back gesture on Android.

On Linux, under X11 without a compositing window manager, a press in any `Popover` could go to what was behind it, so menus could not be clicked either. That is fixed too.

In generated iPhone and iPad apps, an open `Popover` closed by itself when accessibility software read the screen. It now closes only after a touch outside. A list under a field low on the screen opens above it when the on-screen keyboard leaves no room below.

When a menu closes, focus goes back to its button in generated Mac, iPhone and iPad apps too, and a field that gets focus back on the Mac keeps its caret rather than selecting its text.

- **`lk dev` keeps the app running while it rebuilds.** `lk dev` used to stop the app's server before it built a change, so the page stopped answering until the build was done, and stayed down when the build failed. The version you have now keeps running until the next one is ready. On Windows, where a running program can't be replaced, it still stops first. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1640](https://github.com/leptoskit/leptoskit/pull/1640)
- **DevTools takes Skribble's Notebook look.** DevTools now matches the website and docs: white paper with deep indigo ink, a deep indigo night, a brighter yellow for the selected row and the main button, and plain Skribble Noto lettering in place of the sketch hand. Card edges, controls and the main button are drawn at three line weights, so the things you press stand out most. In a forced colour theme, as with more contrast, text now sets in the system's own typeface. The plain page the hub serves when it has no DevTools build uses the same colours. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1537](https://github.com/leptoskit/leptoskit/pull/1537)

#### DevTools shows pages the server rendered

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1640](https://github.com/leptoskit/leptoskit/pull/1640)

DevTools showed an empty element tree for an app whose first page came from its server, which includes every app `lk new` makes. The page now carries each element's source line, component, and key after it hydrates, so the tree, the inspector, and picking work there.

New apps also tell DevTools about their router, so the route panel can open a screen. In an app that doesn't, DevTools loads the address instead of refusing. Reloading a page no longer leaves its old session in the list for a minute.

#### Lay out right-to-left languages from the root

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1564](https://github.com/leptoskit/leptoskit/pull/1564)

Set the direction once, on the outermost element, and everything inside follows: `View().direction(l10n.locale().direction())`. Before, an Arabic or Hebrew screen had to set `Direction::Rtl` on every element. `Locale::direction` says which way a language runs.

Tailwind's logical utilities work on every platform: `ms-*`, `me-*`, `ps-*`, `pe-*`, `start-*`, `end-*`, `border-s`, `border-e`, and `rounded-s`, `-e`, `-ss`, `-se`, `-es`, `-ee`. The `ltr:` and `rtl:` variants apply a class in one direction only.

On the web, an element that sets its direction gets the HTML `dir` attribute instead of the CSS `direction` property.

`Direction` is in the prelude, and has a third value, `Inherit`, and it is the default. A `match` over it needs one more arm; `Direction::is_rtl` is usually shorter.

- **Typing on an iPhone no longer presses the page's Done.** For a moment after typing, iOS reports the keyboard's input view as large as the screen. A command that ran right then took the whole page for covered by the keyboard and pressed "Done" in the navigation bar to close it. In a new contact that saved it half filled in. LeptosKit now goes by the keys. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1757](https://github.com/leptoskit/leptoskit/pull/1757)

#### Say which language a screen is in

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1634](https://github.com/leptoskit/leptoskit/pull/1634)

`Element::language` names the language of an element and everything inside it, so a screen reader speaks Arabic with an Arabic voice instead of an English one. Set it on the outermost element, beside the direction:

```rust
View().language(l10n.locale()).direction(l10n.locale().direction())
```

On the web it is HTML's `lang` attribute, and the outermost element's is also the `lang` of a server-rendered page. VoiceOver and TalkBack get it in generated iOS and Android apps. Words in another language can name their own.

#### Keep typed text in fields without a value

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1581](https://github.com/leptoskit/leptoskit/pull/1581)

A text field that you give no `value` now keeps what the person types on every platform. Before, it lost each letter on the web, in the terminal, and on Linux and Windows as soon as the app redrew the screen, for example to show how many letters were typed. Generated iOS, Android, and macOS apps lost the text when anything else about the field changed.

A field with a `value` works as before: it goes back to the value you render. When you take the value away, the field empties once and then belongs to the person typing in it.

`NumberInput` now takes typed numbers in the terminal, where only the Up and Down keys worked, and it shows its value and reports changes on Windows, where it did neither. `NativeKind::is_text_field` tells a backend which kinds a person types into.

On HarmonyOS, submitting a field without a `value` now sends the text in it instead of nothing.

Backends can ask `NativeProps::field_text` and `NativeProps::field_text_after` what to write into a field.

- **Say where `FileInput` works.** The documentation said that `FileInput` opens a document picker in desktop and mobile apps. It draws nothing there. It now says so, and names `leptoskit_plugin_document_picker`, which opens the system's picker in iOS, Android, and macOS apps. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1743](https://github.com/leptoskit/leptoskit/pull/1743)

#### Name the right focus variant

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1734](https://github.com/leptoskit/leptoskit/pull/1734)

`focus:bg-sky-100` stops an app, because the variant is `focus-visible:`. The error says so now, and the guide and the agent skill list the variant and say which platforms use it.

The skill also said that native apps ignore `hover:`. macOS, Windows and Linux windows show it.

- **Check mobile rollout decisions from a Wasm guest.** On iOS and Android, `leptoskit::guest::rollout` lets an app check for a signed deadline, protect an operation before it starts and acknowledge recovery after saving. An explicit disabled reply keeps the app's existing flow. A missing or failed host cannot grant new sensitive work. Cancelling a wait or closing the guest never clears the hold on updates. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1515](https://github.com/leptoskit/leptoskit/pull/1515)
- **VoiceOver goes through a scrolled page in order.** On iOS, swiping through a page that was scrolled part of the way jumped to the tab bar in the middle of it, and stuck at the page's last element. VoiceOver now goes through all of a `ScrollView` before what is around it. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1742](https://github.com/leptoskit/leptoskit/pull/1742)
- **Know what runs after a review starts again.** A review remembers what was said when you start it again, and it remembered its builds too. So the page, the phone, and the agent took both versions for running while they were still being built. Now they wait for the new builds. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1672](https://github.com/leptoskit/leptoskit/pull/1672)
- **Read tables with VoiceOver on macOS.** A `Table` in a generated Mac app was a table by name only: VoiceOver found neither its rows and columns nor the header over a cell. It now tells how large the table is, where each cell is, and which column and row headers belong to it, as it already does on iOS. A `grid` or `treegrid` counts as a table too. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1706](https://github.com/leptoskit/leptoskit/pull/1706)
- **Build Mac apps behind a compiler cache.** `lk build --platform macos` now tells the compiler where Apple's SDK is. When a compiler cache stood in for Xcode's compiler, a build used to stop with `'os/log.h' file not found` unless you set `SDKROOT` yourself. A value you set still wins. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1544](https://github.com/leptoskit/leptoskit/pull/1544)

#### Install iOS and Android updates at the next cold start

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1515](https://github.com/leptoskit/leptoskit/pull/1515)

When `codepush.json` carries a release `track` object, the generated iOS and Android hosts drop the update bar. Each launch picks one release and keeps it for the whole process, so rotating, reopening a scene, or resuming from the background never swaps the running code or loses what the user typed. After the first confirmed screen, the host checks once in the background and stores any newer release. It installs at the next cold start, as a trial that rolls back if its first screen fails.

While a release waits, a small dismissible card says it installs the next time the app opens. It follows the system's colours and text size, never takes focus, and offers no restart. Configurations without a `track` keep the update bar unchanged.

- **Free the native build lock as soon as a build ends.** `lk` now frees the lock on an app's native build the moment the build or lint ends. If `lk` was starting another program at that instant, the lock could stay held a little longer, and the next step stopped with "another native prepare or build is running for this application". _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1549](https://github.com/leptoskit/leptoskit/pull/1549)

#### Expand binary render wire and optimize native renderers

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1481](https://github.com/leptoskit/leptoskit/pull/1481)

- Switch the macOS host controller from `lk_app_render` JSON decoding to `lk_app_render_pending` and `lk_app_render_binary`, matching iOS and Android.
- Expand the `LKB1` binary render transaction (bits 27–30) with typed encodings for `id`, `scroll_offset`, `focused`, `focus_request`, `overlay`, `slider`, `progress`, text-input props (`read_only`, `max_length`, `autocorrect`, `autocomplete`, `keyboard`, `capitalize`, `submit_label`), and all 21 platform-rendered `aria` fields across Rust, Swift, and Kotlin, eliminating `NativeProps::clone()` and JSON serialization on virtualized lists, scroll views, overlays, inputs, and ARIA widgets.
- Avoid O(N) per-child `NSView.subviews` copies on macOS append (`MacWidgetRenderer`) and track active overlays, scroll views, editors, and Rive nodes in sets on macOS, iOS, and Android so post-commit sweeps are O(1) when absent.
- Skip redundant release-mode Wasm guest `Element::validate()` (the host validates every assembled tree natively), reuse leaf elements by value without constructing dummy `Element::view()` placeholders, and add `font_family` to `LogBudget`'s O(1) prop-size fast path.

#### Each page keeps its own remembered state

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1747](https://github.com/leptoskit/leptoskit/pull/1747)

A component that calls `remember` and is used on two pages carried its value from one page to the next: text typed into a search box on one page showed up in the box on another, and an open menu stayed open. Generated routes now keep a value for each page, and a layout keeps its own as before. Run `leptoskit routes` once to update `routes.rs`.

An app that writes its `Render` by hand can wrap each page in the new `remember::within`.

#### Tooltips, hover styles and right-clicks in desktop windows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1533](https://github.com/leptoskit/leptoskit/pull/1533)

- `Element::tooltip("Rename")` shows the platform's own tooltip: `title` in a browser, and the system tooltip in macOS, Windows, and Linux windows.
- `hover:` classes now apply in macOS, Windows, and Linux windows, as they do on the web. The window restyles the element itself, so moving the pointer never runs the app. `NativeSurface::hover` and `NativeSurface::hovered` do the same for a custom host.
- `Element::on_hover` and `Element::on_context_menu` report from macOS, Windows, and Linux windows, which ignored them before. On Windows the menu key reports as well, and on a Mac so does a Control-click.
- `DirectHost` now applies `active:` and `hover:` classes too, and `WidgetTester` has `hover` and `leave`.
- Only elements that use one of these are tracked (`RareProps::tracks_hover`, `tracks_context_menu`, and `tooltip`), and phones and watches are never sent them.

- **Show a download notice only while an update is eligible.** The iOS and Android hosts recheck a staged release without consuming the app's one-time rollout prompts. The notice stays hidden during protected work and snoozes. Dismissing a download hides the same bundle across windows and restarts. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1515](https://github.com/leptoskit/leptoskit/pull/1515)

#### Slim native host features, linker flags, and size profiles

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1480](https://github.com/leptoskit/leptoskit/pull/1480)

- Generate native host manifests with `leptoskit_bridge_ffi`'s slim `app-core` feature and enable `updates`, `codepush-http`, `dev-reload`, `detailed-errors`, and `rive` only when the app or build mode requires them.
- Gate desktop runner `dev-reload` and `rive` hooks behind optional features and drop unused `codepush-http` from TUI runners; apply `bundle.optimize` release profiles to Linux, Windows, and TUI desktop runners too.
- Disable default `wat` and `detailed-errors` features on `leptoskit_wasm` in the `leptoskit` facade crate.
- Gate the full Rust widget backends in `leptoskit_appkit` and `leptoskit_uikit` behind a default `backend` feature so `leptoskit_bridge_ffi` only compiles `AppKitTextMeasurer` and `UIKitTextMeasurer` for generated macOS and iOS apps.
- Add `strip = "symbols"` and `opt-level = 3` overrides for hot runtime crates (`wasmi`, `wasmi_core`, `wasmi_ir`, `leptoskit_yoga`, `leptoskit_native`) in `HOST_SMALLEST_PROFILE`.
- Add `-fvisibility=hidden -fvisibility-inlines-hidden -Wl,--exclude-libs,ALL -Wl,--icf=safe` to Android CMake builds and Swift `-Osize` + whole-module optimization + Clang `-Os` to Apple Release builds.

- **Release builds keep a `leptoskit_*` app's dynamic classes.** A release web or extension build turns Tailwind classes into a stylesheet ahead of time, and keeps the runtime parser when the app makes classes as it runs, such as `.class(format!("pl-[{}px]", depth * 16))`. That check skipped every package whose name starts with `leptoskit_`, including the app being built, so those classes had no styles. The app being built is now always checked. DevTools was affected: its release build lost the logo mark and the tree's indentation. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1539](https://github.com/leptoskit/leptoskit/pull/1539)

#### Say why a Windows or Linux app stopped

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1750](https://github.com/leptoskit/leptoskit/pull/1750)

When a new Windows or Linux app can't go on, a message shows the reason after its window closes, and screen readers read it. Until now the window closed without a word, and the reason went only to the terminal.

An app made before this keeps its own `main`, so change the last lines of `windows/src/main.rs` and `linux/src/main.rs`:

```rust
fn main() -> runtime::AppResult<()> {
	application::run().inspect_err(|error| {
		leptoskit::windows::show_stopped("My App", &error.to_string());
	})
}
```

On Linux it is `leptoskit::gtk::show_stopped`.

#### Optional wasmi host feature, cached wasm-opt, fast imports

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1482](https://github.com/leptoskit/leptoskit/pull/1482)

- Make `wasmi` optional behind the default `interpreted` feature on `leptoskit_wasm` and add `compiled-only` features on `leptoskit` and `leptoskit_bridge_ffi` so precompiled Wasmtime AOT hosts without OTA Wasm fallback can omit `wasmi` (~647 KB / 30% smaller stripped host shared library).
- Cut `leptoskit_wasm` `node_insert` hot-path map lookups from 11 to 4, avoid allocating in `budget::commit_bytes` when no node sets `id` or `aria`, and cache the host `wasmtime::Engine` in a `OnceLock` across precompiled guest loads.
- Add content-addressed caching (`optimize_guest_cached`) for native guest `wasm-opt` runs under `<target_dir>/leptoskit/cache/guest-opt/`.

- **`wasmtime` is 51.0.2.** `wasmtime` moves from 51.0.1 to 51.0.2, and the 26 crates it ships and compiles with move with it (`cranelift-*`, `pulley-*`, `winch-codegen` and the `wasmtime-*` crates). Wasmtime's runtime runs a native app's guest when the app was compiled ahead of time, and the `leptoskit` CLI's build tools use its compiler. 51.0.1 has three published security advisories: a nested Wasm entry on an async fiber gets a fresh stack limit and lets a guest abort the host (RUSTSEC-2026-0691), Winch's `table.copy`, `table.fill` and `table.init` desynchronise the native stack pointer and can let a guest corrupt host memory (RUSTSEC-2026-0692), and GC on another thread misses Wasm stack roots and corrupts the GC heap, panicking the host (RUSTSEC-2026-0693). 51.0.2 fixes each of them. The patch release changes Wasmtime's internals, not the features leptoskit enables, so nothing in leptoskit's own API changed. Whether any of the advisories was reachable through the way leptoskit uses Wasmtime was not assessed; the update is made because the CLI ships it to users. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1491](https://github.com/leptoskit/leptoskit/pull/1491)

#### Windows apps start and resize again

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1679](https://github.com/leptoskit/leptoskit/pull/1679)

A generated Windows app stopped with "RefCell already mutably borrowed" as soon as its window got a size, which is when it opens. The runner in `windows/src/main.rs` held on to the app while it mounted it.

Apps that already exist keep their own `windows/src/main.rs`. In `install_viewport`, give the call to the plugins a statement of its own:

```rust
let pumped = plugins.borrow_mut().pump(&mut host.borrow_mut());
let result = pumped
	.map_err(|error| -> Box<dyn std::error::Error> { error.into() })
	.and_then(|()| remount(&window, &host.borrow(), &mounted));
```

#### `sr-only` leaves words to screen readers

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1627](https://github.com/leptoskit/leptoskit/pull/1627)

The class `sr-only` takes an element out of sight and out of the layout, and screen readers still get it, on every platform. `not-sr-only` shows it again, as in `sr-only md:not-sr-only`. Both were refused as unknown classes.

`ToastViewport` uses it for the words it has screen readers announce. They used to show as plain text in the corner of the screen, beside the toast itself.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Features

#### Cut Wasm bundle size and runtime overhead across crates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1466](https://github.com/leptoskit/leptoskit/pull/1466)

Reduces Wasm binary size and runtime overhead across the LeptosKit stack:

- Removes `url` (`idna` / ICU tables) from `leptoskit_router` and `leptoskit_plugin_http` on `wasm32`, and removes `parking_lot` from `leptoskit_reactive` and `leptoskit_web` on `wasm32`.
- Gates `#[track_caller]`, `flight_recorder`, and arena tombstones in `leptoskit_reactive` behind the opt-in `diagnostics` feature, switches `SourceSite::file` to `Cow<'static, str>`, and avoids `Vec` allocations on `Store` field hits.
- Fixes `leptoskit_web` hydration SSR style duplication, latches `lift_splash_after_render`, gates `MemoryDom` out of `wasm32`, fixes `props_changed` / `bindings.text` / allocation-free hydration child walking, and outlines `Pattern::href` and high-fanout `Element` builders.
- Adds a release guest `Tailwind::from_guest_raw` fast path, drops workspace-wide `serde_json/float_roundtrip`, caches `leptoskit_skribble` rough drawings, inlines simple `leptoskit_l10n` plural rules, gates `leptoskit_agent_ui` prompt docs behind `reference`, and tightens `leptoskit_cli` release/guest profiles and `.ttf`/`.otf` precompression.

### Fixes

- **Log in to LeptosKit Cloud without a URL.** `lk cloud` commands now default to the hosted control plane at `https://cloud.leptoskit.dev`. `--url` still wins over `LEPTOSKIT_CLOUD_URL`, which wins over `[cloud].url`, and an invalid override is rejected before any request. Credentials stay scoped to each normalized origin, so a self-hosted sign-in never mixes with the hosted one. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1468](https://github.com/leptoskit/leptoskit/pull/1468)

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

- **Run release Android apps as machine code.** `leptoskit native build android --release` (and the other Android targets: `android-x86_64`, Wear OS and Quest) compiles the guest to machine code for the phone, `.leptoskit/<host>/app.cwasm`, with `leptoskit_wasm::package`, and the generated registrant embeds it and creates the app through the new `leptoskit_bridge_ffi::app::create_packaged_with_context`. The host builds with the bridge's new `compiled` feature, which runs that machine code on Wasmtime's runtime. A guest code push delivered after the store build doesn't match the package's fingerprint, so the app interprets it, as it does every guest in a debug build or with a bridge that lacks the feature. `App::packaged` loads a guest the same way from Rust, and app creation logs whether the guest runs as machine code. `WasmHost::packaged` now logs a package from another guest at info rather than as a warning, since code push makes it routine. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1172](https://github.com/leptoskit/leptoskit/pull/1172)

#### `--idp` mounts the drop-in screens; `auth idp enable`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1241](https://github.com/leptoskit/leptoskit/pull/1241)

`leptoskit generate auth --idp` no longer ejects every screen.

It mounts `leptoskit::auth_ui`'s drop-in ones, as a plain run does, and adds `/consent` and `/device`, which mount `Consent` and `DeviceCode`, and a `/sign-in` that goes back to `/oauth/authorize` with `?return_to=`.

The account page lists the person's connected apps by itself, so there are no `/connected-apps` or `/developer-apps` pages, and the drop-in screens go back to the app with `go_to`, so there's no `navigate_with` step.

`--idp --eject` writes their source as before, and an app that ejected its screens keeps them.

`leptoskit auth idp enable` does the same in one command: `[auth.idp]` in leptoskit.toml, the `idp` feature, the screens, and the provider's builder on the server, then lists what's left to wire.

It takes `--eject` and `--force` too.

#### Sign in with another leptoskit app by its address

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1237](https://github.com/leptoskit/leptoskit/pull/1237)

`kind = "leptoskit"`, or `Provider::leptoskit`, signs in with another leptoskit app from its `issuer` alone: "Sign in with MyApp", with no client ID and nothing registered there.

This app serves a metadata document about itself at `/auth/client/{id}` (`Auth::client_document`), and sends that document's URL as its client ID.

The other app, with `[auth.idp] client_documents = true`, reads the document and asks each person once whether to let this app in.

This app needs an `https` `[auth] origin`, or `http` on `localhost` while the other app is there too.

Without `client_documents` there, starting a sign-in fails with an error that says so.

`leptoskit auth provider add myapp --app https://myapp.com` writes the table, and `leptoskit auth doctor` says where the document is and what the other app needs.

#### Organization switcher, organization page, and join page

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1268](https://github.com/leptoskit/leptoskit/pull/1268)

`leptoskit_auth`'s client has a query or a change for each organization route, the same in the browser, in native apps, and while the server renders a page: `use_organizations()`, `use_active_organization()`, `members()`, `organization_invitations()`, `my_invitations()`, and `invitation()`, and `organization_roles()` read them, and `create_organization()`, `update_organization()`, `delete_organization()`, `set_member_role()`, `remove_member()`, `leave_organization()`, `invite_member()`, `revoke_invitation()`, `accept_invitation()`, `accept_my_invitation()`, `decline_invitation()`, and `choose_organization()` change them and refresh what they touch.

The new `GET /auth/session/organization` answers which organization the session works in, `GET /auth/organizations/roles` (`Auth::organization_roles`, `RoleInfo`) lists the roles to choose from with the default one marked, and `ActiveOrganization::can` checks a permission, with an owner allowed everything.

`leptoskit_auth_ui` adds `OrganizationSwitcher`, like Clerk's `<OrganizationSwitcher />`: the organization the session works in, with its logo or initials, and a menu that switches to the person's other organizations or their personal account, joins the ones they were invited to, and makes a new one in a dialog.

"Manage organization" opens `OrganizationProfile` in a dialog, or runs `.manage_organization(..)`, `.on_switch(..)` runs after a switch, and `Element::OrganizationButton` and `Element::OrganizationLogo` take more classes.

`OrganizationProfile`, like Clerk's `<OrganizationProfile />`, is the organization's page: General changes its name, short name and logo, leaves it, and deletes it for an owner who types its name and confirms it's them; Members lists everyone with their roles, invites people by email with a role, and revokes unanswered invitations, each as far as the person's role allows; `.page(..)` adds the app's own pages.

`JoinOrganization` is the page an invitation's link opens: who invited them to what, then Join or Decline, with the sign-in screen first for someone signed out.

With `[auth.organizations]`, `lk generate auth` puts `OrganizationSwitcher` in the bar over the app and adds `/organization` and `/join` routes (or `auth::screens().organization()` and `.join(invitation)` for apps without the file router).

#### IT admins set up an organization from its setup link

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1320](https://github.com/leptoskit/leptoskit/pull/1320)

`OrganizationProfile`'s General page has an "IT admin setup" section for members with `sso:manage`.

They choose what the link sets up, of the domains, single sign-on, and directory sync the server offers, and may give the IT admin's address to email it to.

"Make a link" asks them to confirm it's them when the sign-in is old.

The link is shown once, until they say they've copied it.

Then the section says who it's for or who opened it, what it sets up, and until when, with End.

`OrganizationSetup` is the page the link opens, at `setup_page`.

It says who asked the IT admin to set up what, and that they won't join the organization, with the sign-in screen first for someone signed out, then Start.

Once they've opened it, it shows only the sections the link covers, the same ones the organization page shows, without removing domains or choosing who joins through them, and "I'm done", which ends the link.

`lk generate auth` mounts it at `/setup` for `[auth.organizations]`.

The client has `setup_link()`, `create_setup_link()`, `revoke_setup_link()`, `setup_invitation()`, `claim_setup_link()`, and `finish_setup()`, with `Api::setup_link` and `Api::setup_invitation` for a custom client.

`SetupInvitation::access` is the organization as the IT admin sets it up, once the link is theirs.

`Messages` has the words, from `setup_link_title` to `setup_finished`, and `SetupPart` names each part.

#### Auto-install [theme] tokens across web and native hosts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1317](https://github.com/leptoskit/leptoskit/pull/1317) · _Closed issues:_ [#638](https://github.com/leptoskit/leptoskit/issues/638), [#647](https://github.com/leptoskit/leptoskit/issues/647)

- Add a process-wide fallback store and `Theme::install_global_json` in `leptoskit_native` so theme tokens installed by a host on startup are visible across guest/worker threads.
- Export `lk_theme_install` (C ABI + JNI) in `leptoskit_bridge_ffi` and automatically install bundled `theme.json` during iOS, macOS, and Android host startup before the first guest render.
- Emit and auto-link `leptoskit-theme.css` during web and browser extension builds and write `theme.json` beside `fonts.json` for native builds, eliminating manual Rust token duplication.

#### Build phase timings and Linux fast linker support

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1340](https://github.com/leptoskit/leptoskit/pull/1340) · _Related issues:_ [#1243](https://github.com/leptoskit/leptoskit/issues/1243), [#1244](https://github.com/leptoskit/leptoskit/issues/1244)

`leptoskit build --timings` and `leptoskit dev --timings` print a per-phase timing breakdown covering codegen, parallel server and Wasm client compiles, `wasm-bindgen`/`wasm-opt`, assets, and precompression.

On Linux, host builds automatically use `mold` or `lld` when installed on `PATH` unless the workspace already configures a linker or `LEPTOSKIT_LINKER=default` is set.

#### Support monorepo contexts, Dockerfiles, and services

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1458](https://github.com/leptoskit/leptoskit/pull/1458)

- Add optional `[cloud] context` and `[cloud] dockerfile` settings to `leptoskit.toml`, automatic Cargo workspace root detection for nested workspace crates, and app-scoped `.leptoskitignore` merging (`archive::pack_with_app_ignore`) when packing from a parent build context.
- Detect `rust-toolchain.toml` / `rust-toolchain` channels and propagate `[serve] port`, `app_dir`, `dockerfile`, and `toolchain` in `AppFacts` to control-plane build jobs and `leptoskit-cloud-worker build-app`.
- Add `[services.<name>] share_database = true` so `first-party` companion services can share the app's managed Postgres database (`DATABASE_URL` and pool cap `LEPTOSKIT_DB_MAX_CONNECTIONS`).
- Propagate per-service `env`, custom public `routes`, `port`, and `/app/services/<name>` commands into `ReleaseSpec`, along with cloud-managed `PORT`, `LEPTOSKIT_PUBLIC_ORIGIN`, `LEPTOSKIT_SERVICE_NAME`, `LEPTOSKIT_SERVICE_ADDR`, `LEPTOSKIT_APP_URL`, and `LEPTOSKIT_SERVICE_<NAME>_URL` variables.
- Validate `[cloud]` configuration, project slug collisions, and custom domain collisions across workspace apps in `lk workspace check` and report `cloud_project` in `lk workspace explain`.

#### Grant cloud plans, invite with a plan, and a trial

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1148](https://github.com/leptoskit/leptoskit/pull/1148) · _Related issues:_ [#1142](https://github.com/leptoskit/leptoskit/issues/1142)

An operator can now put an organisation on a plan without payment: `lk cloud operator plan grant <org> --plan pro --days 30` for a month, or with no `--days` until `lk cloud operator plan revoke <org>`.

`lk cloud operator plan list` shows every live grant and when it ends.

A plan is granted only to an organisation nothing pays for: granting one to an organisation with a running subscription is refused with `subscribed`, naming the plan it pays for.

An organisation on a grant may subscribe, and the grant outlasts the subscription's events: while it lasts the organisation stays on the granted plan, and when it ends, on its date or revoked, the organisation is on the plan its subscription pays for, or on `hobby`.

Nothing is deleted when a plan ends; environments the new plan doesn't allow are put to sleep.

On a granted plan with a monthly price and no subscription paying, usage stops at what the plan includes, as it does on a free plan: deploys are refused, environments sleep, hosted pushes pause (from the start of the month on a plan that includes none), and the spend cap can't be raised.

A grant decides nothing once its date has passed, whether or not the sweeper has ended it yet, and an environment is woken or put to sleep only by the plan in force when that is queued.

A subscription is always charged for the plan it was started on, on Stripe and on Solana, never for a granted one.

From the moment an organisation holds a grant or a trial, no usage beyond a plan's allowance is charged for the rest of that calendar month (UTC), nor for any later month in which it still holds the grant at any moment, even after the grant ends or once a subscription starts; what was already charged stays charged.

A plan with no monthly price is priced by agreement and keeps the catalogue's own limits; the default catalogue now has such a plan, `staff`, for operators to grant themselves.

Invites can carry a plan: `lk cloud operator invite issue --plan pro --plan-days 30` gives that plan to whoever redeems it, replacing a trial or an expired grant; an already-admitted organisation with a live non-trial grant or a running subscription keeps its plan and is refused with `plan_not_applied` without consuming a use.

Someone admitted with an invite by an earlier release who redeems it again spends no second use.

Issue invites with a plan once every control-plane pod runs this release.

A control plane can give every new personal organisation a trial with `LEPTOSKIT_CLOUD_TRIAL_PLAN` and `LEPTOSKIT_CLOUD_TRIAL_DAYS` (`[scaling] trial_plan` and `trial_days` in the platform config), once per person.

It refuses to start with a trial plan its catalogue doesn't have.

`lk cloud billing status` shows the grant or trial and when it ends.

When it starts, a control plane asks the payment provider about every running Stripe subscription once, before it exports any metered usage, so a plan change it missed is charged on the right plan.

#### Rename an organisation or change your username

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1139](https://github.com/leptoskit/leptoskit/pull/1139)

An organisation's owner can now give it a new slug, a new name, or both: `rename_organization` in the control plane, `lk cloud org rename <org> --slug <slug> --name <name>` on the command line, and, for your own organisation, the username on the console's account page, which opens in place with **Save** and **Cancel**.

```sh
lk cloud org rename ana --slug ana-lima
```

Everything the organisation has is found by its ID, so projects, environments, tokens, members, billing, logs and image repositories follow the new slug without moving.

Deployed environments keep their addresses.

The old slug is free for anyone at once and nothing redirects from it, so update `[cloud].organization` in any `leptoskit.toml` that names it, and use `--org` with the new one.

A slug can't change while one of the organisation's deployments is in flight (`deployment_in_flight`), and a slug in use is refused (`slug_taken`).

Only an owner may rename, and only when signed in as themselves: API tokens can't.

#### `lk cloud users` finds and helps an app's users

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1388](https://github.com/leptoskit/leptoskit/pull/1388)

`lk cloud users` does from a terminal what an environment's Users pages do in LeptosKit Cloud's console, through the same routes, permissions and audit log.

- `summary` shows how many users the app has, how many signed up and were active in the last 30 days, and how they sign in. `list [search]` lists them newest first, 50 at a time (`--before <id>` for the next page). `show <user>` shows one: addresses, sign-in methods, devices, organisations and the latest activity. `activity <user>` shows more of it.
- `disable <user> --reason ... [--until YYYY-MM-DD]`, `enable`, `unlock`, `reset-two-step`, `sign-out` and `delete <user> --confirm <user>` change one, and `impersonate <user> [--reason ...]` prints a one-minute link that signs a browser in as them. A user is named by their ID or their address.
- A change needs a sign-in from the last five minutes. In a terminal the command asks the browser to confirm it's you, as `lk cloud login --fresh` does, then tries again; with `--json` or in a script it stops with `reauthenticate`. Signing in as someone in production needs `--reason`.

#### `lk cloud users orgs` helps an app's organisations

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1389](https://github.com/leptoskit/leptoskit/pull/1389)

`lk cloud users orgs` does from a terminal what an environment's Organisations pages do in LeptosKit Cloud's console.

- `list [search]` lists the app's organisations, newest first, and `show <organisation>` shows one: its members and invitations, its domains and how they're proven, its single sign-on and last test, its directory sync, how its members must sign in, and its setup link.
- `set-role <organisation> <member> --role ...` and `remove-member <organisation> <member> --confirm <member>` change its members. `setup-link <organisation> [--email ...] [--domains] [--sso] [--directory]` makes a link for its IT admin, covering every part the app has unless parts are named, and `revoke-setup-link` ends it. `delete <organisation> --confirm <organisation>` deletes it.
- An organisation is named by its ID or slug, and a member by their ID or address. Changes need a sign-in from the last five minutes, as for users.

#### API tokens can read an app's users

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1390](https://github.com/leptoskit/leptoskit/pull/1390)

LeptosKit Cloud's API tokens have a `users` scope, which reads an environment's app's users and organisations: `lk cloud users summary`, `list`, `show` and `activity`, and `lk cloud users orgs list` and `show`, so a script or an agent can look someone up.

Make one with `lk cloud token create support --scope users`.

A token with it changes nothing.

Every change to an app's users needs a sign-in from the last five minutes, which a token never has, so the cloud refuses one with `person_required` and the CLI asks for `lk cloud login`.

The app's own auth refuses one too, since the cloud's token for a token's call says nobody signed in.

- `TokenScope::Users` grants `Permission::ViewUsers` alone, which is no longer a person's only. Owners, admins and developers may give it.

#### A waitlist for invite-only clouds

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1149](https://github.com/leptoskit/leptoskit/pull/1149) · _Related issues:_ [#1142](https://github.com/leptoskit/leptoskit/issues/1142)

On an invite-only cloud, someone who has signed in without an invite can now join a waitlist with `lk cloud waitlist join`, using the email address they verified.

Joining again keeps their place, and `lk cloud whoami` says whether they are still waiting.

Operators see everyone who joined, oldest first, with `lk cloud operator waitlist list`, and let someone in with `lk cloud operator waitlist admit <id>`.

That admits the account, makes the person's organisation on the trial, or on a plan the operator names with `--plan pro --days 30`, and mails them that they're in.

Someone who joined and then redeemed an invite or accepted an organisation's invitation is shown as in already.

A plan named on admission is a grant like any other: it is never given to an organisation a subscription pays for, never replaces a plan an operator or an invite already granted, and while it lasts no usage beyond its allowance is charged.

Someone who is in already another way is only marked in, with no plan and no second mail; the command says when either happens.

Accepting an organisation's invitation from two places at once now answers both the same, instead of refusing one with a conflict.

#### Run the DevTools debugger as a standalone desktop app

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1385](https://github.com/leptoskit/leptoskit/pull/1385)

The DevTools interface in `devtools/` now builds and runs natively on Linux (GTK 4) and macOS (AppKit) in addition to the browser hub page and browser DevTools panel.

- Added `linux` and `macos` desktop platforms to `devtools/leptoskit.toml` with host runners in `devtools/linux/` and `devtools/macos/` and the `http` and `store` runtime plugins.
- Added a native guest transport in `devtools/src/hub.rs` using `leptoskit_plugin_http` to call `GET /api/hub`, `GET /api/sessions`, `GET /api/sessions/{id}`, and `POST /api/sessions/{id}/commands`, polling `/api/sessions` and the selected session (every 500 ms while visible when lifecycle is reported, paused while hidden; every 1 s otherwise) and applying results through the same `Model`/`store` paths as the browser interface.
- Added a desktop connect screen (`ConnectScreen`) with a validated hub address field defaulting to `http://127.0.0.1:7340` (remembered across launches via `leptoskit_plugin_store`), connection status, and instructions to start a hub with `leptoskit dev`.

- **Run release desktop apps as machine code.** `leptoskit build --release` for Windows, Linux, and the terminal compiles the app's guest to machine code for the build machine, `assets/app.cwasm` beside `app.wasm`, with the new `leptoskit_wasm::package`, which heads the code with a fingerprint of the wasm it came from, and builds the runner with the facade's new `compiled` feature. New runners load it through `runtime::host`, which calls the new `WasmHost::packaged`: it runs the machine code when this build can and the fingerprint matches the wasm, and otherwise logs why and interprets the wasm, as on a machine whose CPU lacks what the code was compiled for or after code push replaced the guest. Debug builds, and builds of runners that don't call `WasmHost::packaged`, package no machine code and leave the compiled engine out, so an older runner keeps building as it did. A guest the compiler refuses is packaged without machine code, with a warning. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1169](https://github.com/leptoskit/leptoskit/pull/1169)

#### `leptoskit dev` serves guests on loopback with a token

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1297](https://github.com/leptoskit/leptoskit/pull/1297)

`leptoskit dev` now serves the compiled guests of your native apps on a loopback port, so only the apps it launched on this machine, in a simulator or emulator, and a phone plugged in over USB can reach them.

To load the app on a phone over Wi-Fi, pass `--expose-guests`: the printed link and QR code then carry a token made for this run, and the server refuses any guest request whose link does not carry it before it serves or waits for anything, so someone else on the network can no longer download your unreleased guest from the right port.

`leptoskit_codepush::dev`'s `guest_path` now takes that token, and new `fresh_token` and `token_matches` helpers mint one and check a presented one in constant time, so a host can check the same kind of token before it follows a development guest.

`leptoskit_plugin_dev_client`'s `session_link` takes the token for the link it renders, and `guest_url` refuses an address that carries no token.

#### Subsecond theme and `.class(...)` hot-patching in dev

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1341](https://github.com/leptoskit/leptoskit/pull/1341) · _Closed issues:_ [#1243](https://github.com/leptoskit/leptoskit/issues/1243), [#1244](https://github.com/leptoskit/leptoskit/issues/1244)

`leptoskit dev` now skips Cargo entirely when only `[theme]` changes in `leptoskit.toml`, refreshing web theme and font stylesheets in milliseconds.

For `.rs` edits that change only string literals inside `.class("...")` calls, the dev loop verifies the edit with `syn`, compiles the updated Tailwind CSS directly into `dist/_leptoskit/hot-patch.css` and `hot-patch.json` in subsecond time, and falls back cleanly on structural Rust edits.

#### Control devices on other machines with named remotes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1357](https://github.com/leptoskit/leptoskit/pull/1357)

`leptoskit device` and `leptoskit mcp` can now discover and control simulators, phones, emulators, AVDs, and macOS/Linux desktops attached to other machines without installing anything on those machines.

Register a remote once in `$XDG_CONFIG_HOME/leptoskit/devices.toml` using `leptoskit device remote add <name> ssh://[user@]host[:port]` or `adb://host[:port]`, inspect configured remotes with `remote list` and `remote check`, or discover Tailscale and `~/.ssh/config` candidates with `remote scan [--add]`.

`leptoskit device list` merges local and remote devices concurrently (with `--local` and repeatable `--remote <name>` filters) and reports unreachable remotes instead of failing.

Passing a unique `--device <id>` automatically routes commands to the machine holding that device, while control documents and MCP tools (`list_devices`, `control`, `screenshot`, `read_logs`) accept configured remote names only and automatically tunnel Appium traffic over SSH when needed.

#### Compact device snapshots with refs and four device steps

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1380](https://github.com/leptoskit/leptoskit/pull/1380)

`leptoskit device` and `leptoskit mcp` can now read the screen as a compact accessibility tree with short refs (`@e1`, `@e2`, …) and act on those refs without opening an Appium session on Android.

- Add the `snapshot` step (CLI `leptoskit device snapshot` with `--interactive`, `--depth`, `--unchanged-since`, `--driver`, and `--json`; MCP `snapshot` tool), reading Android screens directly via `adb exec-out uiautomator dump /dev/tty` and iOS/macOS screens through the driver session.
- Add `Locator::Ref` (`{"by":"ref","value":"e3"}` or pinned `"e3@<hash>"`, CLI `--locator-ref`) so `tap` and `enter_text` target elements from the last snapshot (`adb` ref tables persist under `<target.artifacts>/refs/`; driver snapshot refs live in memory for a single `device run`).
- Add `wait` (up to 60,000 ms), `open_url` (CLI `device open-url`), `set_appearance` (CLI `device appearance`), and `clear_app_data` (CLI `device clear-app-data`), all routed through configured remotes with proper Android device-shell quoting.
- Scale inline MCP `screenshot` PNGs to at most `max_edge` pixels on the longest edge (default 1568, `0` for original resolution, never upscaling) while keeping the saved artifact at full resolution and reporting original size, returned size, and per-axis coordinate scale factors (`scale_x`, `scale_y`).
- **Behavior change (`start_app` on Android):** every Android `adb shell` invocation now quotes each element of `start_app` `arguments` as a single literal device-shell argument. Control documents that previously packed multiple words into one element (such as `["--es greeting hello"]`) must now pass each token as its own element (`["--es", "greeting", "hello"]`).

#### A redesigned DevTools interface

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1449](https://github.com/leptoskit/leptoskit/pull/1449)

The interface the DevTools hub serves (and the browser panel frames) follows the project's design language in its "Working" register: the sketch and mono lettering, paper and ink tokens in light and dark, hairline rules, and state shown as an icon and a word as well as a colour.

Highlights:

- Every list (queries, forms, state, calls, commits) sizes its columns from what it holds and cuts text at whole words, never mid-word, from 320px phones to wide windows and in the 1000×560 browser panel.
- Values and tree rows that differ on the app's other platforms are marked, and a toolbar button (or Alt+Up and Alt+Down) steps through them.
- Following a link (a commit's "just before it" call, another platform's value) adds a Back button, also on Alt+Left, that names where it goes.
- When the hub stops answering, a band says since when, keeps what was shown, refuses actions that wouldn't arrive, and reconnects on its own or on "Reconnect now".
- Commit profiling draws a median tick through every bar and keeps its figures after profiling stops; a call that failed says how.

The hub now serves TrueType and OpenType fonts with their own content types, for the interface's lettering.

#### Overhaul docs, MDT reuse, offline CLI skill, and site

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1438](https://github.com/leptoskit/leptoskit/pull/1438)

- Embed the complete `leptoskit` agent skill (root `SKILL.md` plus all 13 domain references) directly inside `leptoskit_cli`, adding offline `lk skill list`, `lk skill show <topic>`, and `lk skill install`, alongside agent-discoverable `lk --help` output.
- Upgrade `leptoskit_docs` with breadcrumb navigation, Copy Markdown / View Markdown / `llms.txt` page actions, language-labelled code block headers with non-overlapping Copy controls, collapsible nested sidebar branches, a mobile collapsible table of contents, a single-pass search highlighter fix, quick-jump search links, and Latin font subset loading (39 KB vs. 616 KB initial font transfer).
- Unify all 191 crate READMEs, crate `//!` module docs, root `readme.md`, public book chapters, and agent skill references under single-source MDT templates (`.templates/*.t.md`), removing migration guides and outdated version notes across the documentation.
- Fix `leptoskit_lint` to walk closures, iterators, conditionals, and non-tree arguments inside builder trees so nested lint violations (such as missing `Image` accessibility labels) are caught reliably.
- Preserve custom AI client deeplink schemes (such as `cursor://` and `vscode:`) in `leptoskit_mcp_ui::ConnectAi` when an explicit `.on_open_url(...)` handler is attached.

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

- **Bundle [theme.fonts] stylesheets in browser extensions.** Validate `[theme.fonts]` files during extension builds, write `leptoskit-fonts.css` into every packaged extension, and link it automatically in all generated extension HTML pages before `assets/app.css`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1316](https://github.com/leptoskit/leptoskit/pull/1316) · _Closed issues:_ [#640](https://github.com/leptoskit/leptoskit/issues/640)

#### A CLI can ask for a recent sign-in

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1384](https://github.com/leptoskit/leptoskit/pull/1384)

A device that signs in with the device flow can now ask for a recent sign-in, as an app can at `/oauth/authorize`, so a CLI can do what needs one.

- `POST /oauth/device_authorization` takes `max_age`, in seconds. Approving with an older proof answers `step_up_required`, or `reauthenticate` for someone with no second factor, until the person confirms it's them; any proof given after the device asked counts, so `max_age=0` asks for a new one every time. The tokens' `auth_time` is when the person last proved who they are, a step-up included. `Idp::authorize_device` takes the `max_age`, and the device codes table gains a column for it.
- `leptoskit_auth_ui`'s `DeviceCode` asks the person to confirm it's them, or to sign in again, then approves. `ConfirmItsYou` is the same dialog for an app's own screens.
- `lk cloud login --fresh` asks for one, and LeptosKit Cloud's device page asks the person to confirm it's them before approving it. Changes that need a recent sign-in, such as changing an app's users, then work from the CLI for five minutes.

#### generate auth mounts the drop-in screens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1224](https://github.com/leptoskit/leptoskit/pull/1224)

`leptoskit generate auth` and `leptoskit new --auth` now mount `leptoskit::auth_ui`'s drop-in screens (`SignIn`, `Account`, and `UserButton`) from one small `src/auth/mod.rs`, which the app restyles in its `appearance()`.

They turn on leptoskit's `auth-ui` feature, and with the file router write `/sign-in` and `/account`.

Signed in, `auth::screens().gate(..)` shows the app under a bar with the user button.

`leptoskit generate auth --eject` writes the screens' source into `src/auth/` as before, with `/sign-in`, `/devices`, and `/security`.

`--idp` ejects too, since its screens have no drop-in version yet, and a run in an app that ejected its screens before keeps them.

The ejected screens gain `Screens::account`, so an `/account` route written before ejecting still builds.

- **Add MCP provider plugin codegen and CLI commands.** Add `leptoskit_mcp_codegen` and app-facing `leptoskit mcp` CLI commands (`enable`, `spec`, `list`, `doctor`, `plugin generate [--check]`, `plugin list`, `install`, and `call`) with extensible `ProviderPlugin` / `ProviderRegistry` support, `[mcp.plugins.custom.<id>]` template/command hooks, deterministic `.mcpb` Desktop Extension bundles, `TOOLS.md` review tables for Meta Muse, Official MCP Registry `server.json`, marketplace indexes, and safe local JSON config installation. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1373](https://github.com/leptoskit/leptoskit/pull/1373)

#### Add --workspaces and --suggest-components to lint

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1324](https://github.com/leptoskit/leptoskit/pull/1324) · _Closed issues:_ [#636](https://github.com/leptoskit/leptoskit/issues/636), [#644](https://github.com/leptoskit/leptoskit/issues/644)

- Add `leptoskit_lint::discover_projects` and `leptoskit lint --workspaces` (plus `leptoskit-lint --workspaces`) to discover every `leptoskit.toml` under a monorepo root, apply each project's own `[lint]` config, and print one aggregated summary for CI.
- Add `leptoskit_lint::suggest_components` and `--suggest-components` to list `snake_case` free functions returning views (`IntoView`, `AnyView`, `Element`, `Fragment`) alongside their suggested PascalCase `#[component]` names and any borrowed parameters, while skipping `impl` trait methods such as `LazyRoute::view`.

#### Opt-in foreground-only mode for the location plugin

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1190](https://github.com/leptoskit/leptoskit/pull/1190)

Apps that only need location while they are in use can now opt in to foreground-only host generation under `[native.plugin-options.location]`:

```toml
[native]
plugins = ["location"]

[native.plugin-options.location]
foreground-only = true
```

When `foreground-only = true` is set, the iOS host requires only `NSLocationWhenInUseUsageDescription` and does not add `location` to `UIBackgroundModes`, and the Android manifest omits `ACCESS_BACKGROUND_LOCATION` and `FOREGROUND_SERVICE_LOCATION` (keeping only `ACCESS_COARSE_LOCATION` and `ACCESS_FINE_LOCATION`).

At runtime in a foreground-only host, `request_background_permission` and `start_updates` with `background: true` return `Unavailable` explicitly instead of silently doing nothing or raising an OS exception, while all foreground permission, fix, and update paths work unchanged.

When the setting is omitted (or `foreground-only = false`), generated output and runtime behaviour stay unchanged.

- **Run release macOS apps as machine code.** `leptoskit build --platform macos --release` now compiles the guest to machine code for the Mac it builds on, as Android release builds do, and the AppKit host runs that instead of interpreting the wasm. Debug builds still interpret. `leptoskit publish macos` signs the distributed app with `com.apple.security.cs.allow-unsigned-executable-memory`, which the hardened runtime requires before Wasmtime can map the machine code, since Wasmtime has no `MAP_JIT` support for the narrower `allow-jit` entitlement (bytecodealliance/wasmtime#11989). A push-enabled app gets the APNs environment in the same entitlements, as before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1195](https://github.com/leptoskit/leptoskit/pull/1195)

#### Native guests always compile for speed

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1152](https://github.com/leptoskit/leptoskit/pull/1152)

Release builds of a native app now compile its wasm guest with a `leptoskit-guest` profile: `release` with fat LTO and one codegen unit at `opt-level = 3`, whatever `bundle.optimize` says.

The guest runs under an interpreter, which executes size-optimized code far slower.

On leptoskit's screen benchmark, after `wasm-opt`, this profile made scrolling a list 5% to 7% cheaper and the module 5% smaller than plain `release`, while `optimize = "smallest"`'s `opt-level = "z"` had made the same scrolling 56% to 59% more expensive.

`optimize = "smallest"` still shrinks web clients and native host libraries, a debug build still compiles its guest with plain `release` so rebuilds stay quick, and `bundle.cargo_profile` still picks your own profile for both.

#### Port reactive runtime and wire causal observability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1173](https://github.com/leptoskit/leptoskit/pull/1173)

Core UI, routing, hooks, plugin, and app crates now run on `leptoskit_reactive` instead of `reactive_graph`, `reactive_stores`, and `any_spawner`, removing `wasm-bindgen` imports completely from native Wasm guests (verified on `hooks_guest_probe`, `agent_ui_guest_probe`, `soundboard_example`, and `leptoskit` with `guest,devtools`).

Causal reactive graph snapshots and zero-PII flight-recorder breadcrumbs are now wired end to end:

- `leptoskit_log` panic reports include recent reactive flight-recorder breadcrumbs with exact `file:line:col` call sites and zero signal values.
- `leptoskit_apm` snapshots carry zero-PII `ReactiveEvidence` breadcrumbs.
- `leptoskit_devtools_protocol`, `leptoskit_plugin_devtools`, and `leptoskit_devtools` expose live reactive graph nodes, edges, causal execution triggers, dependency cycles, disposal records, use-after-dispose violations, and flight-recorder trails.
- `leptoskit mcp` adds `inspect_reactive_graph`, `why_rendered`, and `flight_recorder` tools and surfaces reactive cycles and use-after-dispose faults in `runtime_errors`.
- `leptoskit_reactive` adds `ArcField<T>`, `From<T>` / `From<&str>` conversions on `Signal<T>`, callable write syntax on `WriteSignal` / `ArcWriteSignal`, and a transitional `leptos-bridge` feature (enabled only for web/query builds, never for native guests).

#### Harden worker sandboxes, desktop plugins, and releases

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1411](https://github.com/leptoskit/leptoskit/pull/1411)

Completed Track D runtime and release hardening across cloud workers, desktop/terminal hosts, Android builds, and infrastructure graph releases:

- **Fail-closed build worker sandboxing (`leptoskit_cloud_worker`, `leptoskit_cloud_platform`)**: `leptoskit-cloud-worker run` for `build` workers now requires an explicit sandbox (`--build-sandbox`, `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`, or a hardened built-in profile) unless `--allow-unsandboxed-builds` is explicitly passed. `external-microvm` fails closed without a sandbox runner in both the worker and `build-app`, hyphen-prefixed sandbox arguments (`--build-sandbox --unshare-pid`) are accepted by clap, and `leptoskit_cloud_platform` emits `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE=rootless-buildkit` on rootless build-worker pods.
- **Windows & terminal `PluginHost` wiring (`leptoskit_cli`, `leptoskit_bridge_ffi`)**: Enabled Sync, Worker, and Async Rust plugins on Windows and terminal runners (`HostCapabilities`, `rust_desktop.rs`, `WindowsMain.rs`, `TuiMain.rs`, and `new_project.rs`), removed the obsolete `without_plugins` workaround, and added `PluginHost::has_running` and `PluginHost::pump_changed` for poll-driven runners.
- **Android Studio JBR auto-detection (`leptoskit_cli`)**: `gradle_build` and `gradle_release` automatically detect Android Studio's bundled JetBrains Runtime (macOS, Linux, Windows) when `JAVA_HOME` is unset or invalid without overriding a valid user `JAVA_HOME`.
- **Strict graph approvals & ordered dependency activation (`leptoskit_cli`)**: Implemented `--policy strict` Ed25519 quorum verification (`--approval`, `--approval-trust`, independent pins, TOCTOU recheck before activation) and deterministic topological host/unit dependency activation (`ordering.rs` + `unit_order` enforcement in `instances.py`).

#### Switch toolchain to stable Rust and drop `nightly` features

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1163](https://github.com/leptoskit/leptoskit/pull/1163)

Removes the nightly Rust compiler requirement across the workspace, scaffolds, CI, and formatting:

- Pins `rust-toolchain.toml`, generated app scaffolds, Dockerfiles, and CI workflows to stable Rust `1.98.0` (retaining MSRV `1.95.0` due to `wasm_split_cli_support`'s `if let` match guards and `Atomic*::try_update`).
- Removes unstable-only `rustfmt.toml` options and defaults `[format] rustfmt_toolchain` to `"stable"`.
- Removes the `nightly` Cargo feature from `leptoskit`, `leptoskit_query`, and `leptoskit_rpc`.

#### Inspect and replay traces from `lk debug` and `lk mcp`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1395](https://github.com/leptoskit/leptoskit/pull/1395)

Add offline trace inspection and deterministic replay to `leptoskit debug` and `leptoskit mcp`:

- **`trace_store`** (`.leptoskit/traces/<id>.lktrace` and content-addressed `.leptoskit/traces/guests/<sha256>.wasm`): lists traces newest first, loads by id or file path, saves traces with optional guest binaries, and verifies guest SHA-256 digests against the store or `--guest <path>`.
- **`lk debug` subcommands**: `lk debug traces [--json]`, `lk debug trace show <trace> [--json] [--inputs N]` (outcome, header metadata, observation counts, and plain-word input descriptions with resolved node targets when the guest is cached), and `lk debug replay <trace> [--until <step>] [--guest <path>] [--depth N] [--json]`.
- **`lk mcp` trace tools**: `trace_list`, `trace_show`, `trace_replay`, and `trace_inspect` with bounded context outputs.
- **Additive replay helpers**: `TreeNode` in `leptoskit_trace` carries optional `label`, `source`, and `component` metadata populated by `leptoskit_wasm::replay`, alongside `replay_with_snapshots` and `EventKind::from_code` / `EventKind::name`.
- **Docs and skill**: adds the trace replay guide and the "Debug a crash from a trace" workflow in `skills/leptoskit/SKILL.md`.

#### Add multi-transport CLI support and register leptoskit_wire

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1405](https://github.com/leptoskit/leptoskit/pull/1405)

- Registered `leptoskit_wire` in `monochange.toml` (lockstep crates.io release group, package declaration, `#![no_std]` Wasm CI matrix, and benchmark lockfile refreshes) and `setup/scripts/clippy.sh`.
- Added `--transport <json|wire|wire+raw|wire+lz4|wire+deflate>` (plus `<PKG>_TRANSPORT` / `LEPTOSKIT_RPC_TRANSPORT` env fallback and the missing `leptoskit_wire` dependency in `Cargo.toml`) to generated `--target cli` crates when binary wire is enabled.
- Added repeatable/comma-delimited `--transport` (e.g. `--transport json,wire`) and `--default-transport` flags to `leptoskit rpc generate`.
- Upgraded `leptoskit_rpc` HTTP `Accept` negotiation to honor RFC 9110 `q=` quality weights and `q=0` exclusions across comma-separated multi-transport headers.

- **Add zero-dependency LKW v1 binary columnar wire codecs (`wire.{ts,py,go,dart}` and `leptoskit_wire` for Rust) to generated RPC SDKs across TypeScript, Python (sync `Client` and `AsyncClient`), Go, Dart, and Rust when `[rpc].transports` includes `"wire"`, honoring `[rpc].default_transport` in generated clients and injecting `LEPTOSKIT_RPC_DEFAULT_TRANSPORT` into CLI builds (`leptoskit dev` / `leptoskit build`).** Also allow wire-isomorphic `Newtype(Tuple) <-> Tuple` and `Newtype(Struct) <-> Struct` enum variant deserialization in `leptoskit_wire` so JSON-Schema-generated Rust SDK enums interoperate seamlessly with native Rust tuple/struct variants. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1396](https://github.com/leptoskit/leptoskit/pull/1396)

### Fixes

#### Password managers save passkeys after password sign-ins

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1251](https://github.com/leptoskit/leptoskit/pull/1251)

After someone signs in with a password, and its second step when the account has one, the browser client asks the password manager to save a passkey quietly with WebAuthn conditional create.

Google Password Manager in Chrome and Apple Passwords in Safari 18 and later do, so the next sign-in can use the passkey instead.

- `POST /auth/passkey/upgrade/options` and `POST /auth/passkey/upgrade` (`Auth::begin_passkey_upgrade`, `Auth::finish_passkey_upgrade`) take the saved passkey for a session signed in within ten minutes. The passkey is named like any other and the account is emailed.
- Nobody confirms a passkey saved this way, so `Passkey::automatic` and `PasskeyInfo::automatic` mark it, and it turns on no two-step verification and brings no recovery codes until the person adds an authenticator or a passkey themselves. Signing in with it still checks the person, at `aal2`.
- `[auth] automatic_passkeys = false` (or `AuthBuilder::automatic_passkeys(false)`) turns it off; the routes then answer `unsupported`.
- The drop-in Security screen and the generated one say "Saved by your password manager" beside such a passkey.

The auth tables gain `auth_passkeys.automatic`: run `lk db migration create` in apps with their own migrations.

#### Ask Cloudflare Turnstile before emailing codes or passwords

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1257](https://github.com/leptoskit/leptoskit/pull/1257)

Apps can now ask for proof a person, not a bot, is there before a sign-in code is emailed (which signs in, signs up, and resets a password) and before a password is checked.

Cloudflare Turnstile is built in: turn on `leptoskit`'s `auth-turnstile` feature (`leptoskit_auth`'s `turnstile`) on the server and add `[auth.human_check]` with `kind = "turnstile"`, the widget's `site_key`, and `secret_env` (default `TURNSTILE_SECRET_KEY`).

`AuthBuilder::human_check` takes `auth::Turnstile` or any `auth::HumanCheck` of your own.

A request without proof is refused with `AuthError::NotHuman` (`human_check`) before rate limits count it.

The browser client then reads `GET /auth/human-check`, runs Turnstile's widget in `interaction-only` mode, showing its box over the page only when Turnstile asks something, and sends the request again with the token in the `leptoskit-human` header; after that it runs the check first.

The server accepts a token only from `siteverify`, only for its action (`send_code` or `password_sign_in`), and only on the host of `[auth] origin`, and refuses when Cloudflare can't be reached.

Native apps can't run the widget yet: their requests carry `leptoskit-client: native`, and `native_apps = true` lets them through without a token, which any client can claim.

`leptoskit generate auth` turns `auth-turnstile` on for the server when `[auth.human_check]` is set, and `leptoskit auth doctor` checks the secret and warns about native apps.

#### Confirm a password sign-in from a new device by email

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1256](https://github.com/leptoskit/leptoskit/pull/1256)

A right password on a device that hasn't signed in to the account before, on an account with no second step, no longer signs in on its own: the server emails the person a sign-in code, saying which device and where it was, and answers `AuthError::NewDevice` (403 `new_device`).

Entering the code with `verify_email_code` finishes signing in, and the device is known from then on.

Accounts with a second step get that step instead, as before.

Clerk calls this device trust.

Browsers are known by the `__Host-device` cookie they already had.

Native apps now get a device key from the server in `Tokens::device_key` the first time they sign in on a device; the client keeps it in the secure store, past sign-out, and sends it as the `leptoskit-device` header (`DEVICE_KEY_HEADER`).

Custom `Credentials` stores can implement `device_key`, which defaults to none.

`[auth.passwords] confirm_new_devices = false` (`PasswordOptions::confirm_new_devices`) turns it off.

`EmailRenderer` gains `new_device_code`, which renders the built-in email unless you override it.

The drop-in `SignIn` and the screens `lk generate auth --passwords` writes move to the code step with a message saying why.

#### Organizations: teams, roles, and invitations by email

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1264](https://github.com/leptoskit/leptoskit/pull/1264)

`leptoskit_auth`'s new `organizations` feature (`auth-organizations` in `leptoskit`) and `[auth.organizations]` (or `AuthBuilder::organizations` with `OrganizationOptions`) let people make organizations, invite others by email, and give each member a role.

`owner` may do everything, `admin` may change the organization and its members, `member` may see who else is there, and `[auth.organizations.roles]` adds the app's own roles and permissions, such as `billing = ["billing:manage"]`; `Auth::organization_allows` checks one.

Every organization keeps an owner: its last one can't leave, step down, or delete their account while others are in it.

An invitation's emailed link (`EmailRenderer::organization_invitation`) opens the app's `invitation_page` (`/join` by default), works once for `invitation_days` (7), and only for someone signed in with the invited address.

Each session works in one organization, which `GET /auth/session` reports as `organization` with its role and permissions; `POST /auth/session/organization` switches it, and a new sign-in starts where the last one was.

Deleting an account deletes the organizations it was alone in, and merging accounts moves memberships.

The routes live under `/auth/organizations`, `/auth/invitations`, and `/auth/session/organization`, and exist only when the app has organizations.

`lk generate auth` turns `auth-organizations` on for the server when the table is there.

Auth tables gain `organizations`, `memberships`, `invitations`, and `sessions.organization_id`, with new event kinds for making, deleting, joining, leaving, removal, role changes, and invitations: run `lk db migration create` in apps with their own migrations.

LeptosKit Cloud has its migration.

#### Passkey managers drop removed passkeys

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1250](https://github.com/leptoskit/leptoskit/pull/1250)

The browser client now keeps the person's passkey manager in step with the server, through the [WebAuthn Signal API](https://developer.chrome.com/docs/identity/webauthn-signal-api), where the browser has it (Chrome and Edge 132 and later, Safari 26).

- After each sign-in, each passkey added or removed, and each change of primary address, it reads the new `GET /auth/passkeys/signals` (`PasskeySignals`) and tells the passkey manager which passkeys the account still has, and the name they show. It stops offering removed ones. A browser without the API asks nothing.
- Signing in with a passkey no account has answers `404 unknown_passkey` (`AuthError::UnknownPasskey`) instead of `passkey_failed`, and the client tells the passkey manager to forget it.
- A passkey that came along when two accounts merged now signs in on its own. It carries the other account's user handle, which sign-in used to refuse.
- `ErrorResponse::passkey_was_chosen()` says whether a passkey sign-in failed after the person picked a passkey. The drop-in `SignIn`, the generated sign-in page, and Huddle now show such a failure when it began in the email field's suggestions, not only from the "Sign in with a passkey" button.

- **Binary props expansion and native platform parity.** Extended the `LKB1` binary render transaction with typed fields for `direction`, `italic`, `line_height`, `font_family`, `checked`, `running`, `border_widths`, and `spans`, eliminating JSON fallback on hot widgets and cutting wire size by >3x. Updated macOS, iOS, and Android renderers with full WAI-ARIA roles/states/live announcements, RTL layout and text alignment, system-font italic, per-edge borders, rich `TextSpan` rendering, controlled text input rollback, OS reduced-motion support, and native `Select`/`ColorPicker` controls, and wired OS dark-mode propagation in Linux, Windows, and TUI hosts. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1367](https://github.com/leptoskit/leptoskit/pull/1367)

#### Make doctor wasm-bindgen check advisory on native apps

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1323](https://github.com/leptoskit/leptoskit/pull/1323) · _Closed issues:_ [#646](https://github.com/leptoskit/leptoskit/issues/646)

- Treat `project wasm-bindgen` in `leptoskit doctor` as advisory (`required: false`) when a project targets only native platforms (`android`, `ios`, desktop, `tui`, `harmonyos`), since native guest builds do not run `wasm-bindgen`.
- Include the exact `Cargo.lock` path, `--manifest-path <workspace>/Cargo.toml` update command, and `[workspace.dependencies]` pin hint in `wasm-bindgen` mismatch messages so nested monorepo workspaces update the right lockfile.

#### Name build caches and collections by organisation ID

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1138](https://github.com/leptoskit/leptoskit/pull/1138)

A build worker's caches are now named by the organisation's and project's IDs instead of their slugs: the folder that holds Cargo, sccache and BuildKit state (`tenants/org_<id>/project_<id>`), the remote S3 cache, and the fallback Dockerfile's cache mounts.

A slug can be given up and taken by another organisation, and a cache named by it would have handed the new holder the last one's compiled output and private checkouts.

`claim` sends the IDs with every build and publish as `tenant`, read from the job's row, so a build queued before a slug changed is named the same as one queued after.

A job from a control plane that sends no IDs is still named by its slugs, apart from any ID's.

The upgrade costs each project one cold build on each worker; the caches named by slugs expire as any unused cache does, after 7 idle days by default.

Solana collection is now settled against the organisation ID a quote names.

`reserve_solana_collection` and `record_solana_collection` take `organization_id` in place of the `organization` slug, and `lk cloud operator solana collect` sends it, so a slug that changes hands between quoting and recording never moves a payment to another organisation.

#### Keep tenant Cargo configuration off the build worker's host

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1279](https://github.com/leptoskit/leptoskit/pull/1279)

A cloud build's first step for a project without a Dockerfile, `lk generate deploy --target docker`, now runs under the same sandbox runner as the build steps it precedes, instead of directly on the worker host.

The installed-service fetch inside generation no longer reads the project's `.cargo/config.toml`: resolving a `[services]` entry runs cargo from a directory outside the project, because cargo discovers configuration from the working directory, and a tenant's checked-in configuration names programs cargo executes while resolving (a registry credential provider above all).

On your own machine this means fetch resolves from the default registry source: a project-level mirror or credential provider in `.cargo/config.toml` no longer applies to installed-service fetching, while the `--no-deps` metadata reads keep honouring it.

- **Devtools tools only call a loopback http hub.** The devtools MCP tools and `lk debug` find the hub through `.leptoskit/devtools.json`. A file naming any other origin is now refused before anything is sent: only plain http on the machine's loopback, without a path, query, fragment or credentials — the shape `leptoskit dev` itself writes. The tools also no longer follow redirects, so a `devtools.json` committed to a cloned repository can no longer point those requests somewhere else. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1301](https://github.com/leptoskit/leptoskit/pull/1301)

#### Apps sign in by the URL of their own document

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1235](https://github.com/leptoskit/leptoskit/pull/1235)

With `[auth.idp] client_documents = true`, or `IdpBuilder::client_documents`, an app can send the URL of a metadata document describing it as its `client_id`, as MCP clients such as Claude and VS Code do (Client ID Metadata Documents).

Nobody registers it first.

The provider fetches the document, checks it, and keeps it as an app of its own, so grants and pairwise subjects carry on.

It fetches the document again after its `Cache-Control` says, between five minutes and a day.

Discovery says `client_id_metadata_document_supported`.

`client_document_hosts` limits which hosts documents may come from.

Such an app is public with PKCE or uses `private_key_jwt`, with keys in `jwks` or at `jwks_uri`.

It can't act as itself or introspect tokens, and people always consent to it.

A document that can't be fetched or used stops the sign-in on the provider's error page, which says why.

The provider fetches only from public addresses, which it resolves itself and then connects to.

It follows no redirects, uses no proxy, reads at most 5 KB, and gives up after five seconds.

`ClientDocuments::fetch_with` swaps in a fetcher of your own.

`AppInfo.site` carries the document's host to consent, device and connected-app screens.

`ConsentRequest.returns_to_device` flags such an app sending people back to their own device, where any app could be listening.

The generated consent page shows both, and `leptoskit auth idp client list` marks these apps.

The clients table's `client_id` now holds up to 2048 characters, and the new `document_refresh_at` column records when to fetch again.

Both need a migration.

#### Give Linux apps the display frame clock

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1188](https://github.com/leptoskit/leptoskit/pull/1188)

`leptoskit::guest::next_frame` answered `Unavailable` on Linux, because the GTK runner offered no frame clock, so an app animating there could only follow a timer.

`PluginHost` now offers one: `enable_frames` registers it, `wants_frame` says whether the guest waits for a frame, and `frame` resolves every wait and lets the guest render inside the same callback.

`Frame` is re-exported from `leptoskit_bridge_ffi::app`.

The Linux runner that `leptoskit new` writes turns it on and drives it from the window's GTK frame clock, only while the guest waits, so an idle app draws no frames.

An existing Linux runner gets it by calling `plugins.enable_frames(&mut host)?` after `generated::plugins` and running `PluginHost::frame` from a tick callback while `wants_frame` holds; see the runner template's `GuestWake`.

#### Add MCP config, RPC dispatch seam, and OAuth hardening

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1364](https://github.com/leptoskit/leptoskit/pull/1364)

Prepares the core configuration, authentication, RPC, and identity-provider seams for first-class Model Context Protocol (MCP) support:

- **`leptoskit_config`**: Adds the `[mcp]` configuration table (`path`, `expose = "annotated" | "scoped" | "public"`, `auth`, `scope_visibility`, `allowed_origins`, `max_body_bytes`, `rate_limit_per_minute`, `[mcp.providers]`, and extensible `[mcp.plugins]` with `[mcp.plugins.custom.<id>]` custom provider hooks) plus MCP-ready `[auth.idp]` hardening options (`redirect_schemes`, `trusted_proxy_hops`, `oauth_rate_limits`, `gemini_non_rotating_refresh`).
- **`leptoskit_auth`**: Adds `Delegation::grant_id` and updates `Identify for Auth` so delegated OAuth tokens and machine clients derive isolated RPC caller keys instead of colliding on the nil session ID for rate limits and mutation idempotency receipts.
- **`leptoskit_rpc` & `leptoskit_rpc_macros`**: Adds `Via::Mcp`, exposes `Server::identify_caller`, `Server::dispatch_json`, and `Server::dispatch_json_with_identity` so non-HTTP frontends share full guard, rate-limit, transaction, and receipt semantics, and diagnoses misplaced `#[mcp::...]` attributes placed below `#[rpc::*]`.
- **`leptoskit_idp`**: Populates `Delegation::grant_id` from the token family, auto-registers `[mcp].path` as a protected resource in `Idp::from_config`, adds optional consent scope narrowing (`ConsentDecision::scopes` / `Idp::decide_with_scopes`), supports non-rotating refresh tokens solely for confidential Google Gemini clients (`oauth-redirect*.googleusercontent.com`) while rotating every public and CIMD client, validates SEP-837 `application_type`, allowlists built-in and configurable desktop redirect URI schemes (`cursor`, `vscode`, `vscode-insiders`, `windsurf`, plus `[auth.idp].redirect_schemes`), enforces a pre-auth 64 KiB body cap (`413`) and per-IP OAuth rate limits with `trusted_proxy_hops`, and adds `Idp::prune_unused_dynamic_clients` and `Idp::www_authenticate_challenge`.

- **`leptoskit mcp http` requires a bearer token.** `leptoskit mcp http` now answers only requests that carry the bearer token it generated on its first start, compared in constant time before any tool runs. The token is kept as a `0o600` file inside a `0o700` directory under your configuration directory, and the server prints its path and the token once when it is generated, so anything that can merely reach the port — another user on the machine, a sandboxed process, a network peer on a non-loopback `--address` — can no longer run the tools, including the LeptosKit Cloud tools, with your credentials. Put the token in your MCP client's configuration as a header: `"headers": { "Authorization": "Bearer <token>" }` on the `leptoskit` HTTP entry (or add `-H 'authorization: Bearer <token>'` to direct `curl` calls). Unauthenticated requests get `401`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1284](https://github.com/leptoskit/leptoskit/pull/1284)
- **wasm-opt optimizes native guests for speed.** Release builds of a native app now run `wasm-opt -O3` over the guest instead of `-Oz`, and stop binaryen from inlining a function into its only caller just for having one. The interpreter translates each function the first time it is called, so a large inlined body that the first frames never run still cost the first showing of a screen. On leptoskit's screen benchmark, the first showing of a screen costs 14% fewer host instructions and creating 1,000 cards 6% fewer, scrolling stays within 0.3%, and the module compresses no larger. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1153](https://github.com/leptoskit/leptoskit/pull/1153)

#### Believe only the addresses a provider can vouch for

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1199](https://github.com/leptoskit/leptoskit/pull/1199)

Each sign-in provider now has an `email_trust`, which says which of its email addresses join an account already confirmed, and can make a sign-up ask about another account that has the address:

- `"authoritative"`: only addresses the provider hosts itself and says it checked. Google vouches for Gmail addresses and Google Workspace accounts' (whose ID token carries `hd`), as [Google advises](https://developers.google.com/identity/gsi/web/guides/verify-google-id-token). Apple vouches for `icloud.com`, `me.com`, `mac.com`, and Hide My Email (`privaterelay.appleid.com`) addresses. Only Google and Apple have this, and `AuthBuilder::build` refuses it on any other provider.
- `"verified"`: any address the provider says it checked: the ID token's `email_verified`, the API's flag, or, for Microsoft, the `xms_edov` optional claim.
- `"never"`: none.

Set it with `[auth.providers.<id>] email_trust` or `Provider::email_trust(EmailTrust::…)`.

**This changes what an existing app believes.** Google and Apple now default to `"authoritative"`, and every other provider to `"never"`.

Before, every provider's flag was believed except Microsoft's, Facebook's, X's, Spotify's, Reddit's, Amazon's, Notion's, and TikTok's.

A provider that checked an address once, when the account was made, still says so after the mailbox has changed hands, and some let an administrator set any address, so believing them let someone claim an address before its owner signed up.

To keep the old behaviour for a provider, set `email_trust = "verified"` on it, for example for your company's own sign-in.

- An address the provider doesn't vouch for stays on the connected account. The person adds it with the emailed code from `add_email`. `IdentityInfo::email_confirmed` says whether a connected account's address is already one of the account's confirmed addresses, so an app can offer to add it.
- Addresses already on accounts stay where they are.
- `leptoskit auth doctor` says which addresses each provider vouches for. It warns when `email_trust = "verified"` is set on a provider that never says whether it checked an address.

- **Replace repository and CLI Python scripts with Bash.** Replaces all repository automation, CI helpers, test fixtures, and host-side infrastructure/release workers in `leptoskit_cli` with Bash scripts using standard Unix tools (`jq`, `curl`, `openssl`, `sqlite3`, `gzip`, `base64`). Managed and graph Linux host cloud-init templates now install `jq` and `curl` (and `openssl` for graph hosts) instead of `python3`. Generated Python RPC SDK templates and fixtures remain unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1445](https://github.com/leptoskit/leptoskit/pull/1445)

#### Say which browser each device is, and roughly where

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1202](https://github.com/leptoskit/leptoskit/pull/1202)

The list of signed-in devices now tells devices apart the way people do.

Each `Device` gains:

- `browser` and `browser_version`, such as "Edge" and "131.0.2903.86". Browsers built on Chrome, such as Edge, Opera, Samsung Internet, Vivaldi, and Electron apps, are named as themselves rather than as Chrome.
- `os`: iOS, iPadOS, Android, ChromeOS, Windows, macOS, or Linux.
- `kind`: a `DeviceKind` of `Desktop`, `Phone`, `Tablet`, `App` for a native app or extension that signed in with tokens, or `Unknown`.
- `ip_address`: where it was last used from.
- `place`: that address's city and country, when something says.

A session notes a new address, with its place, and a browser's new version at most once a minute, alongside its last use, and a token refresh notes them too.

A place the new address has no answer for clears the old one, so a city never names an address it wasn't seen at.

The "where you're signed in" screen from `leptoskit generate auth` names each one like "Chrome 131 on macOS" and shows where it was last used, such as "Lagos, NG · 203.0.113.9".

Where a request came from comes from the edge network in front of the server: `[auth] location_headers = "cloudflare"`, `"vercel"`, or `"cloudfront"` reads the city and country headers each one sets, and `AuthBuilder::locate(EdgeHeaders::…)` does the same in code.

Any other source, such as a GeoIP database, plugs in through the `Locate` trait or a closure.

Only the city and the country are kept.

The `auth` pack's `sessions` table gains the private `user_agent`, `ip_address`, `city`, and `country` columns, so apps generate a migration with `lk db migration create`.

Sessions from before it fill these in the next time they're used.

LeptosKit Cloud's migrations are included.

- **Keep saved traces in the order they were saved.** A trace saved in the same millisecond as the one before it now gets a later id, so `lk trace list` shows it first. Before, the two ids tied and the list fell back to their names, which put them in the wrong order on Windows, where the clock is coarse. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1439](https://github.com/leptoskit/leptoskit/pull/1439)
- **`wasmtime` is 51.0.1.** `wasmtime` moves from 51.0.0 to 51.0.1, and the 26 crates it ships and compiles with move with it (`cranelift-*`, `pulley-*`, `winch-codegen` and the `wasmtime-*` crates). Wasmtime's runtime runs a native app's guest when the app was compiled ahead of time, and the `leptoskit` CLI's build tools use its compiler. 51.0.0 has 13 published security advisories, ranging from a guest crashing its host to a guest using far more time than its fuel allows, and 51.0.1 fixes each of them. The patch release changes Wasmtime's internals, not the features leptoskit enables, so nothing in leptoskit's own API changed. Whether any of the advisories was reachable through the way leptoskit uses Wasmtime was not assessed; the update is made because the CLI ships it to users. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1353](https://github.com/leptoskit/leptoskit/pull/1353)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### The admin reads your notifications service

_Owner:_ Ifiok Jr. · _Introduced in:_ [38de332](https://github.com/leptoskit/leptoskit/commit/38de3321ec0e87eac83e8446a55a319f7b7978c0)

The admin has a **Messaging** area, in the rail and in the phone's tab bar, with a **Notifications** page.

Connect it with `lk admin serve --notifications-url <address>` and `LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN` (or `LEPTOSKIT_SERVICE_NOTIFICATIONS_URL`), or with `.notifications(NotificationsService::new(url, token))` on the builder.

The admin's server calls the service as the app, as your site's server does, and the token never reaches a page.

Once connected, the page shows four figures read from the service: the people a send to everyone reaches, the people with a live device on APNs, FCM and Web Push, the sends of the last seven days, and how much of the last 30 days' inbox rows were read.

Before it's connected it names the variables to set, and when the service doesn't answer it says so instead of guessing.

`.notification_roles(NotificationRoles::default())` sets who may read, compose, send, and broadcast.

By default the admin roles may read, compose and send, and sending to everyone or to more than 10,000 people also needs `notifications.broadcast`, a role your site gives nobody until you decide who should have it.

`Admin::may` and `NotificationRoles::needed_to_send` answer those questions for the screens that send.

`leptoskit_admin_pages` gains `Page::Notifications`, `Section::Notifications` and the `model::notifications` types the page is drawn from.

#### The admin is its own `leptoskit-admin` binary

_Owner:_ Ifiok Jr. · _Introduced in:_ [f27ae38](https://github.com/leptoskit/leptoskit/commit/f27ae387d95da689ab715abb6e63edbac1dad9d7)

`lk` no longer carries the admin, or the analytics service it reads, so it builds faster for everyone who doesn't run one.

Install the admin on the machine that does, at the version of your `lk`:

```sh
cargo install leptoskit_admin --version <lk --version> --locked
```

`lk admin` runs `leptoskit-admin` with the same arguments and points its deployment worker at that `lk`, so `lk admin serve …` works as before once it's installed.

Until then, `lk admin` prints the install command.

Run `leptoskit-admin serve` directly with `--lk <path>` or `LEPTOSKIT_CLI`, or let it find `lk` on the `PATH`.

#### The admin's pages start moving to Rust in the browser

_Owner:_ Ifiok Jr. · _Introduced in:_ [7af0a28](https://github.com/leptoskit/leptoskit/commit/7af0a28a094034a9ef5649ac6fee38e6c4eecf93) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The admin's pages now live in a new crate, `leptoskit_admin_pages`, which builds for the server and for Wasm.

`leptoskit_admin` renders a page there from a small model, and the browser hydrates the same component tree, so the page's behaviour is Rust instead of the hand-written `admin.mjs`.

The Glossary is the first page to move.

Its theme switch, account menu, search, ⌘K (Ctrl+K elsewhere) to find a screen, and Shift+W for Workings mode all run in Wasm.

Every other page still uses `admin.mjs` for now.

Build the client with `leptoskit build --release --platform web` in `crates/leptoskit_admin_pages`, and give the admin its output directory with the new `AdminBuilder::client_dir`, or `lk admin serve --client-dir` (also read from `LEPTOSKIT_ADMIN_CLIENT_DIR`).

The admin serves it from `/_leptoskit/admin/pkg/`.

Without it, moved pages render but don't respond to presses.

`Environment` now comes from `leptoskit_admin_pages` and is re-exported as before.

Parsing one fails with `UnknownEnvironment` instead of `AdminError::Config`.

#### Android alarms that run app code

_Owner:_ Ifiok Jr. · _Introduced in:_ [24d6fbc](https://github.com/leptoskit/leptoskit/commit/24d6fbcae5293e9d397cd1d06938ce3ced7f6b54) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_plugin_android_alarm_manager` ports Flutter's `android_alarm_manager_plus`.

Guests schedule one-shot and repeating Android `AlarmManager` alarms by integer ID, with exact, wakeup, allow-while-idle, alarm-clock and reschedule-on-reboot options, check and request the Android 12+ exact-alarm permission (or fall back to inexact timing), cancel and list alarms, and receive fired alarms through a bounded on-device queue that survives process death: `next()` waits for one, `drain()` takes the ones that fired while the app wasn't running.

An alarm marked `headless` starts the app's guest without a window when no guest is running, so `handle_launch` can run app code for it within an eight-second budget. iOS, macOS, Windows, Linux, HarmonyOS and the browser return `Unavailable`.

The plugin declares its alarm and boot receivers with the `android-receivers` runtime metadata, which the host-project docs now describe.

The Android host gains `NativeHeadlessGuest`, which runs the bundled guest with no window for a receiver or job and discards what it draws.

- **Opt-in FCM for generated Android apps.** `[native.android] push = true` writes the Firebase messaging dependency into `.leptoskit/android/plugin-dependencies.txt`, writes `.leptoskit/android/gradle-plugins.txt` (the Google services plugin id, applied by the app's Gradle script), generates `LeptosKitMessagingService.kt` — whose `onNewToken` lands FCM registration-token refreshes in the notifications plugin's broker — and declares that service in the manifest. With push off, none of it is written and stale copies are removed, so existing apps generate byte-for-byte as before. Generation with push on stops before any write when the `notifications` plugin is not selected, when the app author's `google-services.json` is missing, or when the app's `build.gradle.kts` doesn't read the generated plugins file, naming the file and the lines to add. New scaffolds apply the generated plugins list and put the Google services plugin on the classpath, and the Android snapshots cover the whole opt-in and opt-out. _Owner:_ Ifiok Jr. · _Introduced in:_ [b782f13](https://github.com/leptoskit/leptoskit/commit/b782f1372a8b11ae1338a003c937282609188021) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### The APM infra plugin is now `[infra.plugins.apm]`

_Owner:_ Ifiok Jr. · _Introduced in:_ [a2c1046](https://github.com/leptoskit/leptoskit/commit/a2c1046eefd13e501c0f9b8b0b0f6b8290ffb285)

Route metrics and product analytics shared the name "analytics".

The infra plugin that turns on route metrics, its settings and its command now say `apm`, so "analytics" means product analytics only:

| Before                       | Now                    |
| ---------------------------- | ---------------------- |
| `[infra.plugins.analytics]`  | `[infra.plugins.apm]`  |
| plugin `leptoskit.analytics` | plugin `leptoskit.apm` |
| `LEPTOSKIT_ANALYTICS_*`      | `LEPTOSKIT_APM_*`      |
| `lk infra analytics`         | `lk infra apm`         |

Rename the table in `leptoskit.toml`, and rename `LEPTOSKIT_ANALYTICS_READ_KEY` and `LEPTOSKIT_ANALYTICS_WRITE_KEY` wherever you keep them, such as your CI secrets.

The old names keep working until the next release, and each one prints a warning naming the new one.

Setting both tables is an error.

Until then, generated deployments also give the app the old variable names, so an app still on the previous `leptoskit_apm` keeps reporting.

The generated CI workflow reads each key from its new secret name, or else its old one.

`leptoskit_config::infra::InfraAnalytics` is now `InfraApm`.

The old name is a deprecated alias.

Read the plugin with `InfraPlugins::apm()`, which takes either table.

- **`lk admin serve --analytics-url`.** `lk admin serve` connects the admin's Analytics area to your site's analytics service. It takes the address from `--analytics-url`, or from `LEPTOSKIT_SERVICE_ANALYTICS_URL` when the flag isn't given, and the token from `LEPTOSKIT_SERVICE_ANALYTICS_TOKEN`. If an address is given but the token is missing, it stops and says which variable to set. With neither, the Analytics pages explain how to connect. _Owner:_ Ifiok Jr. · _Introduced in:_ [60e11ae](https://github.com/leptoskit/leptoskit/commit/60e11ae75fdffff7d6da8bc30d4369aced2e9d41) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **`lk admin serve`.** `lk admin serve --project <repo> --url <admin origin> --main-site <site origin> --client-id <id>` runs the admin for the repositories you name, with the deployment service and its worker inside it. It reads the client secret your site issued from `LEPTOSKIT_ADMIN_CLIENT_SECRET`, its session keys from `LEPTOSKIT_ADMIN_KEYS`, and the deployment service's owner credential from `LEPTOSKIT_CONTROL_KEY`. `--role` changes which role gets in, and `--environment` labels a staging admin. _Owner:_ Ifiok Jr. · _Introduced in:_ [c3f0a63](https://github.com/leptoskit/leptoskit/commit/c3f0a63a4bb79a192f4abb5aabdb45dcfe308222) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **`leptoskit debug` prints a running app's element tree, runtime errors, and render commits from the devtools hub, and `leptoskit debug open` prints the hub address for the inspector.** `leptoskit mcp` adds `runtime_errors`, `performance`, and `read_logs`, so an agent can see the tree, the errors, the logs, and the commits of an app that `leptoskit dev` is running, and can still capture a screenshot where the platform allows it. `leptoskit device install` installs an Android package, an iOS app, or checks a desktop path. `leptoskit device open` launches it. `leptoskit device sanity` does both and then injects tap, long press, pan, and pinch on the targets that can produce them: every gesture on Android and on an iOS simulator or device, tap and long press and pan on macOS, Windows, and Linux. Linux pinches through `--driver`. A mouse session cannot pinch, and the reply says so. _Owner:_ Ifiok Jr. · _Introduced in:_ [d161fdf](https://github.com/leptoskit/leptoskit/commit/d161fdf435c8f5e64cfb09f2ff53feec5619c921) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `lk cloud` account commands: device login, private rotating credentials, organizations and members, projects and environments, scoped API tokens, and project linking.** Every command supports JSON output. Deployment commands keep their existing behavior. _Owner:_ Ifiok Jr. · _Introduced in:_ [5e39638](https://github.com/leptoskit/leptoskit/commit/5e396387225c6d0f53e7762277214b6e54998208) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **`lk cloud` manages an environment's variables, secrets, domains, deployments, rollback and database, publishes to stores from the cloud with `lk cloud publish`, and shows usage.** A CI token from `LEPTOSKIT_CLOUD_TOKEN` now goes only to the hosted cloud or to an origin named by `--url` or `LEPTOSKIT_CLOUD_URL`. _Owner:_ Ifiok Jr. · _Introduced in:_ [b89a935](https://github.com/leptoskit/leptoskit/commit/b89a935c46194ab9626490fc8a7e09f11d7a63fc) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Add cloud launch/deploy, storage config, and MCP tools

_Owner:_ Ifiok Jr. · _Introduced in:_ [94859ef](https://github.com/leptoskit/leptoskit/commit/94859efebd25f1bfb3f1c055c3172de4c309cad9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Adds `[cloud.storage.buckets.<name>]` configuration (`public`, `max_size_gb`) and updates the published `leptoskit.toml` JSON schemas.
- Adds `lk cloud launch`, `lk cloud deploy`, `lk cloud status`, `lk cloud logs [--follow]`, `lk cloud estimate`, and `lk cloud open`, wires `lk deploy` to dispatch to LeptosKit Cloud whenever `[cloud].project` is set, and adds Cargo-style external subcommand dispatch (`lk cloud <name>` → `leptoskit-cloud-<name>` on `PATH`, enabling `lk cloud platform`, `lk cloud worker`, and `lk cloud control`).
- Adds `--web-only` and `--cloud` flags to `lk new` and `lk generate app`, allows `--frontends` to combine with `--db`, `--auth`, `--web-only`, and `--cloud`, and falls back with a clear warning instead of hard-failing `lk dev` when `monosecret` is not installed.
- Exposes six cloud and database tools on `lk mcp` (`cloud_estimate`, `cloud_deploy`, `cloud_status`, `cloud_logs`, `cloud_secrets_list`, `db_check`) without ever returning secret values.

#### Invite-only launch mode and control-plane scaling controls

_Owner:_ Ifiok Jr. · _Introduced in:_ [9885c2a](https://github.com/leptoskit/leptoskit/commit/9885c2ad26b99a71175efffd1779f43e6332638d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- **Invite-only launch mode (`LEPTOSKIT_CLOUD_INVITE_ONLY=true`)**: adds `cloud_invites` and `cloud_grants` tables (SQLite and Postgres migrations), operator RPCs (`issue_cloud_invite`, `cloud_invites`, `revoke_cloud_invite`), person redemption (`redeem_cloud_invite`), and `lk cloud invite redeem <code>` with redacted error handling. When enabled, uninvited accounts see `admitted: false` from `whoami`, receive `403 invite_required` on other operations until they redeem an invite code (`lki_<8hex>_<32hex>`) or accept an organisation invitation, and operators remain unconditionally admitted.
- **High-concurrency control-plane scaling**: shards the in-memory `Throttle` across 64 hash-partitioned buckets, exposes `LEPTOSKIT_CLOUD_DB_MAX_CONNECTIONS` (default 32 on Postgres, 1..=512), `LEPTOSKIT_CLOUD_RATE_LIMIT_*` overrides, and `LEPTOSKIT_CLOUD_SWEEP_BATCH` / `LEPTOSKIT_CLOUD_SWEEP_INTERVAL_SECONDS` settings.
- **Worker hot-path optimizations**: replaces the 3N+1 query loop in `cluster_environments` with chunked batched lookups (skipping `removing` placements) and backwards-compatible keyset pagination (`after`, `limit`), and adds a fast path in `report_status` that skips vault decryption on clean heartbeats with no logs or failure diagnostics while preserving authorization and full secret redaction whenever diagnostic text is present.

#### Add env wake, cloud MCP tools, docs, and staging smoke

_Owner:_ Ifiok Jr. · _Introduced in:_ [745a2a5](https://github.com/leptoskit/leptoskit/commit/745a2a5063ac04bfeab1b741149ef329926f1768)

Adds `lk cloud env wake`, seven new AI-agent cloud MCP tools, updated public cloud docs and agent skill, and an end-to-end PostgreSQL 16 staging smoke harness.

- **CLI `env wake` (`leptoskit_cli`):** adds `lk cloud env wake [name]` (defaulting to `-e / --environment` or `production`) backed by `Client::wake_environment`, returning structured `WakeResult` JSON or sanitized human-readable output.
- **Cloud MCP tools (`leptoskit_cli`):** adds `cloud_invite_redeem`, `cloud_env_wake`, `cloud_billing_status`, `cloud_billing_solana_prepare`, `cloud_billing_solana_verify`, `cloud_billing_solana_cancel_prepare`, and `cloud_billing_solana_resume_prepare` (13 cloud/DB MCP tools total) while strictly disallowing `url`, `rpc_url`, private keys, keypair file paths, and direct transaction signing over MCP.
- **Public docs & agent skill:** updates `.templates/cloud.t.md`, `docs/src/guide/41-leptoskit-cloud.md`, `skills/leptoskit/SKILL.md`, and `docs/agents/cloud.md` with invite-only clouds, Stripe & Solana Subscriptions billing, dedicated Postgres tiers/backups/hibernation, all 13 MCP cloud tools, and synced `mdt` template blocks.
- **Staging smoke harness (`leptoskit_cloud`):** adds `tests/staging_smoke.rs` exercising invite-only admission, managed Postgres deploy + batched DB/egress/compute/storage metering, idle hibernation + `wake_environment`, and Solana Subscriptions + metered overages + idempotent collection against real PostgreSQL 16, plus an opt-in live Solana devnet staging test.

- **Show hosted notifications with `lk cloud notifications`.** `lk cloud notifications` shows whether the cloud's shared notifications service serves an environment, which push providers are set up, and the project's pushes this month. A failure shows the service's own reason, and a credential rotation says to deploy. The cloud guide has a section on hosted notifications. _Owner:_ Ifiok Jr. · _Introduced in:_ [d4f1c23](https://github.com/leptoskit/leptoskit/commit/d4f1c236b3130b7c7a9266215fc44b66fdc4054a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### A free plan's hosted pushes stop at its monthly allowance

_Owner:_ Ifiok Jr. · _Introduced in:_ [3d2887b](https://github.com/leptoskit/leptoskit/commit/3d2887b72737ef9972a8374a5a6d79b24500ff5a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

When an organisation on a plan that costs nothing has used its plan's `notification_pushes` allowance for the month, LeptosKit Cloud stops its hosted notifications from sending pushes until the next month or until it moves to a paid plan.

The inbox, live updates and every other operation keep working, and `lk cloud notifications` says `Pushes are paused`.

The pushes a service sends before it hears are free up to the allowance again, so they don't reach the free plan's spend cap and stop deploys; past twice the allowance they are priced and reach it, as before.

A free plan that lists no `notification_pushes` allowance is billed as before.

The price itself is the operator's catalogue: for example 10,000 pushes a month on every plan, then 10 cents per 1,000 on paid plans.

The control plane's `notification_tenants` answer gains `paused`, the cluster's tenants whose pushes are stopped, and the `notifications` summary gains `pushes_paused`; both default to empty and `false`.

The hub stops and starts each tenant's pushes on its answer without reopening it.

`leptoskit_notifications` gains `service::push::Paused`, a switch on `service::push::Push` that a server's runner can flip while it runs.

While it is on, each push is skipped with the new delivery reason `paused`, and `send_test` is refused with a `400`.

Code that builds `Push` by hand adds `paused: Paused::default()`.

#### Add Solana pull collector, overages, and operator CLI

_Owner:_ Ifiok Jr. · _Introduced in:_ [ca36a24](https://github.com/leptoskit/leptoskit/commit/ca36a241c436f7997e41b25d4a3ce1774ccd5066)

Adds an operator-driven Solana recurring pull collector, opt-in Solana metered overages, operator invite CLI commands, and a live Solana devnet verification test.

Set `LEPTOSKIT_CLOUD_SOLANA_COLLECTION_RATE` to a JSON object containing the catalogue `currency`, the exact `mint`, and a positive integer `atomic_per_minor` before collecting.

The collector skips new charges without a matching rate.

It converts the catalogue monthly base and eligible metered usage, then applies the on-chain limits.

Each collection reserves the signed transaction and its conversion terms before broadcast.

If the CLI disconnects, the next run checks that signature against the configured cluster before it can collect again.

Replaying a settled signature returns the original ledger timestamp.

- **Operator collection RPCs (`leptoskit_cloud`):** adds operator-only `solana_collectible_subscriptions` and idempotent `record_solana_collection` RPC operations (`access::OPERATIONS`, `operator`, `server::operator`, `server::solana_payments`) so operators inspect due recurring pulls and pending metered overages without placing a puller private key on the control plane, then record confirmed `TransferSubscription` signatures with `meter_exports`, audit trail, and immediate on-chain resync.
- **Solana metered overages (`leptoskit_cloud`):** adds opt-in `SolanaPaymentsConfig::allow_overages` (`LEPTOSKIT_CLOUD_SOLANA_OVERAGES=true`, default `false`). When enabled on paid Solana organisations, lifts the `cap_above_plan` spend-cap clamp, tracks collected overage minor units in `meter_exports`, surfaces uncollected overages in `solana_collectible_subscriptions`, and preserves strict spend-cap auto-sleep enforcement.
- **Operator CLI (`leptoskit_cli`):** adds `lk cloud operator solana collect --keypair <path> [--rpc <url>] [--org <slug>] [--dry-run] [--json]` (verifying puller authorization in `Plan.data.pullers`, clamping pull amounts safely to on-chain period allowance, delegated token allowance, balance, and org spend cap, signing locally, broadcasting, and recording) and `lk cloud operator invite {issue,list,revoke}`.
- **Live devnet test (`leptoskit_cloud`):** adds opt-in `tests/solana_devnet.rs` verifying `De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44` on `https://api.devnet.solana.com` via `HttpSolanaRpc`.

#### Add Solana Subscriptions billing to LeptosKit Cloud

_Owner:_ Ifiok Jr. · _Introduced in:_ [4adad76](https://github.com/leptoskit/leptoskit/commit/4adad7680c67671e0909188377e8d7008804d46b)

Adds dual-provider Stripe and on-chain Solana Subscriptions billing (`pina-rs/solana_kit` SPL Token / Token-2022 recurring delegation) so humans and autonomous AI agents holding a `billing`-scoped API token can self-fund paid cloud plans without a browser or Stripe checkout.

- **Wire protocol & RPC verifier (`leptoskit_cloud`):** adds wasm-safe `solana` PDA derivation, binary account/instruction codecs, schedule math, legacy transaction compilation, and server-side JSON-RPC verification (`solana_subscription_prepare`, `solana_subscription_verify`, `solana_subscription_cancel_prepare`, `solana_subscription_resume_prepare`), backed by additive `billing_accounts` SQLite and Postgres migrations, the `manage_crypto_billing` permission, mutual exclusion with active Stripe subscriptions, and batched sweeper sync with automatic downgrade suspension and upgrade auto-resume.
- **Control-plane config & console (`leptoskit_cloud_app`):** adds `LEPTOSKIT_CLOUD_SOLANA_*` environment validation with secret redaction and updates `/<org>/settings/billing` to display active Solana Subscriptions and CLI commands without showing the Stripe portal.
- **Autonomous CLI (`leptoskit_cli`):** adds `lk cloud billing status` and `lk cloud billing solana {prepare,verify,cancel,resume}` with `--json` and optional `--keypair <path> --submit` local Ed25519 signing and JSON-RPC broadcast.

#### Host the deployment service without `lk`'s library

_Owner:_ Ifiok Jr. · _Introduced in:_ [69fa363](https://github.com/leptoskit/leptoskit/commit/69fa3630f7e712bf92d0bfb4dbbe876ed087a80a)

`leptoskit_deploy_console` has a new `host` feature with what `lk console serve` uses to host the service: `host::CommandRunner`, the worker that carries out each operation by running `lk` in the repository, plus `host::data_directory`, `host::directory_lock` and `host::open_service`.

An app that embeds the service, and the admin's own binary, no longer need `leptoskit_cli` as a library to run the same worker:

```toml
leptoskit_deploy_console = { version = "0.4", features = ["host"] }
```

`leptoskit_cli::console::CommandRunner` still re-exports it.

The `leptoskit_cli::console::runner` module is gone; use the re-export or the new path.

- **`leptoskit dev` serves phone guests on the local network and prints a QR code for them.** The LeptosKit app scans that code, or takes the address, and runs the unsigned debug guest. Only a local `http` or `https` address is accepted. _Owner:_ Ifiok Jr. · _Introduced in:_ [a7b4d40](https://github.com/leptoskit/leptoskit/commit/a7b4d400154fef9c3dcc13e434766a66240c90b2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Add extension browser detection and full side panel API

_Owner:_ Ifiok Jr. · _Introduced in:_ [c4aa7df](https://github.com/leptoskit/leptoskit/commit/c4aa7df45dd07fbead27b9b05bba1d67ecfacd7f) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- `leptoskit_extension::browser` adds runtime browser detection (`ExtensionBrowser` covering Chrome, Edge, Brave, Opera, Arc, Vivaldi, Firefox, and Safari; `BrowserFamily`; `BrowserInfo`; `BrowserSwitch`; and `with_browser` test scoping).
- `leptoskit_extension::side_panel` adds full Chromium `chrome.sidePanel` and Firefox `browser.sidebarAction` support: `open_target`, `open_for_tab`, `close`, `toggle`, `is_open`, `set_options` / `get_options`, `set_behavior` / `get_behavior`, `get_layout`, `set_title` / `get_title`, and `capabilities`.
- Adds `leptoskit_extension::windows`, `leptoskit_extension::offscreen`, `leptoskit_extension::omnibox`, and `leptoskit_extension::native_messaging`.
- Adds `[extension].optional_permissions` and `[extension.side_panel]` `title` / `open_at_install` options to `leptoskit_config` and generated MV3 manifests.

- **New database and sign-in apps start with a real notes screen.** A `leptoskit new --db sqlite`, `--db postgres`, or `--auth` project now opens on a notes screen instead of the counter. It uses the shared typed `Notes` and `AddNote` operations the scaffold already publishes: loading, empty, failed, and loaded states, body validation before the mutation, save feedback, and a Refresh button. The browser follows the live socket; native apps use the HTTP plugin and Refresh because their generated hosts don't grant the WebSocket plugin, and the Linux, Windows, and terminal hosts say plainly that they can't reach the server. With `--auth`, the screen is rebuilt per account and the previous account's cached notes are dropped first, so signing out or signing in as someone else never shows the previous person's list. `--db` now also grants the native HTTP plugin and configures its origin. Projects without a database keep the counter. _Owner:_ Ifiok Jr. · _Introduced in:_ [1bd0618](https://github.com/leptoskit/leptoskit/commit/1bd0618c284e4dff885524d3d6a23db9cfc668f8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Opt-in APNs for generated iOS apps.** `[native.ios] aps-environment = "development"` (or `"production"`) writes the `aps-environment` entitlement — Apple's exact string, not a boolean — into `.leptoskit/ios/App.entitlements`, and the generated app delegate forwards `didRegisterForRemoteNotificationsWithDeviceToken` and `didFailToRegisterForRemoteNotificationsWithError` to the notifications plugin's broker. It must match the app's provisioning profile and the notifications service's `LEPTOSKIT_NOTIFICATIONS_APNS_ENVIRONMENT`. Apps without the setting generate exactly as before, with no push entitlement, so local-only notifications users stay local-only; no provisioning or certificate access happens in the build. The configuration schema carries the new key. _Owner:_ Ifiok Jr. · _Introduced in:_ [b782f13](https://github.com/leptoskit/leptoskit/commit/b782f1372a8b11ae1338a003c937282609188021) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Opt-in APNs for generated macOS apps.** `[native.macos] aps-environment = "development"` (or `"production"`) writes the `com.apple.developer.aps-environment` entitlement — Apple's macOS key, its exact string — into `.leptoskit/macos/App.entitlements`; the local build's ad-hoc signature and a `leptoskit publish macos` distribution both sign the app with it, and the generated macOS app delegate forwards `didRegisterForRemoteNotificationsWithDeviceToken` and `didFailToRegisterForRemoteNotificationsWithError` to the notifications plugin's broker. It must match the notifications service's `LEPTOSKIT_NOTIFICATIONS_APNS_ENVIRONMENT`. Apps without the setting generate exactly as before, with no push entitlement, so local-only notifications users stay local-only. _Owner:_ Ifiok Jr. · _Introduced in:_ [b782f13](https://github.com/leptoskit/leptoskit/commit/b782f1372a8b11ae1338a003c937282609188021) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Meta Horizon platform extension and MHCP packager

_Owner:_ Ifiok Jr. · _Introduced in:_ [79d602f](https://github.com/leptoskit/leptoskit/commit/79d602ffab7e56bd032ca83be7a1fae42d704d98) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Add the experimental `leptoskit_platform_horizon` platform extension (`horizon`), registered under `leptoskit native platform` alongside `harmonyos` and `oculus`.

- **`leptoskit native platform scaffold horizon`** generates `hosts/horizon/` with Meta Horizon Worlds Desktop Editor TypeScript Custom UI host scripts (`scripts/scene.ts`, `scripts/LeptosKitHost.ts`, `scripts/scene_test.ts`) implementing leptoskit `version: 1` render transactions over `horizon/ui`, plus Meta Horizon Creator Program (MHCP) offline web submission templates (`mhcp/index.html`, `mhcp/BUILD_LOG.md`).
- **`leptoskit native platform package horizon`** builds and validates a deterministic offline HTML5/WebGL/Wasm `.zip` archive for MHCP hackathon submissions: rewrites root-relative asset references in `index.html` to `./...`, omits `.br`/`.gz` server sidecars, rejects external CDN/network URLs and missing relative assets, and enforces the configurable `--max-mb` size cap (default 35 MiB).

#### Meta Horizon Store publishing for Meta Quest

_Owner:_ Ifiok Jr. · _Introduced in:_ [f9e7c49](https://github.com/leptoskit/leptoskit/commit/f9e7c495e9fb4ef73cd8458d03b103a37083ff31) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Add `[publish.quest]` configuration and `leptoskit publish quest` to build a release-signed Meta Quest APK and upload it to Meta Horizon Store release channels (`alpha`, `beta`, `rc`, `store`, or subchannels) through Meta's `ovr-platform-util upload-quest-build`.

- Configures `app_id`, `channel`, `age_group` (`teens_and_adults`, `mixed_ages`, `children`), `draft`, and optional `obb`, `assets_dir`, and `debug_symbols_dir` in `[publish.quest]` with updated JSON schemas.
- Accepts `LEPTOSKIT_PUBLISH_QUEST_APP_SECRET` (preferred) or `LEPTOSKIT_PUBLISH_QUEST_TOKEN`, supports `LEPTOSKIT_OVR_PLATFORM_UTIL` overrides, redacts secrets from tool errors, and rejects x86-only ABIs before compiling.
- Defaults to `--draft` uploads until `--submit` is passed with an `age_group`, prints the remaining Meta Horizon Developer Dashboard steps (listing copy/art, Data Use Checkup, content rating, and VRC/Content review submission), and wires `quest` into the generated GitHub Actions `release.yml` workflow.

- **Multiple frontend applications in one workspace.** `leptoskit new --frontends landing,app,admin` scaffolds a `leptoskit.workspace.toml` with separate apps under `apps/` (landing and admin web-only; `app` keeps native hosts). Workspace applications may declare an optional `kind` (`landing`, `product`, `admin`, `server`) for tooling. Docs cover the multi-frontend layout; shared auth across frontends remains out of scope. _Owner:_ Ifiok Jr. · _Introduced in:_ [6fed659](https://github.com/leptoskit/leptoskit/commit/6fed65923cda6adbd7f8ac645ff2555ff34fb819) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Versioned native capability contracts

_Owner:_ Ifiok Jr. · _Introduced in:_ [442b38b](https://github.com/leptoskit/leptoskit/commit/442b38b81352231ebb9810f646247bd548ed353c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Native builds now resolve a typed host capability descriptor from the destination flavour, the plugin registrations they actually generated, and the non-secret plugin options.

`native bundle` writes `capabilities.json` beside the bundle with a stable SHA-256 digest, and the mobile host embeds the same descriptor in `codepush.json`.

`[native]` gains `required-plugins`, `optional-plugins`, `required-capabilities`, and `optional-capabilities`.

A required plugin or capability the selected host cannot run fails the build before packaging, regardless of `missing-plugins`; an optional omission warns with the platform and reason.

Existing `plugins` and `missing-plugins` keep their behavior when no requirement lists are set, and a capability declaration never grants access.

Signed releases carry versioned required/optional requirements in `runtime.json`.

The installed host checks them against its own descriptor before staging or activating an update; unsupported, unknown, or experimental-without-opt-in requirements are refused.

Releases built before this format still pass the legacy ABI, shell, and plugin checks and are reported as legacy, never as verified-compatible.

Unknown contract versions and conflicting or duplicate entries are rejected.

Guest requirements bind the bridge protocol as well as the rendering ABI.

Explicitly optional plugins no longer enter the legacy required-plugin list.

Watch preparation checks requirements before writing its stubs and emits a descriptor; standalone bundles place host evidence beside the output directory.

Updates whose older-style plugin grants have no available implementation report `incomplete` while preserving the existing missing-plugin fallback.

Explicit required entries still reject unavailable plugins; explicit optional entries may be omitted.

A versioned host descriptor must agree with its own grant list before it can check a release.

Generated iOS and Android update controls show whether host requirements were checked, plugin availability remains incomplete, or only legacy checks ran.

A missing report from an older runtime is shown as unreported.

None of these states claims that the updated app passed device tests.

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

`font-[var(--hand)]` now draws the family on the web, iOS, Android, and macOS, and every text inside the element inherits it.

Faces are matched by weight and style as `@font-face` rules are, a variable face draws the weight asked for on its `wght` axis, and layout measures each label in the face that draws it.

- The build checks every declared file and stops with an error naming the `[theme.fonts]` entry and the path it looked at when a file is missing or isn't a TrueType or OpenType font.
- Native builds write `fonts.json` beside the app bundle; the generated iOS, Android, and macOS hosts register the files before their first layout. The web build writes and links `leptoskit-fonts.css`.
- `leptoskit_native::fonts` holds the manifest, the face selection, and `install` for hosts written in Rust; `NativeProps::font_family` and `TextStyle::{italic, face}` carry the choice to measurement and drawing. `font-sans`, `font-serif`, and `font-mono` now return to the system font on native platforms.
- The AppKit and UIKit backends draw and measure declared faces once installed. The host text measurer's C ABI gains the face to measure in, and `lk_fonts_install` and `lk_fonts_select` let Swift and Kotlin hosts install the manifest and choose faces exactly as layout does.
- Windows, Linux, HarmonyOS, watchOS, the terminal, and the Rust `leptoskit_android` backend still draw the system font.

#### Push-enabled hosts now work the way the notifications guide describes.

_Owner:_ Ifiok Jr. · _Introduced in:_ [7f60843](https://github.com/leptoskit/leptoskit/commit/7f60843eba43202f72117226374f71d7b4f6528d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

**Android.** The scaffold's Gradle script applies Google's services plugin by id (`apply(plugin = plugin)`); the earlier `apply(plugin)` asked Gradle for a script file of that name and failed every push-enabled build.

An app scaffolded with the earlier line gets a generation error that names the one-word change.

The generated messaging service is declared with the `com.google.firebase.MESSAGING_EVENT` intent filter, so Firebase delivers token refreshes to it instead of to its own default service.

The manifest names a default notification channel, `leptoskit.notifications.default`, which the notifications plugin creates at startup, and the notification icon when `[app.icons] notification` generated one.

Release builds get R8 keep rules for the Firebase names the plugin looks up by reflection, the plugin finds the task's listener methods on the public `Task` type, and Firebase without configuration answers `firebase-not-configured` even when its exception arrives wrapped by the reflective call.

**Android channels.** The FCM transport sends `android.channel_id` under the `leptoskit.notifications.` prefix the plugin creates channels with, so a send that names `inbox` reaches the channel the app configured as `inbox`.

An id that already carries the prefix is sent unchanged.

**iOS and macOS.** The permission request asks for alerts, badges, and sounds, so a push's `aps.badge` and `aps.sound` take effect where the person allows them; it asked for alerts only.

**macOS.** A push-enabled Mac app (`[native.macos] aps-environment`) now needs `[native.macos] provisioning-profile`, a new setting naming the profile to embed: Apple's push entitlement is restricted, and macOS refuses to launch an app that claims it without a matching embedded profile.

Generation stops without the profile.

`leptoskit build --platform macos` embeds it at `Contents/embedded.provisionprofile` and signs with the identity in `LEPTOSKIT_MACOS_IDENTITY`, refusing to ad-hoc sign; `--release --unsigned` builds without the push entitlement.

`leptoskit publish macos` embeds the profile before signing with the Developer ID identity.

This follows Apple's signing rules and has not been run against a real Apple developer account.

Apps without `aps-environment` generate and sign exactly as before.

**Web.** The receiver worker claims the pages already open when it activates, so a click can route the tab a person enrolled from, and a click on an action button adds the button's id to the opened address as `lka`.

The guide's samples no longer stop on iOS and macOS at `configure_channel` or enroll after a refused permission, and it now covers Web Push on iPhone and iPad needing a Home Screen install, combining the receiver with an app's own service worker, which `aps-environment` value an iOS build wants, and the entitlement a time-sensitive push needs.

#### Taps, foreground pushes, and data messages reach app code

_Owner:_ Ifiok Jr. · _Introduced in:_ [b1d0c8b](https://github.com/leptoskit/leptoskit/commit/b1d0c8b741c4bd284362b53d998bd3c0b7b707cc) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A push used to end at the banner: nothing told the app which notification was tapped, a push that arrived while an iOS or macOS app was open showed nothing, an Android app in the foreground dropped it, and a silent data message ran no app code.

One receiver now answers all of it on iOS, macOS, Android, and the web.

`leptoskit_notifications` gains the `receive` module, built with the `native` or `browser` feature.

`Received` is `Opened` (a tap: the notification's id, the send's `link`, the pressed action's id, the send's `data`, a local notification's id, and `launched` for the tap that started the app), `Shown` (a notification arrived while the app was open), or `Data` (a silent data message with its `data` and `badge`).

`Opened::route(inbox_route)` answers where the tap should go.

`native::Receiver` and `browser::Receiver` both have `new`, `next`, and `pending`, and answer the launching tap first.

Where nothing can be received they answer `ReceiveError::Unavailable`.

`leptoskit_plugin_notifications` gains method `RECEIVED` (10) on iOS, macOS, and Android, with `ReceivedItem`, `ReceivedKind`, `encode_received_wait`, `decode_received_wait`, and `guest::Notifications::received`.

The host keeps the sixteen most recent items and hands each over once.

On iOS and macOS a notification-centre delegate shows a notification while the app is open and records taps; on Android the plugin posts a push that Firebase hands to a foreground app, reads a tap from the activity's intent, and a local `show()` now opens the app when tapped.

`leptoskit_cli` generates the host side: new iOS and macOS apps install the delegate before launch finishes and forward `didReceiveRemoteNotification`, an iOS app with `aps-environment` set declares the `remote-notification` background mode, and the generated Android messaging service forwards `onMessageReceived`.

**What changes for an existing app:**

- `hosts/ios/App.swift` and `hosts/macos/App.swift` are written once and are the app's own, so an app generated earlier must add the delegate lines the guide lists. Without them it behaves as before. Android apps need no change.
- A push that arrives while an iOS, macOS, or Android app is open now shows a banner. An app that drew its own on those platforms would show two.
- The web receiver adds the notification's id as `lkn` to the address it opens for a send's own `link`, as it already did for the inbox route.
- The web receiver first offers a click to an open page and waits up to half a second for the page's answer before loading the address. Only a page that creates a `browser::Receiver` answers; other pages see a click arrive up to half a second later than before.
- A web push flagged as a data message, which the service never sends, now shows the generic banner when no page is in view instead of showing nothing.

The Swift and Kotlin code in this change was not compiled where it was written; its tests run in the Apple and Android CI jobs.

- **`leptoskit dev` rebuilds an edit with a line-table dev profile, compiles the server and the wasm client in parallel when the edit needs both, and copies assets without invoking cargo.** `leptoskit budgets` runs the caps and boot checks and names the build, test, lint, and workspace commands. _Owner:_ Ifiok Jr. · _Introduced in:_ [1f7f146](https://github.com/leptoskit/leptoskit/commit/1f7f1462a17a9a33eccb933909f6cdae20d03052) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Publish to the Solana dApp Store.** `[publish.solana]` adds Solana Mobile's store for Seeker and Saga phones to `leptoskit publish`: without `--submit` the run builds the release-signed APK with your dApp Store keystore, checks the listing text and images, the signing key (which must differ from Google Play's), the `arm64-v8a` build target, and the publishing wallet's balance (0.016 SOL minimum, through one RPC call that may only warn on an outage), and sends nothing, because Solana Mobile's official `dapp-store` tool has no draft stage; with `--submit` it runs that tool against the Publisher Portal with the APK, the wallet keypair, and "What's New" from `store/en-US/release_notes.md`, the portal API key held only in that one tool's environment. The keystore reuses the release-signing variables under `LEPTOSKIT_SOLANA_*` names, `leptoskit publish credentials` lists the six new credentials, and the generated release workflow sets up Node and decodes the keystore for it. _Owner:_ Ifiok Jr. · _Introduced in:_ [78d16fe](https://github.com/leptoskit/leptoskit/commit/78d16feec6021830c6a57befe95ca0eb4b06bae9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Rate limits, timeouts, and guards for public operations

_Owner:_ Ifiok Jr. · _Introduced in:_ [4c41c6e](https://github.com/leptoskit/leptoskit/commit/4c41c6e61ebf8a586cfdd4e1e6183a9beafbffdc) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Every query, mutation, action, and stream a client can call can now be limited before its body runs, over HTTP and over a live connection alike.

```rust
use leptoskit::rpc::server::{Rate, RateLimit, Server};

let rpc = Server::new(db)
	.identify(auth)
	.client_ip_header("fly-client-ip")
	.rate_limit(RateLimit::new().anonymous(Rate::per_minute(60)))
	.guard(SignedInOnly);
```

- `Server::rate_limit(RateLimit)` counts each caller: by address when nobody is signed in (IPv6 by its /64), and by `Identity::caller` when someone is, with `RateLimit::key` to count every session of one person together. The defaults are 120 calls a minute per address and 600 per signed-in caller, refilled evenly (GCRA). Services and the app calling them aren't counted unless `RateLimit::internal` says so. A refused call is `429` with `Retry-After`, which clients already read as `FnError::Refused` with the code `rate_limited`.
- Counts live in a bounded `MemoryStore` by default. Implement `RateStore` to share them between servers, for example over Redis.
- `#[rpc::query(rate_limit = 10 / 1m, timeout = 5s, max_body = 64KiB)]`, and the same on `#[rpc::mutation]` and `#[rpc::action]`, set one operation's limits. An operation's own `rate_limit` holds even when the server sets no `RateLimit`. They are on `Registration::limits` as `OperationLimits`.
- A call past its timeout is answered `504` with the code `timed_out` (`rpc::server::TIMED_OUT`); arguments over the size limit are answered `413` with `too_large` (`rpc::server::TOO_LARGE`) instead of a `400`. `Server::timeout` and `Server::max_body` set the defaults; the body limit is still 2 MiB unless changed.
- `Server::guard(impl Guard)` runs an app's own check before every call. A `Guard` sees a `Call`: the operation's name and kind, the identity, the client's address, and whether it came over HTTP or a live connection. `Live` and `LiveStreams` take the same `guard`, `rate_limit`, and `client_ip_header`, and `Server::live()` passes its server's on.
- The HTTP routes now identify the caller and run the guards before reading the request body, so a refused caller costs no more than their headers. Calls the server makes in process while it renders a page are not checked again.

Rate limiting is opt-in for existing apps.

New database and sign-in projects from `leptoskit new` start with `Server::new(db).rate_limit(RateLimit::new())` in the backend's `operations`.

`Registration` has a new `limits` field: code that builds one by hand adds `limits: OperationLimits::NONE`.

- **New apps use the file router by default.** `leptoskit new` enables the `router` plugin, scaffolds `index.rs` / `_layout.rs` / `+not-found.rs` under the app crate's `src/routes/`, commits a generated `routes.rs`, and depends on `leptoskit_router`. Builder `[lint]` stays the default so the starter `Page` and `Layout` components stay clean under `leptoskit lint --deny-warnings`. _Owner:_ Ifiok Jr. · _Introduced in:_ [a8d02ab](https://github.com/leptoskit/leptoskit/commit/a8d02abfb577de8ac09d481ee5844814147fc6aa) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Share files, subject and title, and where it went

_Owner:_ Ifiok Jr. · _Introduced in:_ [832bc2b](https://github.com/leptoskit/leptoskit/commit/832bc2b072feb4541efe34a14c6f53f8a220d6a7) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_plugin_sharing` now covers Flutter `share_plus`'s features.

A share can carry up to 32 files, optionally with text: `File::app("exports/report.pdf")` names a file in your app's files directory (the root the `filesystem` plugin writes), and `File::bytes("chart.png", bytes)` shares data from memory, each with an optional MIME type and display name.

`with_subject` sets the email subject, `with_title` the sheet or chooser title, `with_anchor` where the iPad popover or macOS picker points, and `excluding` leaves iOS activities out of the sheet.

`share` now returns a `ShareResult`: `Success` with the destination the user picked (the iOS activity type, the macOS service title, or the Android component), `Dismissed`, or `Unavailable` when the platform cannot tell, as in browsers.

A result never confirms delivery.

On Android this replaces the old behaviour, where dismissing the chooser and choosing an app looked the same.

Native hosts check that an app file stays inside the files directory, refusing symlinks that lead out of it, and copy shared files into a private cache that the next file share clears.

On Android the plugin ships its own `FileProvider` and grants read access only to the chosen app, only for those copies; it adds `androidx.core:core`.

Browsers share in-memory files through Web Share Level 2 and return `Unavailable`, without a download fallback, when they cannot.

Windows and Linux still have no native share sheet.

Breaking: the wire protocol is versioned and changed.

The previous request (a kind and one value) and its empty reply are refused, `share` returns `ShareResult` instead of `()`, `web::share` resolves to a `ShareResult` (a browser cancellation is `Dismissed`, no longer a `Cancelled` error, and an iOS or macOS dismissal is `Dismissed` rather than a `Cancelled` error), and `Content::as_str` and `Content::is_url` are replaced by `shared_text`, `shared_url`, `shared_files`, `subject` and `title`.

The CLI reads a new `android-file-providers` plugin metadata key: it copies the plugin's paths XML into the generated resources and declares an unexported `FileProvider` in the generated Android manifest.

#### Solana wallet integration for LeptosKit apps

_Owner:_ Ifiok Jr. · _Introduced in:_ [bc777be](https://github.com/leptoskit/leptoskit/commit/bc777be7e731ed407411c613932e51233849ce5e)

`solana_kit_leptoskit` now lives in the LeptosKit workspace.

The adapter offers an Android Mobile Wallet Adapter connection, a local signing session on supported native hosts, browser wallet controls, and host-routed Solana RPC and REST transports.

The Android generator lets a selected runtime plugin list direct Cargo dependency aliases in `android-source-dependencies`.

It copies those dependencies' Kotlin alongside the plugin.

The Solana plugin uses this to register its LeptosKit bridge wrapper while sharing wallet discovery, launch, and entropy with Solana Kit.

- **`leptoskit new` opens on a home screen, a kit of the shared controls, and a list of the platforms the app runs on, in a tab bar.** The home screen still counts with **Add one**. _Owner:_ Ifiok Jr. · _Introduced in:_ [a7b4d40](https://github.com/leptoskit/leptoskit/commit/a7b4d400154fef9c3dcc13e434766a66240c90b2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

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

Add a separate `leptoskit.workspace.toml` manifest and `lk workspace explain` / `check`.

Each application references its own configuration.

Startup dependencies are validated independently of call bindings, so bidirectional calls do not become readiness cycles.

Unknown references, escaping paths, repeated configurations, conflicting managed identities, and duplicate binding variables fail before a build starts.

The versioned report exposes only selected configuration and environment variable names.

It explicitly marks artifacts, API compatibility, database ownership, service identity, and deployment as not checked.

Workspace inspection runs no plugin programs or build tools.

Image creation, binding injection, change impact, and release orchestration remain future consumers of this graph.

#### Release independently built workspace applications

_Owner:_ Ifiok Jr. · _Introduced in:_ [b47bc2e](https://github.com/leptoskit/leptoskit/commit/b47bc2e41920c89e7382665a7fccab1c9508de9d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Add `workspace plan` and `workspace deploy` for a set of prebuilt, independently pinned image descriptors.

Plans freeze the workspace, parsed app configurations, artifact pins, readiness order, and credential variable references.

Execution stages exact descriptors, invokes the existing managed release checks in each app directory, and retains a durable progress journal when a later app fails.

Add `deploy --reuse-current` to revalidate a current verified release without booting it again.

Reuse checks current authorization, descriptor identity, recorded configuration, database history, image identity, running-container membership, effective app environment, and `/readyz`.

Older history without configuration evidence requires a new version.

Changed credentials fail reuse rather than being silently ignored.

Successful release operation state is now written after backup installation and pruning finish.

Workspace retries revalidate every selected app, including previously completed entries; the journal never authorizes reuse.

Automatic builds, source-change impact, private networking, caller identity, and cross-application compatibility remain separate work.

#### Estimated depth for phones that measure none

_Owner:_ Ifiok Jr. · _Introduced in:_ [b878753](https://github.com/leptoskit/leptoskit/commit/b878753721d8c81819b8b332cc0a7b9455097c86) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The `xr` plugin now gives depth to phones whose platform has none: the Solana Seeker and other phones without ARCore, ARCore phones without the Depth API, and iPhones without LiDAR.

Put the `leptoskit_depth` model in the app's `assets/` folder and name it:

```toml
[native.plugin-options.xr]
depth-model = "depth/depth_anything_v2_metric_indoor_small.onnx"
```

The native app loads the model in the background when it starts and checks it against `leptoskit_depth::MODEL`; a missing or different file is logged and leaves depth off.

Once it has loaded, sessions on those phones offer `Features::DEPTH`: the model reads about one camera picture a second on its own thread, and the newest reading becomes the frame's depth, so a `Scene3d` over the camera hides things behind real furniture and `DEPTH` hit tests reach the room.

Phones that measure depth keep their own.

A reading can be a second old, so hit tests cast against it from where the phone was when the picture was taken (`XrFrame::depth_view`), and occlusion turns it to the current view (`XrFrame::depth_transform`, built on `hit_test::view_to_view`).

The new `depth-estimation` feature adds `host::ModelEstimator` and `host::install_depth_model`, for hosts that load the model themselves; `leptoskit build` turns it on only for apps that set `depth-model`.

`DepthEstimator::latest` now returns a `DepthEstimate`, the depth with the view and time of the frame it was read from, and `CameraFrame` carries that frame's `view` in place of `pose`.

Plugin crates can declare `option-features` in their runtime metadata, such as `{ depth-model = "depth-estimation" }`: `leptoskit build` turns the feature on when the app sets the option.

Nothing here has run on a phone yet.

#### 3D scenes over the live camera on iOS and Android

_Owner:_ Ifiok Jr. · _Introduced in:_ [c215d24](https://github.com/leptoskit/leptoskit/commit/c215d24d84051613fef7bf2171094a72208dabce) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A `Scene3d` whose backdrop is `Backdrop::Camera` now draws over the camera while an `xr` session runs on a phone.

The generated iOS and Android apps hand the scene the session's newest frame: the camera picture behind the models, turned upright for the screen's rotation and cropped to fill the view, the session's own viewpoint in place of the scene's camera, and the room's measured depth hiding the parts of the scene behind real things.

Start the session with `Features::CAMERA_IMAGE` (and `Features::DEPTH` for occlusion).

Without a session the scene draws as before, transparent behind its models.

Android phones without ARCore, such as the Solana Seeker, now show the back camera in `Orientation` sessions too, through Camera2, with the rotation sensor turning the view and the camera's own field of view keeping the scene to the picture's scale.

Such a session leaves the picture out, rather than failing, until the user allows the camera, unless it requires `CAMERA_IMAGE`.

On Android a `Scene3d` showing the camera moves below the window's own views, so the interface laid over it stays visible.

For hosts that draw scenes themselves, `leptoskit_3d::host::Hub::set_camera_feed` takes the picture a camera backdrop draws over, `View::set_rotation` the interface's rotation, and the bridge adds `lk_scene3d_view_set_rotation` and `lk_scene3d_view_shows_camera`.

`leptoskit_xr`'s new `scene3d` feature makes the plugin's sessions that feed, and `leptoskit build` turns it on, with any other async plugin's `scene3d` feature, when the app shows 3D scenes.

`leptoskit_xr::host::install_depth_estimator` (or `XrRuntime::set_depth_estimator`) takes a `DepthEstimator`, which turns small CPU copies of the camera picture (`CameraFrame`, with the camera's `Intrinsics`) into depth for phones that measure none.

#### Immersive sessions from Meta Quest panel apps

_Owner:_ Ifiok Jr. · _Introduced in:_ [e897f31](https://github.com/leptoskit/leptoskit/commit/e897f31c27dbc9cb0c39378f56f705e9ef8e83f8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A Quest app now draws its 3D scene into the headset.

Start an `ImmersiveVr` or `ImmersiveAr` session and choose the scene with the new `Session::present(Some(scene_id))`: each eye sees the scene from the player's eye, over passthrough in `ImmersiveAr`.

An app built with `[native.quest] immersive = false`, a 2D panel, opens an immersive activity over the panel for the session and comes back to the panel in Horizon Home when the session ends, while its code keeps running and receiving frames.

`leptoskit build --platform quest` declares that activity in every Quest app, marks a panel app's launcher with Horizon OS's 2D category and targets Horizon OS v69, and turns on `leptoskit_xr`'s new `quest` feature (or any async plugin's `quest` feature).

For hosts that draw scenes themselves, `leptoskit_3d::host::Hub::draw_scene` draws a scene on another device, such as a headset's, and `Hub::forget_device` moves scenes off it again.

None of this has run on a headset yet.

#### Augmented and virtual reality, and Meta Quest apps

_Owner:_ Ifiok Jr. · _Introduced in:_ [996f9b1](https://github.com/leptoskit/leptoskit/commit/996f9b1814996e5f6b3f565803d53266c3359e78) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The new `leptoskit_xr` crate and its `xr` plugin put an app in the real world.

Start a session in the best mode the device has — `PhoneAr` through ARKit on iOS and ARCore on Android, `ImmersiveVr` and `ImmersiveAr` on headsets through OpenXR, WebXR in the browser, or `Orientation`, which turns the view with the phone on any device — and read a stream of frames: where the viewer is, each view's projection, the floors, tables, and walls found so far, pinned anchors, the room's light, and controllers and hands.

Hit tests find where a tap or a controller's ray meets the real world, against planes and, on phones that measure it, the depth of the room.

The camera and depth pictures stay in the native app for the renderer, and the frames your code receives are capped at `[native.plugin-options.xr] max-frame-rate`, always the newest.

A recording replays a session exactly, for tests and simulators, with `replay = "…"`.

`leptoskit build --platform quest` builds the Android project as a Meta Quest app, with the manifest Horizon OS expects: OpenXR, head tracking, optional hand tracking and passthrough, the supported headsets, and a full-screen immersive launcher.

`[native.quest]` configures it, and `leptoskit dev --platform quest` installs onto a connected headset.

With the `3d` feature, `host::scene3d::draw` draws a `leptoskit_3d` scene into a session: the camera picture behind it, real-world depth hiding what is behind real things, and one view per eye on a headset.

The backends build for their platforms but have not yet run on a device, so treat them as experimental.

### Fixes

- **`leptoskit native build` for Android reports the APK size from the app's own `android/` project.** It was still looking under `hosts/android`, so a build that produced an APK said there was nothing to measure. _Owner:_ Ifiok Jr. · _Introduced in:_ [a8fec99](https://github.com/leptoskit/leptoskit/commit/a8fec995896be1fea532ee589dfb8869c28f1df7) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Keep Android plugins' native libraries on the JNI link line when Cargo prints coloured output, including AAudio for audio plugins.** _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **An unknown or custom widget is an empty container on Android, in both the backend and the generated app.** It used to stop the host, which closed the app. GTK already drew one as an empty view. _Owner:_ Ifiok Jr. · _Introduced in:_ [a7b4d40](https://github.com/leptoskit/leptoskit/commit/a7b4d400154fef9c3dcc13e434766a66240c90b2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **`leptoskit device open` fails when the app never takes the screen, instead of reporting success while the launcher is still in front.** A tap, long press, or pan past the display fails too: `input` exits 0 for those points and delivers nothing. An Android pinch still waits for its touchscreen to attach, but that wait is no longer part of the gesture clock, so a 300 ms pinch is 300 ms of contact with both pointers. `device list` marks an AVD as running when that emulator is already up. `leptoskit mcp http` answers `application/json`, and the screenshot tool's schema resolves. _Owner:_ Ifiok Jr. · _Introduced in:_ [a9678a5](https://github.com/leptoskit/leptoskit/commit/a9678a57ec571f2318342fd1f04d68c9666b072d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Android and Apple hosts ship every view they draw

_Owner:_ Ifiok Jr. · _Introduced in:_ [6f7114d](https://github.com/leptoskit/leptoskit/commit/6f7114d8355acef2a1e98cba223a58c5a7a15f5b) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Generated Android projects now compile: the platform inventories include `NativeCamera.kt`, `NativeMap.kt`, `NativeLivePhoto.kt`, and `NativeServiceWakeBroker.kt`, so `NativeWidgetRenderer` and `LeptosKitView` resolve the views they draw and the background wake they install.

The macOS and iOS inventories likewise include `NativeCamera.swift`, `NativeMap.swift`, and `NativeLivePhoto.swift`, which their widget renderers already used.

A test now fails when a shipped Kotlin or Swift source refers to a type declared only in a file the platform inventory leaves out, so this class of missing source is caught before Gradle or Xcode sees it.

- **Android plugin builds read rustc's `native-static-libs` note even when Cargo colors it.** A colored `note:` label was skipped, so the generated CMake link line omitted libraries rustc named, including `aaudio` and `OpenSLES`, and the plugin failed to link. _Owner:_ Ifiok Jr. · _Introduced in:_ [f5104c6](https://github.com/leptoskit/leptoskit/commit/f5104c6f382ac2e42b512fb160280ee8d375cb9e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Android hosts link the libraries their plugins need

_Owner:_ Ifiok Jr. · _Introduced in:_ [c0c5013](https://github.com/leptoskit/leptoskit/commit/c0c5013b708e17723cb48062036b40f22f694a57) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Generated Android and Quest projects now link.

The host's `CMakeLists.txt` names the Rust archive and a fixed list of NDK libraries, and a static archive carries none of Cargo's link directives, so a plugin whose Rust code uses a platform library outside that list failed at `ld.lld` with undefined symbols — `AAudio_createStreamBuilder` and its neighbours once the audio plugin was selected.

The Android host build now asks rustc for the libraries the archive needs (`cargo rustc -- --print native-static-libs`) and writes them into the generated link line, in rustc's order and without repeats, so any plugin's libraries (`aaudio`, `OpenSLES`, `mediandk`, `camera2ndk`, `EGL`, `GLESv3`, `vulkan`, …) arrive with the plugin rather than with a list the CLI has to keep in step.

- **An Android build points cc-rs at the NDK's `llvm-ranlib`, as it already did for `llvm-ar`.** A dependency that builds a vendored OpenSSL through `make` no longer fails with `aarch64-linux-android-ranlib: not found` on machines without `llvm-ranlib` on `PATH`. _Owner:_ Ifiok Jr. · _Introduced in:_ [d163d4c](https://github.com/leptoskit/leptoskit/commit/d163d4ce01a3de4209f807b028ade3ed6cf7df1c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Keep the Android API level in native C and C++ builds when a compiler cache wraps the NDK launcher.** _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **An Android pinch from `leptoskit device` is two pointers again.** Two `input swipe`s each own one pointer, and on API 35 the activity received only one of them while the step still reported success. The pinch now registers one touchscreen with `uinput` and moves both fingers in the same report. _Owner:_ Ifiok Jr. · _Introduced in:_ [b969920](https://github.com/leptoskit/leptoskit/commit/b9699202035dc9c7245236c7d5e8750e816f3e2c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Android Back goes back a route

_Owner:_ Ifiok Jr. · _Introduced in:_ [a93214e](https://github.com/leptoskit/leptoskit/commit/a93214edc8e5f6c7999c628285093f15cf188639) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The Back gesture and Back button in an Android app now go back one route through the file router, and leave the app only from the first route.

Before, Back always left the app: Android 16 delivers Back to an app that targets it only through an `OnBackInvokedCallback`, which the generated activity never registered, and on every Android version the host's question to the router went nowhere.

- `leptoskit_wasm`: `WasmHost::system_back` offers Back to the guest's optional `leptoskit_system_back` export, then flushes and commits what changed. A guest without the export answers `EventOutcome::Unhandled`, and the platform leaves.
- `leptoskit_bridge_ffi`: `lk_guest_system_back` offers Back on the guest thread, and `lk_guest_take_system_back` takes the answers in order. `LeptosKitApplicationView.offerSystemBack` now takes a callback, `(Boolean) -> Unit`, that runs on the main thread with `true` when the router went back.
- `leptoskit_cli`: the generated `MainActivity.kt` registers an `OnBackInvokedCallback` on Android 13 and later and keeps `onBackPressed` for earlier versions; the generated manifest sets `android:enableOnBackInvokedCallback="true"`.

Apps scaffolded before this keep leaving on Back until they copy the new `MainActivity.kt` Back code and the manifest attribute from a new project; [the Android page](https://leptoskit.dev/docs/platforms/android.html#the-back-gesture) lists them.

#### Boot iOS for sanity checks and use a mouse on macOS

_Owner:_ Ifiok Jr. · _Introduced in:_ [c5db144](https://github.com/leptoskit/leptoskit/commit/c5db144b468b11cafed744ffb4ac59356e8488d9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit device sanity` on an iOS simulator now boots that simulator before `simctl install`.

A shut-down simulator refuses the install.

One that is already booted stays up: the boot step treats that state as success.

A sanity run that does not install, and a run on a real iPhone, still do not boot.

Pointer actions sent to a macOS session use a mouse.

Mac2 does not accept a touch pointer. iOS, Android, Linux, Windows, and the web still send touch.

- **Refuse graph-root auth generation before writes.** Auth generation checks that it is running in an application configuration before writing client screens or dependency features. Deployment graph roots now fail before any generation writes, including with `--force`, instead of rejecting the application-only auth settings after partially changing a workspace client. _Owner:_ Ifiok Jr. · _Introduced in:_ [ac480c5](https://github.com/leptoskit/leptoskit/commit/ac480c5935b3132c20821e2b5143b1e3e5c884fe) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Generate auth in the selected backend package.** Auth generation follows `build.server_package`, including a named target's resolved backend, while keeping client selection independent. It defaults to `app.name` when no server package is configured. The generator no longer writes server modules or dependency features into an unselected package that happens to share the application's name. _Owner:_ Ifiok Jr. · _Introduced in:_ [3bfdd7f](https://github.com/leptoskit/leptoskit/commit/3bfdd7fec9c797b7262acefce6264a7124887ef8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **The background plugin no longer crashes iOS apps.** iOS ends an app that registers a `BGTaskScheduler` handler after launch finishes, or registers the same one twice, and the `background` plugin registered its handlers in `start`, which the guest calls once the app is already running. The handlers are now registered by `BackgroundPlugin.registerLaunchHandlers()`, which the generated iOS app delegate calls from `application(_:willFinishLaunchingWithOptions:)`; repeated calls are ignored, and a task whose identifier or background mode is missing from the app's `Info.plist` is skipped instead of registered. `start` now only schedules the next app refresh. An app whose `hosts/ios/App.swift` was generated before this keeps launching, and its `start` answers `Unavailable` on iOS until it adds the call. _Owner:_ Ifiok Jr. · _Introduced in:_ [1c9b39d](https://github.com/leptoskit/leptoskit/commit/1c9b39d6edb307df0591ef530ac490b4576942e9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Cloud serves notifications from a shared hub

_Owner:_ Ifiok Jr. · _Introduced in:_ [78c0bf4](https://github.com/leptoskit/leptoskit/commit/78c0bf47afd1e2e6c741d5d3cb79f0692ef0b985) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

An app that declares `[services.notifications]` with `crate = "leptoskit_notifications"` runs no process for it in LeptosKit Cloud.

Its environment becomes a tenant of its cluster's notifications hub, a worker of the new role `notifications`:

- `lk cloud deploy` reports the service as `hosted = "notifications"`, with whether the app forwards identity. The build worker builds nothing for it.
- A deployment makes the tenant once: a database of its own, `ntf_` and the environment's ID, on the cluster's Postgres server, and a token the app and the hub share, both sealed in the vault. A cluster without a hub or a Postgres server refuses the deployment as `notifications_unavailable`.
- The release bridges to the hub as a platform service, routes `/_leptoskit/services/notifications/` on every hostname to it when the service is public, and gives the app `LEPTOSKIT_SERVICE_NOTIFICATIONS_URL`, `_IDENTITY` and, leased with the release, `_TOKEN`. The cluster's worker is leased the database's address as `LEPTOSKIT_NOTIFICATIONS_DATABASE_URL`.
- Push credentials and settings are the service's own `LEPTOSKIT_NOTIFICATIONS_*` names, set as secrets or variables. They are exempt from the reserved prefix, never given to the app's processes, and changing one reloads the tenant on the hub without a deployment.
- The hub asks for its cluster's tenants with `notification_tenants`, is given each changed one's values (recorded in `notification_leases` first), and reports how each is doing and how many pushes each sent with `report_notifications`. Pushes are the new meter `notification_pushes`.
- `notifications` tells anyone who can view the project the tenant's state, which providers have settings, and the project's pushes this month.

#### Publish to app and extension stores from the cloud

_Owner:_ Ifiok Jr. · _Introduced in:_ [101b2ee](https://github.com/leptoskit/leptoskit/commit/101b2ee1e7acf5a060554a6a0bd7c9f597ff7903) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_cloud::publishing` adds `publish`, which builds an uploaded archive for its stores and uploads it on one of the organisation's build workers, as `lk publish` does, with the environment's secrets named as `lk publish` reads them.

`publication`, `publications` and `publication_log` read a publish back, with its report and its log.

A publish is never run twice, since it may have reached a store.

`JobKind`, `JobInput` and `JobOutcome` gain `Publish`; store credentials may now be set as secrets, and no release is given them.

`leptoskit publish` takes a keystore's `_BASE64` variable in place of its path for Google Play and the Solana dApp Store, and with `LEPTOSKIT_PUBLISH_CONTENTS_ONLY=1` refuses a credential that names a file.

- **Reading a watched file does not restart the app.** `leptoskit dev` ignores filesystem access events before scheduling a rebuild or marking the configuration, database tables, or Git branch as changed. On Linux, the compiler and CLI reading their inputs could otherwise trigger another build repeatedly, even without an edit. Source edits and file replacements still rebuild the app. _Owner:_ Ifiok Jr. · _Introduced in:_ [60ff4c1](https://github.com/leptoskit/leptoskit/commit/60ff4c128909e3837a936d04e92b4037c58cb14e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **`leptoskit dev` stops while it builds.** Ctrl-C or `SIGTERM` while `leptoskit dev` started used to wait for every build it had left: the first build, then a guest for each phone in `app.platforms`, which can take minutes. Now `dev` stops the cargo and rustc it's running, builds nothing more, stops the app server and services, and exits. A rebuild it stops this way no longer reports itself as failed. _Owner:_ Ifiok Jr. · _Introduced in:_ [4afba7f](https://github.com/leptoskit/leptoskit/commit/4afba7f99a98c22d772b0d704ec7541c18f2525a)
- **Validate the dev address before watching the workspace.** `leptoskit dev` rejects an invalid web serve address before inspecting Cargo metadata, starting a database, or watching files. Watching still begins before the initial build, so edits made during that build trigger a rebuild. _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Flush the development watcher announcement so processes reading piped logs receive it before the initial build finishes.** _Owner:_ Ifiok Jr. · _Introduced in:_ [94cd633](https://github.com/leptoskit/leptoskit/commit/94cd633355dffb56cc7249e234ea5fc994c9ba20) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **`lk dev` keeps edits made while it starts.** `leptoskit dev` now starts watching your project before its first build rather than after every platform has started. An edit saved while that first build ran, which takes minutes on a fresh checkout, used to go unseen: the server came up on the code from before the edit and stayed on it until you saved again. The edit now waits in the watcher's queue, and `dev` rebuilds and restarts the server as soon as the platforms are up. The `watching … for changes` line still prints once everything has started. _Owner:_ Ifiok Jr. · _Introduced in:_ [fa3d29f](https://github.com/leptoskit/leptoskit/commit/fa3d29f8e8c837b19f92f1e9a95f699803543767) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **`leptoskit dev` says it is watching as soon as the watcher is running, before the first build.** That build can take minutes, and the message used to wait until the platforms had started, so an edit during it looked ignored. _Owner:_ Ifiok Jr. · _Introduced in:_ [f5104c6](https://github.com/leptoskit/leptoskit/commit/f5104c6f382ac2e42b512fb160280ee8d375cb9e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Connected iPhones show up in `device list`.** `leptoskit device list` asked `devicectl` for `--json` and parsed a `devices` array at the top of that output. devicectl does not print JSON that way. It writes a file for `--json-output`, and the phones are under `result.devices`. The id an install, a launch, and an XCUITest session need is the hardware UDID, not the Core Device identifier. A plugged-in iPhone never appeared. Watches and simulators in the same file stay out of the iPhone list. _Owner:_ Ifiok Jr. · _Introduced in:_ [2ce47e0](https://github.com/leptoskit/leptoskit/commit/2ce47e01eedb1af4bc45cb05bca2d01b10c886ad) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Image builds retry their tool download.** The Dockerfile that `leptoskit deploy` generates for web apps downloads binaryen's `wasm-opt` from GitHub. It now retries that download up to five times and unpacks it only once it is complete, so a brief GitHub outage no longer fails the image build. _Owner:_ Ifiok Jr. · _Introduced in:_ [3cd7307](https://github.com/leptoskit/leptoskit/commit/3cd7307fbdba2e00927bf057a258097652aefca7) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### File-route navigators, deep links, and system Back

_Owner:_ Ifiok Jr. · _Introduced in:_ [bbc358b](https://github.com/leptoskit/leptoskit/commit/bbc358babf47a0c482e74527c7011408f620dfe8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Layouts can export `navigator()` returning a typed `Stack`, `Tabs`, or `Drawer`.

Folder groups like `(tabs)/` stay URL-less; the navigator return value chooses the chrome.

Tab and drawer roots are `impl Into<Route>`, not string names.

Stacks can present matched routes as a sheet or modal above the previous screen, and optionally offer an edge hit target for Back.

`Navigation::open_url` / `open_url_with` turn incoming URLs into typed routes (custom schemes and `http(s)`).

`apply_activations` drains a host deep-link queue into the router.

`bind_system_back` and `leptoskit_system_back` let Android system Back pop router history when the host offers it.

Generated Android activities call into that path before finishing.

[`examples/file_routes`](https://github.com/leptoskit/leptoskit/tree/main/examples/file_routes) shows Stack + Tabs + Drawer, deep links, and Back.

True UIKit interactive-pop and AppKit history swipe still need host presentation; the guide names those gaps.

#### Repair the failures blocking the push gate

_Owner:_ Ifiok Jr. · _Introduced in:_ [81054a0](https://github.com/leptoskit/leptoskit/commit/81054a09cf174adcc8509131104b170f42054055) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Test-only fixes: a missing semicolon in a `leptoskit_cloud_runtime` test that clippy rejects with `semicolon_if_nothing_returned`, the `pushes_paused` field in a `leptoskit_cli` cloud test's notifications fixture, the `lk cloud notifications` help and output snapshots that `leptoskit_cli` was missing or held stale, and the migration count a `leptoskit_notifications` restart test pins, which the push acceptance ledger's migration left behind.

The demo's generation fixture also builds its git repository outside the one a `pre-push` hook names, so the hook's own tests no longer stage into the repository being pushed.

Its pinned workspace schema snapshot is refreshed for the notification tenant, lease, and push-acceptance tables that landed after it was pinned.

- **Fix wearable wire codecs, watch plugins, and host builds.** Fixes cross-platform wire mismatches in Health (`ABSENT_LENGTH`, `ANDROID_TYPES` / `HARMONY_TYPES` bitmask preserving `HRV_RMSSD`, and exercise `Activity` codes 8..14), HarmonyOS Pedometer (`bounded_reply` 36-byte framing) and Battery charge state mapping, and BLE 16-bit/128-bit UUID normalization. Fixes Apple/Android runtime bugs across `ble`, `watch-sync`, `wearable`, and watchOS `haptics`, adds `Reading::Ecg` for `SensorMask::ECG`, fixes `RotaryState` wrap-around detent math, adds watchOS 10 support to `LeptosKitBridge` and wearable SwiftPM manifests, enables native plugin resolution and unified output paths for `wearos`, `watchos`, and `harmonyos` in `leptoskit_cli`, and adds the wearable crates to CI unit tests. _Owner:_ Ifiok Jr. · _Introduced in:_ [21a5f55](https://github.com/leptoskit/leptoskit/commit/21a5f55fea25e9c1f043da51aae77bcc6296aeb3) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Builder lint keeps the SSR shell; apps pin Rust.** `markup = "builder"` no longer reports ordinary HTML tags in the SSR document `shell` (`<html>`, `<head>`, …)—only leptoskit component trees. The agent skill and linting guide say the same. Deploy generation names `--sdk-path` when a path dependency sits outside the workspace. (New apps already pin `rust-toolchain.toml` from the matching scaffold work.) _Owner:_ Ifiok Jr. · _Introduced in:_ [d6f5489](https://github.com/leptoskit/leptoskit/commit/d6f5489be53cd5b202bfd0f8476839a9ce508d41) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Generated sign-in effects run in native apps

_Owner:_ Ifiok Jr. · _Introduced in:_ [1bd0618](https://github.com/leptoskit/leptoskit/commit/1bd0618c284e4dff885524d3d6a23db9cfc668f8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit new --auth` and `leptoskit generate auth` now use isomorphic effects for the sign-in screen's mount step, the provider-notice step, and the post-sign-in navigation.

`Effect::new` is compiled out in a native guest (the generated app does not enable leptos's `effects` feature), so the screen could stay on "Checking whether you're signed in…" forever.

The effects still skip server rendering, so the first server HTML matches the browser's first render.

The generated notes journey is now exercised end to end in the real interpreter: the optimized guest loads and refreshes notes over the HTTP plugin, validates the draft, shows pending/saved/failed saves, signs in through the development mailbox, switches accounts without showing the previous account's rows, and rejects late list and save replies after their screen is disposed.

The generated `add_note` operation trims the body before it checks the note's length, so a direct API caller cannot store a note that is only whitespace even though the screen already trims its draft.

The sign-in countdown is tested apart from its executor: a host timer counts the whole wait down, a missing or rejected timer leaves the server's message and a usable manual retry without claiming time passed, a newer refusal or starting over stops an older countdown, and disposing the screen stops it without touching a disposed signal.

`leptoskit generate auth` on an existing database app still adds the screens and asks the app to call `auth::provide()` and put `auth::screens().gate(…)` in front of its own home screen.

Rewriting an app's root automatically is not safe, so that manual step stays open; the journey covers the fully scaffolded `--auth` app, which is already wired.

- **Wait for Caddy to finish executing under its dedicated account before checking graph release readiness.** Recheck process identity and socket ownership after probing so systemd startup and process replacement cannot produce premature restoration or a false ready result. _Owner:_ Ifiok Jr. · _Introduced in:_ [7c788ae](https://github.com/leptoskit/leptoskit/commit/7c788ae0d8522dc8f0576961ef4bcb9121603f70) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Keep graph placement separate from application frontends.** Graph artifact placement uses `[infra.frontends.<name>]`. Application build frontends keep their existing top-level `[frontends.<name>]` contract. This avoids colliding configuration types when named application targets and deployment graphs are used in the same toolkit. Graph unit identifiers such as `frontends.docs` and all ownership, route and recovery checks are unchanged. _Owner:_ Ifiok Jr. · _Introduced in:_ [7c788ae](https://github.com/leptoskit/leptoskit/commit/7c788ae0d8522dc8f0576961ef4bcb9121603f70) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Allow protected systemd drop-in masks that point exactly to /dev/null during graph release and recovery.** Active overrides and masks with unsafe ownership or parents remain rejected. _Owner:_ Ifiok Jr. · _Introduced in:_ [7c788ae](https://github.com/leptoskit/leptoskit/commit/7c788ae0d8522dc8f0576961ef4bcb9121603f70) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Keep graph verification checks portable.** Graph directory creation only mutates its builder when applying Unix permissions. On other hosts, descriptor capability methods retain their instance API and continue refusing operations that require Unix metadata. Windows Clippy no longer rejects these unsupported-platform branches. _Owner:_ Ifiok Jr. · _Introduced in:_ [7c788ae](https://github.com/leptoskit/leptoskit/commit/7c788ae0d8522dc8f0576961ef4bcb9121603f70) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Give the HarmonyOS host's line-height values named, explicit types so generated applications compile with the public API 12 ArkTS compiler.** _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **The generated iOS `App.swift` now imports `LeptosKitNotifications` under its `canImport` guard: the app delegate referenced the plugin's broker type whenever the notifications plugin was selected, but no module was imported, so the generated project failed to compile with the plugin present.** A macOS test now generates the project both with and without the plugin, builds the plugin's Swift package for the iOS simulator, and typechecks the generated app sources — template, registrant, and the bridge's mobile sources — against the real modules, so the conditional import is proven both ways instead of textually. _Owner:_ Ifiok Jr. · _Introduced in:_ [b782f13](https://github.com/leptoskit/leptoskit/commit/b782f1372a8b11ae1338a003c937282609188021) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **`lk lint` passes on a fresh clone.** `leptoskit lint` no longer fails on a fresh clone of an app with native platforms. App-owned runners include a registrant under `.leptoskit/<platform>/`, which Git ignores and only native builds wrote, so clippy stopped on the missing file until you ran a native build. Before clippy starts, `lk lint` now writes missing registrants for the enabled hosts that compile on the current machine and enables the Cargo features their plugins need. Existing registrants stay untouched until the next native build. If a host cannot be prepared, lint reports a warning and clippy names what it cannot compile. _Owner:_ Ifiok Jr. · _Introduced in:_ [a7d277c](https://github.com/leptoskit/leptoskit/commit/a7d277c8d7e0b13b2ad4eb084b8aac83b312577c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Linux pointer gestures from `leptoskit device` no longer pause for about fifteen seconds when the pointer is already on the point.

`xdotool mousemove --sync` waits for a motion event that never arrives in that case, so a tap followed by a long press or a pan at the same point stalled.

The move is sent without that wait.

_Owner:_ Ifiok Jr. · _Introduced in:_ [86bb058](https://github.com/leptoskit/leptoskit/commit/86bb058f3c5c948f444fe75099ec639b02e7933d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Opening a Linux app also waits until one of its windows is visible, the process exits, or two seconds pass.

Gestures used to be injected the moment the process was spawned, which is before the window is mapped, so the tap and the long press landed on the desktop.

Opening an Android app waits until that package is the focused window, then a little longer, or two seconds pass.

`am start` was returning while the launcher was still focused, and the focus line itself updates before the activity accepts a tap, so the sanity tap and long press never reached the activity.

`leptoskit device boot` of an AVD that is already running fails immediately and names the emulator serial, instead of starting a second emulator and waiting out the boot deadline.

If the emulator process exits before the device is online, the boot fails then, instead of blocking on `adb wait-for-device`.

- **Cloud tools on `lk mcp` take no `url`.** The `lk mcp` cloud tools (`cloud_estimate`, `cloud_deploy`, `cloud_status`, `cloud_logs`, `cloud_secrets_list`) take no `url` argument. It came from the model or the client, and with `LEPTOSKIT_CLOUD_TOKEN` set one tool call could send that token to any origin the argument named. The tools now choose the cloud as `lk cloud` does without `--url`: `LEPTOSKIT_CLOUD_URL`, then `[cloud].url` in `leptoskit.toml`, then the hosted cloud. The token still goes only to the hosted cloud or to the origin `LEPTOSKIT_CLOUD_URL` names; when `leptoskit.toml` alone points somewhere else, the tool refuses and says to set `LEPTOSKIT_CLOUD_URL`. _Owner:_ Ifiok Jr. · _Introduced in:_ [637cdc4](https://github.com/leptoskit/leptoskit/commit/637cdc48582dd612b257fb3728c590854bc56a86) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **More ergonomic multi-frontend scaffold.** `--frontends` alone scaffolds landing, app, and admin. Ports are stable per kind. The product app under `apps/app` uses the workspace name as its Cargo package. Frontend names trim whitespace and accept ASCII case; `ApplicationKind` gains `FromStr`, `Display`, and helpers used by the scaffold. Each frontend app uses the same file-router defaults as a normal `leptoskit new`. _Owner:_ Ifiok Jr. · _Introduced in:_ [fa8c81a](https://github.com/leptoskit/leptoskit/commit/fa8c81afb142de65ec3b1f0908c787ac164cb306) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Native capability parity: badges and shortcut hosts.** Browser pages can set and clear app-icon badges through the Badging API (`web::set` / `web::clear`), and `web::get` returns the last count this adapter published. Generated iOS, Android, and macOS hosts now call `noteLaunch` when the OS activates an app shortcut: Android dynamic shortcuts carry a unique intent per id, the macOS host builds the dock menu from `DockShortcutStore`, and iOS notes home-screen quick actions. Docs match the real backends for menus, badges, and shortcuts. _Owner:_ Ifiok Jr. · _Introduced in:_ [0c66c58](https://github.com/leptoskit/leptoskit/commit/0c66c58142338c3399198783a442bc777f04476c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Android native hosts link AAudio even when rustc omits it from its reported libraries.** HarmonyOS uses named border and accessibility interfaces so ArkTS can compile the host contract. _Owner:_ Ifiok Jr. · _Introduced in:_ [6919585](https://github.com/leptoskit/leptoskit/commit/691958516d206c0fc9d4f3c879e8fd3b8982d4fa) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Launch iOS and Android apps in upright portrait.** Set `orientation = "portrait"` under `[native]` to request upright portrait in the generated Android launcher manifest and the iOS app's supported orientations for iPhone and iPad. The setting also works with app-owned native wrappers and takes effect when you rebuild the native app. On iPad it requests full-screen compatibility. Omit the setting to use the host's current orientation declarations. _Owner:_ Ifiok Jr. · _Introduced in:_ [57a99d2](https://github.com/leptoskit/leptoskit/commit/57a99d2aca373ce6b98cd47fc3bc95441ee8c868)

#### Android presents Modal as a dialog and Popover as a popup

_Owner:_ Ifiok Jr. · _Introduced in:_ [f740aa1](https://github.com/leptoskit/leptoskit/commit/f740aa1e5c264305477d17f75c66296993833da2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

On Android a `Modal` is now a dialog in a window of its own: it dims the screen, keeps touches, the keyboard and TalkBack to itself, and is as large as what the modal holds.

A `Popover` is a popup window placed beside its anchor where `placement` says.

The Back gesture, Escape and a touch outside ask to dismiss.

A dialog stays until your `open` signal closes it.

The Back gesture closes a popup window before your app hears of it, so a popover your app keeps open is shown again.

`initial_focus` moves focus to the named element when the overlay opens.

This holds for generated Android apps (the Kotlin renderer) and for Rust hosts on `AndroidBackend`.

What differs from the web: the modal's own background is not drawn, because the dialog dims the screen, and a dialog needs an Activity behind the view the tree is mounted in.

`WidgetHost` gains `overlayShown`, `overlayDialog` and `overlayPopup`.

Generated Android projects ship one more Kotlin file, `NativeOverlayView.kt`.

This also restores two things the Android host needed to compile: an import in `WidgetHost.kt` and the `Dismiss` case in the probe.

#### iOS presents Modal as a sheet and Popover as a popover

_Owner:_ Ifiok Jr. · _Introduced in:_ [9055533](https://github.com/leptoskit/leptoskit/commit/905553347de313983dc7fadd12b419d286dabe38) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

On iOS a `Modal` is now a form sheet: it dims the screen, keeps touches and VoiceOver to itself, and gives focus back when it closes.

A `Popover` is a system popover pointing at its anchor, on an iPhone as well as an iPad.

A swipe down on the sheet, a press outside the popover, Escape on a hardware keyboard and the VoiceOver escape gesture all ask to dismiss, and the overlay stays until your `open` signal closes it.

`initial_focus` raises the keyboard for a field and moves the VoiceOver cursor for anything else.

This holds for generated iOS apps (the Swift renderer) and for Rust hosts on `UIKitBackend`.

What differs from the web: a sheet is as large as what the modal holds on an iPad and as wide as the screen on an iPhone, and the modal's own background is not drawn; and a popover is centred on its anchor, so `placement` picks above or below only.

`UIKitBackend` gains `overlay_shown`, `overlay_controller`, `perform_dismiss` and `present_overlays`.

A controller that mounts the tree itself calls `present_overlays` from `viewDidAppear:`; `UIKitHost` does so already.

Generated iOS projects ship one more Swift file, `MobileOverlayView.swift`.

#### macOS shows Modal as a sheet and Popover as NSPopover

_Owner:_ Ifiok Jr. · _Introduced in:_ [4cba9d4](https://github.com/leptoskit/leptoskit/commit/4cba9d4cc9bafbfdd824dfca3ce310b3ad3cda0d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

On macOS a `Modal` is now a sheet on the app's window: it dims the window, keeps clicks and the keyboard to itself, and gives focus back when it closes.

A `Popover` is an `NSPopover` pointing at its anchor.

Escape asks to dismiss either one, and a press outside asks to dismiss a popover.

`initial_focus` moves focus into the overlay when it opens.

This holds for generated macOS apps (the Swift renderer) and for Rust hosts on `AppKitBackend`.

What differs from the web: a sheet is as large as what the modal holds and the modal's own background is not drawn; a sheet has no outside to press; and a popover is centred on its anchor, so `placement` picks above or below only.

`AppKitBackend` gains `overlay_shown`, `overlay_window` and `perform_dismiss`, and `open_window` shows overlays that were already open.

Generated macOS projects ship one more Swift file, `MacOverlayView.swift`.

#### Smaller web Wasm, lazy listeners & precompressed serving

_Owner:_ Ifiok Jr. · _Introduced in:_ [4001dbb](https://github.com/leptoskit/leptoskit/commit/4001dbb8ed91ecbdcb3caffdc86690b17607ba9c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Remove `sha2` from `leptoskit_native`'s `web` feature in favor of a deterministic 64-bit `ScopeHasher`, emit non-default base CSS style deltas directly with `styles::delta_for`, fuse tree pre-scans into one `scan_tree` pass, attach DOM event listeners lazily via `Either` only when handled, and make `NodePath` zero-sized without `devtools`.
- Inject `<link rel="modulepreload">` and `<link rel="preload" as="fetch" type="application/wasm" crossorigin>` hints into built `index.html` files and enable `--strip-producers --low-memory-unused` in `leptoskit_cli`'s `wasm-opt` pipeline.
- Negotiate precompressed `.br`/`.gz` `index.html` in `leptoskit_axum`'s `SpaFallback` and serve precompressed static site/docs assets with `Vary: accept-encoding` in `leptoskit_app`.

#### Binary LKW1 guest wire, smaller guests, and fast Tailwind

_Owner:_ Ifiok Jr. · _Introduced in:_ [42c3217](https://github.com/leptoskit/leptoskit/commit/42c32178289561103166d9067be713926265efb2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Stream native guest trees to the host with a compact binary wire protocol (`LKW1`) into a reused staging arena instead of per-node JSON serialization, while keeping single-pass JSON decoding for legacy and JS guests.
- Strip dead browser `wasm-bindgen` custom sections and unreachable exports before `wasm-opt -Oz` in `leptoskit_cli`'s guest optimizer, reducing native guest `.wasm` sizes by ~45–52% raw (~29–35% brotli).
- Defer `For`/`Show` region evaluation until expansion (avoiding duplicate subtree construction) and replace heavy sorting networks in `Tailwind::parse` with a compact insertion sort and bitflag fast paths.

#### Plugin options the app would crash on stop the build instead

_Owner:_ Ifiok Jr. · _Introduced in:_ [da4763e](https://github.com/leptoskit/leptoskit/commit/da4763e983262b2144684984245a2bf27b5a61f5) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

An Android app whose `leptoskit.toml` had an empty `[native.plugin-options.websocket]` built, installed, and then stopped at launch with `NativeApplicationInitializationFailure: register plugin: InvalidArgument`.

The WebSocket plugin can't start without `origins`, the build only checked that the table was there, and the error didn't say which plugin had failed.

`leptoskit build` now stops with the plugin and the option it needs:

```
plugin `websocket` needs `origins` in [native.plugin-options.websocket]: without it, the app stops at launch when the plugin starts
```

An async plugin lists the options its factory can't start without in its runtime metadata, and an empty string, list, or table counts as left out:

```toml
[package.metadata.leptoskit.runtime]
name = "websocket"
rust-factory = "from_config"
rust-async = true
required-options = ["origins"]
```

`http` and `websocket` require `origins`, `shell` requires `commands`, and `xr` requires nothing.

Each crate's tests hold its factory to its list.

When a plugin still fails to start, the error names it: ``register plugin `websocket`: InvalidArgument``.

Generated registrants install every plugin through the new `App::register`, and a host directory that can't be used is reported as `app context: …` rather than as a plugin's failure.

The `shell` plugin is now left out of iOS, Android, and HarmonyOS builds, where it can't start processes and its factory always failed, which also stopped the app at launch.

- **Always run the repository's full pre-push gate, including pushes whose commits change no files.** The gate no longer depends on the hook runner selecting at least one changed file. _Owner:_ Ifiok Jr. · _Introduced in:_ [2c909d1](https://github.com/leptoskit/leptoskit/commit/2c909d10b5be31f521b4ea361a62a4f685538894) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Publish cloud CLI crates and prebuilt release binaries

_Owner:_ Ifiok Jr. · _Introduced in:_ [e47b3de](https://github.com/leptoskit/leptoskit/commit/e47b3de2192792651b71741c9094b14cf49492be) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Registers `leptoskit_cloud_platform` (`leptoskit-cloud-platform`), `leptoskit_cloud_worker` (`leptoskit-cloud-worker`), and `leptoskit_cloud_app` (`leptoskit-cloud-control`) in `monochange.toml` and removes `publish = false` so all three crates version and publish with the main release group.
- Adds `[package.metadata.binstall]` to all three crates and extends `.github/workflows/publish.yml` to build, archive, upload, and provenance-attest prebuilt binaries for all release targets alongside `leptoskit` and `lk`.
- Bundles the console's two Latin font subsets inside `crates/leptoskit_cloud_app/assets/fonts/` so `leptoskit_cloud_app` packages cleanly for crates.io.
- Updates `lk cloud <name>` missing-binary hints to recommend `cargo binstall` and `cargo install`.

- **Harden native-wave plugin correctness.** Live Activities on iOS cancel push-token waits without freezing the per-id busy lock, replace duplicate ActivityKit ids on start, and reject duplicate content keys. Picture-in-picture leases best-effort exit system PiP and observe user exit; `request_overlay` docs match launch-time status. Home widgets stop reporting unrelated pins for unknown kinds, commit preferences before success, and reject dangerous URL schemes. Device-policy and Live Activities stubs validate payloads before Unavailable. Wear/watchOS hosts return errors instead of panicking on viewport kind mismatch. New Android hosts declare `supportsPictureInPicture` on MainActivity. _Owner:_ Ifiok Jr. · _Introduced in:_ [879db6b](https://github.com/leptoskit/leptoskit/commit/879db6b2334d0c5bd8519f9a26f7a3eb92fca7f0) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Add the recorder plugin: continuous microphone segments

_Owner:_ Ifiok Jr. · _Introduced in:_ [0036fe4](https://github.com/leptoskit/leptoskit/commit/0036fe4b9d010f4c568d160e88d4550b2aa5e38a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Add a `leptoskit_plugin_recorder` crate with a typed binary guest client, Swift and Kotlin handlers, and automatic native registration under the runtime name `recorder`.

It records the microphone continuously in the background as timed audio segments: AAC-LC, mono, `.m4a`, rotated at each boundary with no gap between segments, for apps that upload and transcribe each segment themselves.

`start` takes a directory inside the app's own data or cache directories and a segment length (default 300 s, clamped 5–3600 s), sample rate (default 16 kHz), AAC bitrate (default 24 kbps) and activity threshold (default −45 dBFS).

`next_segment` is a cancellable wait that returns each finished segment with its path, start time, duration, size, peak level and `active_ms` — the milliseconds of 30 ms frames above the threshold — so the app can skip uploading quiet segments without decoding them.

The plugin never deletes a delivered segment and never decides whether one is silent; the app owns both choices.

`status` reports idle, recording, interrupted (a call or Siri), silenced (Android: another app holds the microphone) or failed with a reason, plus the open segment's start time.

A small append-only journal beside the segments survives a crash: the next `start` (or a `recover` call) delivers leftover finalised files as `ended_by = recovered` segments and deletes the truncated files that cannot be read, reporting each deletion once. iOS records through an `AVAudioEngine` input tap into an AAC `AVAudioFile`, configures `.playAndRecord` with `.mixWithOthers`, `.allowBluetooth` and `.defaultToSpeaker` so the owner's music and calls keep working, closes the segment on an interruption and resumes when the system allows it, and rebuilds the tap on route changes and after a media services reset; recording can only start in the foreground, and the `audio` background mode keeps it running.

Android records `AudioRecord` PCM into a `MediaCodec` AAC encoder and `MediaMuxer` on its own thread, reports `silenced` through the audio recording callback, and requires the `background` plugin's microphone-typed foreground service for background recording — which Android 14 cannot start from `BOOT_COMPLETED`, so the owner must open the app once after a reboot.

The `background` plugin now exposes the running service's type mask so `start` can fail with a clear error instead of recording into a process the system will kill.

- **Release web builds minify the JavaScript glue, its snippets, and the chunk loader with esbuild, next to `wasm-opt`.** Export names and `import.meta` stay, so the page's imports keep working. `esbuild` comes with the development environment; a machine without it can set `bundle.wasm_opt = false` to skip both. _Owner:_ Ifiok Jr. · _Introduced in:_ [f5104c6](https://github.com/leptoskit/leptoskit/commit/f5104c6f382ac2e42b512fb160280ee8d375cb9e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Configured RPC endpoints now work for clients alongside the server configuration.** The clients previously called the compile-time defaults: the app's own client posted every call to `/rpc/<op>`, the browser's server-sent events fallback opened `/live/events` and posted frames to `/live/frames`, and the exported spec described every operation at `/rpc/<op>` however the app was configured. The spec export now carries both mounts (`rpc_path` and `live_path`, spec version 4), composes every rpc operation's route from the configured prefix — a service's spec under the service's own prefix — and the foreign and generated SDK clients call those routes and open that socket, so `leptoskit rpc generate` output follows the configuration. The app's own client follows it too: `leptoskit dev` and `leptoskit build` compile the browser and native clients with `LEPTOSKIT_RPC_PATH` and `LEPTOSKIT_RPC_LIVE_PATH` from `leptoskit.toml`, and `ClientConfig::rpc_path`/`live_path` name the mounts by hand for builds that don't go through the CLI. A service's operations keep the default mounts under the service's prefix: `[rpc].path` moves the app's own. Defaults are unchanged (`/rpc`, `/live`, legacy `/api`), as are scope lookup, auth headers, service credentials, and service origin isolation. _Owner:_ Ifiok Jr. · _Introduced in:_ [8bd1891](https://github.com/leptoskit/leptoskit/commit/8bd1891b8d987c9abe19128343e7107d706ecd88) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### `[rpc].path` and `[rpc].live_path` decide where routes serve

_Owner:_ Ifiok Jr. · _Introduced in:_ [8bd1891](https://github.com/leptoskit/leptoskit/commit/8bd1891b8d987c9abe19128343e7107d706ecd88) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`RpcConfig.path`, `live_path`, and `transports` were accepted and validated but no server read them: every app served `/rpc` and `/live` whatever the config said.

Now they decide the mounts, once, at the app's entrypoint.

The generated app reads `[rpc]` from `leptoskit.toml` and applies it: operation routes serve at `path` (with the JSON routes kept on the legacy `/api` prefix while JSON is a transport), and `Server::rpc_config` carries the resolved live mount through `Server::live`.

`Live` takes the same config, so a router built by hand mounts the socket at `live_path` — `/live` while the config stays at its defaults — with its server-sent events and frame posts right next to it.

`path` without `live_path` moves the socket to `{path}/live`; an explicit `live_path` mounts it anywhere.

`leptoskit rpc spec` exports the configured live mount, so regenerated clients open their socket where the app serves it.

Generated HTTP calls still name the compile-time `/rpc/<op>` route: keep the default `path` when generated clients call the app directly, and use a custom one behind a proxy or gateway that remounts the prefix.

#### Preserve null, empty collections and omitted arguments in generated SDK requests.

_Owner:_ Ifiok Jr. · _Introduced in:_ [51224bf](https://github.com/leptoskit/leptoskit/commit/51224bf974470ffc7ad6154c57e515f4f83556d3) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Query and form encoders now match the server's serde_qs 1.1 protocol: explicit null is a bare key and an empty collection is `key=`.

JSON and live encoders keep explicit null, and required nullable arguments in Go and Rust keep their keys.

Python optional arguments use the exported `UNSET` for omission and `None` for explicit null.

Generated Rust and CLI packages need `serde_qs` 1.1.3; update an existing package's manifest when regenerating its code.

Clients, OpenAPI, AsyncAPI and compatibility checks now follow each argument's `required` flag rather than inferring it from nullability.

Specs from `#[api]` functions mark `Option` arguments optional, because the server reads a missing key as `None`.

The spec format is now version 4; older specs still load, and their nullable arguments stay optional.

A spec written by this version needs an equally new CLI to generate clients.

In regenerated Dart clients, `Option` arguments become optional `Presence<T?>` parameters instead of required `T?` ones.

Omit them, or pass `Presence.present(value)`.

Strict diagnostics report a Go or Rust optional nullable argument only when its schema declares a default, and no longer report a Dart query/form limitation that the encoder now handles.

Mandatory SDK acceptance decodes generated HTTP requests with the server codec.

- **New apps write builder lint to match the starter screens.** `leptoskit new` now sets `[lint] markup = "builder"` with `markup_style` and `component_attribute` denied, so a fresh scaffold's builder home screen is clean under `leptoskit lint --deny-warnings`. The skill, creating guide, linting guide, and small-bundles guide match: omitted `render` still defaults to csr in the schema, but new projects keep the explicit ssr they already write. _Owner:_ Ifiok Jr. · _Introduced in:_ [5d86470](https://github.com/leptoskit/leptoskit/commit/5d86470b55f2b640a68a13c6097503dc23cfea84) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Generated servers find `LeptoskitConfig` again.** The database and auth server templates read `[rpc]` through `leptoskit::LeptoskitConfig`, which `leptoskit` exports only from `leptoskit::config` and its prelude, so a newly generated project didn't compile. They now name `leptoskit::config::LeptoskitConfig`. _Owner:_ Ifiok Jr. · _Introduced in:_ [ef5e7c5](https://github.com/leptoskit/leptoskit/commit/ef5e7c58952db616d3de126653148ae14add82a0) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Scaffold uses shared Health; skill documents web-only trim.** New apps re-export `Health` from the shared crate in the app library so `leptoskit lint --deny-warnings` no longer fails on an unused `*_shared` dependency before any RPC types are used. The coding-agent skill says there is no frontend-only `new` flag: after scaffolding, set `platforms = ["web"]` and optionally trim unused host workspace members. _Owner:_ Ifiok Jr. · _Introduced in:_ [fb5e435](https://github.com/leptoskit/leptoskit/commit/fb5e4353ff93ff3cfed5eab0a9d01997609c2bad) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **New apps pin rustc; skill matches the scaffold.** `leptoskit new` now writes a `rust-toolchain.toml` that pins the SDK channel and the `wasm32-unknown-unknown` target, so `edition = "2024"` projects build even when rustup's default toolchain is older. The coding-agent skill no longer claims the default starter uses regenerating file routes, tells agents to keep the HTML `shell` in leptos `view!` (with a line-local lint allow) when enforcing builders, and shows `#[component]` helpers returning `Element` for `.child(…)` composition. The creating guide notes the SSR default and the toolchain pin. _Owner:_ Ifiok Jr. · _Introduced in:_ [53ca740](https://github.com/leptoskit/leptoskit/commit/53ca7405fac9fb680cd7468429cf09d9b004e76e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Web-only lint skips unused hosts; drop an import.** `leptoskit lint`'s clippy pass excludes workspace host crates whose platforms are not listed in `app.platforms`, so setting `platforms = ["web"]` is enough for a green deny-warnings run without GTK or native prepare. `--db` / `--auth` scaffolds no longer put an unused `use leptos::prelude::*` in `App()`. The skill documents the platforms-based clippy skip. _Owner:_ Ifiok Jr. · _Introduced in:_ [44be954](https://github.com/leptoskit/leptoskit/commit/44be9542fedde87deb6c823b8c7f3f5ad44cc49d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Native scenes load models on the first launch

_Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Android, iOS and macOS install the scene asset reader before starting the guest.

Models queued before the first native scene view exists now load from the app bundle on a cold launch.

Generated Axum route lists also return their owned paths directly, keeping generated apps free of redundant conversion warnings.

#### Service workers and stronger extension messaging

_Owner:_ Ifiok Jr. · _Introduced in:_ [363ebad](https://github.com/leptoskit/leptoskit/commit/363ebadd2effe51d9b954c31ab0b6bcbfdc46ab8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Web apps can enable the `service-worker` feature to register a worker script, exchange messages, describe caching strategies, open Cache Storage, and manage Web Push subscriptions.

Calls return `Unavailable` outside a secure browser context.

Browser extensions gain long-lived `runtime::connect` ports (with `Background::on_connect`), storage `clear` / `keys` / `get_bytes_in_use`, and permissions `get_all` / `on_added` / `on_removed`.

The generated background worker keeps ports alive so the wasm side can post and disconnect by id.

- **SSR apps now register every file route with `leptos_axum`, and the server render reads the request URL instead of always opening on Home.** _Owner:_ Ifiok Jr. · _Introduced in:_ [363c36e](https://github.com/leptoskit/leptoskit/commit/363c36ed87c461f093d2a4c53a090ef8606f9228) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Server-rendered queries hydrate without a mismatch

_Owner:_ Ifiok Jr. · _Introduced in:_ [c451911](https://github.com/leptoskit/leptoskit/commit/c451911f920e3f81df7154ede1e9cc0bff52ff10) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A page that rendered a query on the server now hydrates as the same page in the browser.

Before, only a query's data was carried, so a query that failed on the server started from "loading" in the browser, leptos reported a hydration mismatch, and the page stopped updating.

- `QueryScope::with_ssr_errors` (and `with_error_codec`) streams a server render's error alongside the data, so the browser shows the same error first. RPC queries and paginated queries opt in, and `FnError` is now `Serialize` and `Deserialize`.
- A query seeded from the server doesn't fetch while the page hydrates. Its mount refetch — stale data in the background, or a retry after an error — starts once hydration has finished, so the first render matches the server's HTML.
- On the server, reading a query that is still loading inside `<Suspense>` holds the boundary until it settles, as a leptos resource does, so the server renders the outcome it streams.
- Streamed payloads escape `<`, `>`, `&`, and U+2028/U+2029, so data and errors can't close the `<script>` they're embedded in.

Apps using `render = "ssr"` should read queries inside `<Suspense>`; outside a boundary the server renders whatever the query holds at that moment.

New apps put their web adapter inside that boundary, including the database and sign-in scaffolds.

Existing portable apps should wrap the closure that calls `leptoskit::web::render` in the same way.

Generated browser entrypoints configure the RPC and auth clients inside the mount callback, after leptos has set up its executor and owner, so the live socket starts on the first page load.

A query observer reads `enabled` without subscribing while it binds or runs its refetch interval, so an `enabled` closure that reads another query no longer logs a reactive-tracking warning on every page.

#### A release build refuses a binaryen that breaks hydration

_Owner:_ Ifiok Jr. · _Introduced in:_ [6dfaf8f](https://github.com/leptoskit/leptoskit/commit/6dfaf8f891e3c7983a2b4e241219e3c18b7c9e04) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Binaryen 108 and 109 write every WebAssembly table export with index 0, so `wasm-opt` left a release client's `__wbindgen_externrefs` export pointing at its function table and the browser threw `RangeError: WebAssembly.Table.grow()` before any page hydrated — every route still answered `200`, so the site looked deployed and did nothing.

`leptoskit build --release` now reads `wasm-opt --version` before compiling and stops when the release is older than 110.

The error names the version it found, why those releases corrupt table exports, the binaryen 132 leptoskit tests with, and the two ways out: install a supported binaryen, or set `bundle.wasm_opt = false`.

Every path that runs `wasm-opt` — the web client's modules and a native guest — goes through the same check.

A `--version` line with no release number is warned about once and accepted, so an unrecognized line cannot stop a build that would have worked.

`leptoskit doctor` reports the binaryen it finds, and reports the same fix when it is too old.

The [installation guide](https://leptoskit.dev/docs/guide/01-installation.html#binaryen) now states the minimum and tested versions, says that Debian bookworm and Ubuntu 24.04 ship binaryen 108, and has copy-paste Docker snippets that install binaryen 132 with SHA-256 checks for amd64 and arm64 on both Debian/Ubuntu and Alpine.

- **The Windows `leptoskit` binary builds with an 8 MiB main thread stack instead of the 1 MiB Windows gives it by default, so it no longer overflows its stack before the command runs.** _Owner:_ Ifiok Jr. · _Introduced in:_ [1847222](https://github.com/leptoskit/leptoskit/commit/1847222dddb8f73fada5884ac26da64498fb3f30)

#### Accept managed registries with explicit ports

_Owner:_ Ifiok Jr. · _Introduced in:_ [b47bc2e](https://github.com/leptoskit/leptoskit/commit/b47bc2e41920c89e7382665a7fccab1c9508de9d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Managed image configuration accepts a registry hostname with a numeric port and an image repository under that registry.

Invalid ports, embedded credentials, paths in registry authorities, and tagged image repositories remain rejected.

Verified image packaging accepts `--service <infra.name>` to include Kamal’s required service label in the independently pinned image configuration.

Reusing an image checks the label along with the rest of that configuration.

Deployment accepts Docker’s null defaults for absent Podman `Cmd`, `OnBuild`, and `Volumes` inspection fields while still requiring the exact content-addressed image ID.

Non-null changes remain rejected.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_cli: the command line

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_cli` is the `leptoskit` and `lk` command: scaffold a project with `new`, run every platform at once with `dev`, then `build`, `serve`, and `test`.

It also writes routes, translations, and database migrations, generates sign-in screens and plugins, ships code push releases, uploads to the app and extension stores with `publish`, drives devices and simulators (also over MCP), and lints and formats the code.

Deployment lives here too: `infra` manages OpenTofu infrastructure, `deploy` releases a commit or rolls back, `console` hosts or connects to the self-hosted deployment service, or pairs a worker with the hosted LeptosKit app, and `verify` reproduces backend builds and checks signed deployment policies.

New projects resolve their development secrets through Monosecret, and `leptoskit dev --no-secrets` uses the existing environment.

The binary is a thin wrapper over the library, so tooling can drive the same commands directly.

### Features

#### Try native plugins written only in Rust

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #506](https://github.com/leptoskit/leptoskit/pull/506)

Set `native.experimental-rust-plugins = true` in `leptoskit.toml` to use the experimental pure-Rust `clipboard` and `haptics` plugins on iOS, macOS, and Android in place of their Swift and Kotlin versions.

Without the setting, builds keep the Swift and Kotlin versions.

A plugin of your own can do the same in its `[package.metadata.leptoskit.runtime]` tables.

With `rust-context = true`, its factory receives a `leptoskit_bridge::AppContext`, whose `platform()` lends the host's native handles: the `JavaVM` and app `Context` on Android, and the on-screen view controller on iOS and macOS.

With `rust-main-thread = true`, its calls run on the platform's UI thread, which UIKit, AppKit, and most Android UI APIs require (`App::install_main` installs such a plugin by hand).

Mark a platform's registration `experimental = true` to use it only when the setting is on.

### Fixes

- **Reserve private operation logs before launching the deployment command so a repeated operation cannot execute again when its logs already exist.** _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #516](https://github.com/leptoskit/leptoskit/pull/516)
- **Resolve deployment Git operations against the registered repository even when the CLI runs from a Git hook.** _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #516](https://github.com/leptoskit/leptoskit/pull/516)
- **Explain how to connect to the deployment service when its saved credential is missing on Unix.** _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #516](https://github.com/leptoskit/leptoskit/pull/516)
- **Paint italic text and per-edge borders on HarmonyOS.** The ArkUI host now applies `italic` and per-edge `border_widths` (`border-t`, `border-l-2`, …) the same way Android and GTK do, instead of leaving those strokes undrawn and italic upright. Deno render tests lock the Yoga frames from `grid_parity_probe` so absolute ArkUI placement stays aligned with the web HTML probe. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #539](https://github.com/leptoskit/leptoskit/pull/539)
- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
- **Run recovery SQL without reading psql startup files, so local formatting settings cannot break backup verification.** _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #516](https://github.com/leptoskit/leptoskit/pull/516)
