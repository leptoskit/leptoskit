# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Give each environment its own managed analytics tenant

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2013](https://github.com/leptoskit/leptoskit/pull/2013)

The control plane can now assign environments to a shared analytics collector on their cluster. Each environment gets its own database name, password and token, sealed for its organisation. The collector pairs as a worker with the new `analytics` role. It asks `analytics_tenants` what changed, and reports each tenant's state and event count with `report_analytics`.

The owner's collection choices, verified domains, replaced credentials and project transfers reach the collector without a deployment. A tenant stays assigned after its app drops the service, so stored events still expire. Event counts are never charged for.

No cluster runs the collector yet, so apps keep the analytics service they have today.

- **Add CMS token scopes, hosted CMS contract, and RBAC.** Add `Permission::{CmsRead, CmsDraft, CmsPublish, CmsManage}`, least-privilege API token scopes (`cms_read`, `cms_draft`, `cms_publish`), `HostedService::Cms`, and `leptoskit_cloud::cms` (`EditorialRole::{Editor, Author}`, spend-cap write-pause quotas, `_leptoskit-zone.<apex>` subdomain verification, and pinned `Source::Template` resolution). Also authorize `publish_native_release` callers before validating the release manifest payload. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1934](https://github.com/leptoskit/leptoskit/pull/1934)
- **Choose crash reporting and usage analytics per Cloud project.** Organisation owners can approve or stop each stream in project settings or apply `[cloud.analytics]` and `[cloud.crashes]` with `lk cloud project collection`. New projects suggest both choices and wait for confirmation. Existing projects stay off. Usage events expire after 90 days by default. The managed collector counts events without charging, and crash reporting stays free on every plan. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1985](https://github.com/leptoskit/leptoskit/pull/1985)

#### A project's logo from the app's own icon

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1843](https://github.com/leptoskit/leptoskit/pull/1843)

When `lk cloud deploy` or `lk cloud launch` ships a project that has no logo, the CLI now uses the app's icon as its logo once the deployment is accepted, and says so on one line: `Used assets/icon.svg as the project's logo. Change it in the project's settings.` It looks at `app.icon` or `[app.icons]`, then `[app.icons.web].favicon`, then `icon.svg`, `logo.svg`, `favicon.svg`, `apple-touch-icon.png`, `icon.png`, `logo.png` and `favicon.png` in the app's folder and its assets and public folders. A PNG from 32 pixels or an SVG of any shape is drawn whole on a clear 256-pixel square.

It never replaces a logo, and after someone removes a project's logo deploys don't bring it back until someone sets one again. An icon outside the project, over 10 MB, or one that can't be drawn is skipped, with one line saying why when it's the one `leptoskit.toml` names; an SVG never reads other files while it's drawn. Nothing about the logo fails, slows or changes a deploy, and `--json` output is the same as before.

The control plane has a new mutation, `suggest_project_picture`, which needs the `Deploy` permission (so a `deploy` token may call it) and answers `SuggestedPicture { used, project }`, and projects remember when their logo was removed. An SVG app icon that isn't square is now centred in the generated icons instead of drawn from the top-left corner.

#### Logos for projects and organisations, and profile pictures

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1791](https://github.com/leptoskit/leptoskit/pull/1791)

A project and an organisation can each have a logo in the LeptosKit Cloud console, and a person can have a profile picture. They show beside the name in the side rail, the list of organisations, the project cards, the members list, and the account button; without one, the first letter of the name shows instead, as before.

An organisation's owners change its logo under **Settings → General**, and a project's owners, admins, and developers change its logo on the project's settings page. Each person changes their own picture on their account page. Pick a PNG, JPEG, WebP, or SVG file: the console turns it into a square PNG 256 pixels across before it sends it, showing a logo whole and a photo's middle square.

The control plane keeps the pictures itself and refuses anything but a square PNG from 32 to 512 pixels a side and at most 256 KiB. `set_organization_picture`, `remove_organization_picture`, `set_project_picture`, and `remove_project_picture` change them, and `OrganizationSummary`, `ProjectSummary`, and `Member` carry a `picture` address when there is one. A person's picture belongs to their personal organisation, so it goes when that organisation stops being personal.

`OrganizationProfile` in `leptoskit_auth_ui` takes `logo(mark, field)` and `member_mark(mark)`, so an app that keeps logos itself can show its own mark in the header and the members list and its own field in place of the logo address.

#### Add platform-witnessed verifiable deployments for LeptosKit Cloud.

These are the parts: LeptosKit Cloud accepts `[cloud.verify]` but does not act on it yet, so a deploy ignores the settings:

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1800](https://github.com/leptoskit/leptoskit/pull/1800)

- `[cloud.verify]` configuration (`enabled`, `mode`, `repository`, `require_reproducible`, public-only `egress_allowlist`, `transparency_log`) with regenerated JSON schemas.
- `CloudAttestation`, `VerificationBundle`, and explicit fail-closed `CloudVerificationMachine` in `leptoskit_cloud::verify`, plus edge-owned `CloudWitnessService` and `/.well-known/leptoskit/*` witness/transparency Axum routes in `leptoskit_cloud::server::verify`.
- Signed in-toto SLSA v1 provenance generation and `--verified` / `--witness-key-file` worker build mode in `leptoskit_cloud_worker`.
- Egress CIDR allowlist `NetworkPolicy` enforcement (`allow-egress-allowlist`) and digest-pinned `verified_release_admission_policy` in `leptoskit_cloud_runtime`.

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

#### One Apple push key for all your apps

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1989](https://github.com/leptoskit/leptoskit/pull/1989)

An organization on LeptosKit Cloud can store its Apple push key once:

```sh
lk cloud notifications apple-key set --team-id DEF4567890 --key-id ABC1234567 < AuthKey_ABC1234567.p8
```

Each of its apps that sets `LEPTOSKIT_NOTIFICATIONS_APNS_TOPIC` and no key of its own is then pushed with it. An app that names another Apple team isn't, and no other organization ever is. The key is encrypted and can't be read back. Only an owner or an admin can set it. A script needs an API token with the new `shared_keys` scope, which does nothing else.

The notifications service now also accepts an APNs key that lost its line breaks, as a one-line secret field leaves it.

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

#### Add Trust Score (`lk verify score`), endpoints, and MCP tool

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1873](https://github.com/leptoskit/leptoskit/pull/1873)

Added a deterministic, fail-closed, anti-gaming 100-point Trust Score (`TrustScoreMachine` and `TrustScoreReport`) across four pillars (Codebase Auditability & Honesty, Verifiable Routes/Contracts/Hardening, Reproducible Supply Chain & Transparency, and Deployment & Runtime Attestation) with major boosts for verifiable routes and `LeptosKit` Cloud `[cloud.verify]` deployments:

- `leptoskit_codepush::verify::trust_score`: `wasm32`-compatible `TrustScoreMachine`, 100-point rubric, anti-gaming penalties/caps (`capability_mismatch`, `response_cloaking`, live verification failure, inflated remote `trust-score.json`), and prioritized `UpgradeRecommendation` steps.
- `leptoskit_axum::verification`: `VerificationAssets::with_trust_score` / `.with_trust_score_file` serving `/.well-known/leptoskit/trust-score.json` tagged `self_reported`.
- `leptoskit_cloud::server::verify`: `CloudWitnessService::set_origin_trust_score` and edge-owned `/.well-known/leptoskit/trust-score.json` tagged `platform_witnessed`.
- `leptoskit_cli`: `lk verify score [PATH]` (offline + live `--origin`, `--cloud-witness-key`, `--write-artifact`, `--min-score`, `--json`) and `verify_trust_score` in `lk mcp`.

#### Web push needs no keys on LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1957](https://github.com/leptoskit/leptoskit/pull/1957)

Each environment with hosted notifications now gets a Web Push key pair of its own when it deploys. You no longer generate one or set any `LEPTOSKIT_NOTIFICATIONS_WEB_PUSH_*` variables, and a pair you already set is still used.

- `browser::EnrollOptions::from_service()` asks the notifications service which public key to subscribe with, wherever the service runs. The new `web_push_key` query answers the same to your server.
- On LeptosKit Cloud, a push provider that is only half set up turns off that provider alone. The inbox and the other providers keep working, and `lk cloud notifications` says what is missing. Before, the whole service stopped for that environment.
- A service you run yourself still refuses to start when a provider is half set up. Its message about `LEPTOSKIT_NOTIFICATIONS_APNS_ENVIRONMENT` no longer repeats the value.
- `PushConfig::each_from_vars` and `PushRuntime::build_each` read each provider on its own, for a host that serves many apps.

### Fixes

#### CodePush caching and Cloud bandwidth and scrape perf

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1902](https://github.com/leptoskit/leptoskit/pull/1902)

Cuts bandwidth, round-trips, redundant I/O, and database query fan-out across CodePush update delivery and LeptosKit Cloud control plane, console, runtime, and worker components:

- **`leptoskit_codepush`**: Switches `index.json` to compact JSON with strong SHA-256 `ETag` / `If-None-Match` `304 Not Modified` responses, precompressed `.br`/`.gz` serving, and isolated metadata-poll vs binary-download concurrency limits; adds conditional `304` polling, persistent `ureq::Agent` reuse, bounded gzip decoding, `(len, mtime)` verified-bundle poll caching, and single-pass verification on clients; advertises `delta_bases` to skip wasted 404 delta probes, caches `ReleaseStore` metadata in memory, and uses `Bucket::head` for publish deduplication.
- **`leptoskit_cloud` and `leptoskit_cloud_app`**: Mounts `leptoskit_axum::compression_layer()` on the control-plane and console SSR routers, enables `reqwest` Brotli/Gzip decompression, gzip-compresses S3 log chunks with backward-compatible magic-byte decoding and 16-way concurrent S3 `PUT`/`GET`/`DELETE`, replaces N+1 queries across operator/token/billing/cluster endpoints with batched `in_list` lookups and aggregate/projected archive totals, and adds `ETag`/`304`/`Cache-Control` caching to `/.well-known/leptoskit-cloud` and OCI manifest responses.
- **`leptoskit_cloud_runtime` and `leptoskit_cloud_worker`**: Adds tick-scoped singleflight Prometheus and kubelet scrape caching so cluster-wide metrics are fetched and parsed once per tick instead of once per environment, parallelizes K8s `observe_inner` `LIST` calls and pod log reads while reusing observed pods, enables `reqwest` Brotli/Gzip decompression, and parallelizes S3 backup inspection and pruning.

#### Sign-in emails in your app's look

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1822](https://github.com/leptoskit/leptoskit/pull/1822)

`.email_brand(brand)` on the `AuthBuilder` puts your name, colors, logo and footer on every email that sign-in sends. Without it they have the same layout in black and white. An app with its own `email_renderer` keeps the emails it writes.

The sign-in code is no longer in the subject or in the line an inbox shows after it, because a locked phone shows both. If your tests read the code from the end of the subject, use the new `mail.code()`, which finds it wherever it is. A custom `EmailRenderer` gets the new look for the emails it leaves to their defaults: `confirm_email_code`, `new_device_code`, `domain_code`, `organization_invitation` and `setup_link`. The first three no longer have their code in the subject.

LeptosKit Cloud's notice of a new sign-in now sets its advice apart, as its other notices do.

#### Show optional setup for Cloud users and organisations

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1783](https://github.com/leptoskit/leptoskit/pull/1783)

The Cloud console's App users and App orgs pages and the overview's App users card now explain how to turn on `[auth]` and `leptoskit`'s `auth-platform` feature when a hosted app's live release doesn't take the cloud's calls, instead of showing a red load error. The app keeps running normally, and the pages show no user or organisation controls until the feature is enabled.

Genuine authorization failures, outages and empty lists stay visible, and the control plane keeps them distinct from `platform_unavailable`.

- **Speed up verification auditing, crypto, and live checks.** Fuses parallel directory walking with per-file auditing in `leptoskit_lint`, adds an ASCII SIMD pre-filter with localized escape decoding, and introduces a zero-allocation Rust lexical `unsafe` counter that skips full `syn` parsing on `unsafe`-only files with automatic fallback. Eliminates intermediate heap allocations across `leptoskit_codepush` Merkle proof verification, manifest digesting, and HTTP receipts, uses zero-copy `HeaderValue` transfer in `leptoskit_axum` and zero-allocation `HashMap` origin lookups in `leptoskit_cloud`, collapses `lk verify live` into two network RTTs, and overlaps local workspace auditing with remote live probes in `lk verify score`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1893](https://github.com/leptoskit/leptoskit/pull/1893)
- **Speed up full-stack verification and auditing.** `MerkleLog` now maintains an aligned power-of-two subtree cache so root hashes, inclusion proofs, and consistency proofs run in O(log N) time with wire-identical serialization. `leptoskit_lint::audit_project` and `audit_project_with_signals` parallelize Rust file scanning with Rayon, combine anti-obfuscation and `unsafe` walks, and use a sound pre-filter with single-pass Trust Score signal collection. `leptoskit_axum` and `leptoskit_cloud` serve verification endpoints as pre-serialized zero-copy `Bytes`, and `lk verify live`, `lk verify score`, and bundle hashing parallelize independent HTTP fetches and SHA-256/SHA-384 hashing. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1885](https://github.com/leptoskit/leptoskit/pull/1885)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

- **Add generated app assets to source archives.** `archive::pack_with_app_assets` adds explicit in-memory, non-executable files relative to an app directory to a deterministic source archive without reading them from disk. Generated paths follow the archive's path, secret, ignore, always-excluded, collision, and size rules, and the legacy pack functions produce unchanged archives. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1502](https://github.com/leptoskit/leptoskit/pull/1502)

#### Redesign the Cloud console

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1545](https://github.com/leptoskit/leptoskit/pull/1545)

Every screen of the Cloud console has a new layout, from sign-in and first run to projects, environments, deployments, billing, settings and the operator page. Each page leads with what is happening now and what to do about it, commands and codes copy with one press, and a refusal says which field to change or how to make room.

- Phones reach every page. Forms, rows and menus fit from 320px, and controls are at least 44px tall.
- Keyboards and screen readers get one rule for focus everywhere: a refused form takes you to the field that is wrong, and a finished action says what it did.
- The operator page sets organisation limits and edits plans and prices beside invites, the waitlist and plan grants.
- Cloud's emails have a new layout in light and dark, with plain text that says the same thing.
- An environment stopped for being over its plan's limits starts again as soon as its scale fits the plan. Before, it stayed stopped until the plan changed.
- Messages about spend caps and plan limits say who can change them, and tell each role only what it can do itself.

#### Deploy apps that use PostGIS or pgvector to LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1621](https://github.com/leptoskit/leptoskit/pull/1621)

An app whose migrations run `CREATE EXTENSION IF NOT EXISTS postgis`, `vector` or `pgrouting` now deploys to LeptosKit Cloud without help from the cluster's operator, on a cluster whose Postgres image has them. Only a superuser may create these extensions, so the first migration used to fail.

`lk cloud deploy` reads the extensions from `[db].migrations`, and the cluster worker creates them as the administrator before the app starts. They go in a schema named `extensions` that the app's role can use but not change, on the database's search path. An extension that was added by hand stays where it is.

Backups of such a database can be restored too. `lk cloud db restore` used to fail on the extension, and now creates it in the new copy first.

#### Edit Cloud plans and grant individual limit exceptions

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1507](https://github.com/leptoskit/leptoskit/pull/1507)

Operators can edit plan prices, included usage, meter rates and limits in the Cloud console. Give one personal organisation unlimited projects while it stays on Hobby, or clear the exception to follow the plan again. Saved settings survive restarts. Run the Cloud migrations before upgrading.

#### Move a Cloud project to another organisation

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1562](https://github.com/leptoskit/leptoskit/pull/1562)

`lk cloud project transfer notes --to acme --confirm notes` moves a project, such as one of your own, to another organisation where you may make projects.

- Everything in it moves too: environments, secrets, databases and their backups, domains, notifications and history. What it runs keeps running at the same addresses, and nothing restarts.
- The new organisation's roles decide who can see it. The roles people had on the project and the API tokens bound to it stop working.
- What it uses from then on is on the new organisation's bill.
- It's refused while a deployment or backup is under way, and when the project doesn't fit the new organisation's plan. `--slug` gives it another slug when its own is taken there.
- The command also changes the link in the folder's `leptoskit.toml`.

Run the Cloud migrations before upgrading.

- **Put the live version back after a failed release.** A release that never becomes ready is now followed by one that applies the live deployment again. Before, the failed version stayed the one the cluster was told to run, so an app that slept and woke, or whose pod moved to another node, came back on it, and an app with a volume stayed down until the next deployment. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1528](https://github.com/leptoskit/leptoskit/pull/1528)

#### Give people roles on single Cloud projects

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1561](https://github.com/leptoskit/leptoskit/pull/1561)

Someone in an organisation can now have a role on one project: admin, developer or viewer. It adds to their role in the organisation, and the stronger of the two counts.

- The new contributor role is for people from outside the team. A contributor sees only the projects they're given, and not who else is in the organisation.
- `lk cloud project access` lists who can see a project and why. `lk cloud project grant <email> --role developer` gives someone a role on it, and `lk cloud project revoke <email>` takes it back. `lk cloud org access` lists every such role in an organisation.
- `lk cloud org invite acme cy@example.com --role contributor --on web:developer` invites someone to the projects they're for. The email names them.
- A project's admins say who works on it, without being admins of the organisation.
- Each request now finds out what its caller may do with one database query. It took up to four before.

Run the Cloud migrations before upgrading.

#### Let Cloud store app images itself

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1560](https://github.com/leptoskit/leptoskit/pull/1560)

LeptosKit Cloud now stores the images of your apps itself, in place of a separate image registry. A new project can be deployed as soon as it exists. Before, its first deployment failed with `403 Forbidden` when the cluster's registry didn't know the project, and only someone with access to the cluster could fix that.

The build worker hands each image over to the control plane, layer by layer and without a registry login, and sends only the layers the project doesn't have. A cluster pulls the image from the control plane's own address with a login that opens that project's images and nothing else.

**For operators:** a control plane that names the platform's Zot in `LEPTOSKIT_CLOUD_REGISTRY` switches when it is updated, with no change to its settings. Update the control plane, then the cluster worker, then the build worker: builds wait for a worker that can hand images over. Apps keep pulling the image they run from Zot until they are deployed again.

- To keep pushing to a registry of your own, set `LEPTOSKIT_CLOUD_IMAGES=registry`. A registry outside the cluster is still used without it.
- In the platform's configuration, `[registry] kind = "cloud"` runs no registry. Keep `kind = "zot"` until every environment has been deployed again.
- `ControlConfig::registry` is now an `Option`: `None` has the control plane store images.
- A build command of your own finds `image_layout` in its input: write the image there as an OCI layout and push nothing.
- Deploy every environment again before you remove a key from `LEPTOSKIT_CLOUD_VAULT_KEYS`, as its image login comes from the newest one.

#### Per-environment Test & Seeding MCP for LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1612](https://github.com/leptoskit/leptoskit/pull/1612)

LeptosKit Cloud deployments now provide a dedicated, per-environment Streamable HTTP MCP (`2026-07-28`) endpoint (`/api/{org}/{project}/{env}/test-mcp`) so AI agents and QA teams can create synthetic test users, sign in via one-time browser links or short-lived bearer tokens, read intercepted verification emails, seed backdated historical data with typed `#[mcp::fixture]` handlers, call app RPCs under real row-level security, and clean up entire test runs—while strictly isolating real customer accounts and keeping production locked behind a three-key defense.

- **`leptoskit_db`:** Added `Id::at(Timestamp)` for backdated UUIDv7 primary keys and `insert_row` / `insert_rows` for seeding rows with explicit IDs.
- **`leptoskit_config`:** Added `[cloud.test_mcp]`, `[cloud.test_mcp.production]`, and non-production `[cloud.environments.<name>].test_mcp` configuration with updated JSON schemas.
- **`leptoskit_auth`:** Added `auth.test_accounts` synthetic-user tracking, `Purpose::TestSignIn` one-time sign-in links (`/auth/test-sign-in`), in-memory `TestInterceptMailer` / `TestMailbox` isolation, fail-closed `TestEnvironmentKind` detection from `LEPTOSKIT_ENVIRONMENT_KIND`, and `/auth/test/*` platform endpoints that refuse real accounts (`403 not_synthetic_account`).
- **`leptoskit_mcp` & `leptoskit_mcp_macros`:** Added `#[mcp::fixture(canary = ..., environments = [...])]`, `FixtureCx` (`create_user`, `require_synthetic`, `backdate_days`/`backdate_hours`, `id_at`, `insert_row`/`insert_rows`, `as_synthetic`), and `TestHarness` (`/_leptoskit/test/*`).
- **`leptoskit_cloud`, `leptoskit_cli` & `leptoskit_cloud_app`:** Added `LEPTOSKIT_ENVIRONMENT_KIND` release injection, environment-bound `test_data` / `test_canary` API tokens, per-environment `EnvironmentTestPolicy` (`Disabled`, `Enabled`, time-boxed `Window`, bounded `Canary`) requiring Owner/Admin fresh-MFA on `Production`, the Streamable HTTP Test MCP server, `lk cloud test {status, enable, disable, token create, mcp-config}`, read-only `cloud_test_status` in `lk mcp`, and the Console UI Test & Seeding MCP card.

#### Make and remove previews with a deploy token

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1677](https://github.com/leptoskit/leptoskit/pull/1677)

`prepare_preview` makes a preview environment, or finds it, and gives it the variables and secrets of another environment that it doesn't have. It never copies production's, or what signs in to the app stores. `remove_preview` deletes a preview. Both need what a deployment needs, so a CI token with the `deploy` scope can run previews. Deleting any other environment still needs the `admin` scope.

The control plane also serves a code to scan for each environment, at `/_leptoskit/codes/<hostname>.svg`, so that a comment on a pull request can show one.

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

### Fixes

- **Retry failed Cloud environment resumes.** Cloud keeps a spend-cap or plan-limit suspension recorded until the live release is ready. If a wake fails, the next sweep checks both limits before trying again. Repeated failures delay further attempts by 15 minutes. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1491](https://github.com/leptoskit/leptoskit/pull/1491)
- **Match Cloud to Skribble's Notebook look.** The Cloud console and the emails it sends now use the same colours and lettering as the website and docs: white paper, indigo ink, a brighter yellow for the main button, and Skribble Noto for everything you read. In the dark appearance the console is a deep indigo. Lines have three weights, so cards, controls and the main action are easier to tell apart. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1542](https://github.com/leptoskit/leptoskit/pull/1542)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_cloud` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

- **An archive can no longer inflate past the byte limits.** Unpacking a source archive counted the limits only against the file entries it yielded, so a hand-built archive could hide its size where no entry was counted: in a directory's declared payload, in a PAX record that overrides a header's size, in a GNU long-link header `tar` buffers whole, and in the decompressed stream itself, which a few kilobytes of compressed bytes could inflate to gigabytes of. The unpacker now bounds the whole decompressed stream to the limits plus what headers can add, counts directory and symlink payloads toward the per-file and total byte limits, reads entry sizes from PAX records when one overrides the header, and refuses a symlink target of 4,096 or more bytes instead of failing with the operating system's name-too-long error. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1265](https://github.com/leptoskit/leptoskit/pull/1265)

#### People can delete their Cloud account

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1229](https://github.com/leptoskit/leptoskit/pull/1229)

The console's Security page now offers **Delete account**.

The control plane deletes the person's own organisations along with the account, once those have no projects and no subscription that will charge again.

It takes them out of organisations other people stay in, stopping their tokens and the invitations they sent there, and takes away their operator role.

Some things have to be dealt with first: being the only owner of a team others are in, an organisation that still has projects or a renewing subscription, or being this cloud's only operator.

When any of these remain, nothing is deleted, and one sentence names all of them.

Once the account is gone, the browser loads a fresh sign-in page.

`leptoskit_auth_ui`'s `Account` gains `on_deleted`, which says where to go once the account is gone.

Its alerts and notices now wrap a long message inside their box instead of cutting it off.

#### Make Stripe usage export exactly-once and report charges

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1329](https://github.com/leptoskit/leptoskit/pull/1329) · _Closed issues:_ [#1158](https://github.com/leptoskit/leptoskit/issues/1158)

Stripe Billing Meter Events are now persisted to `pending_meter_exports` before calling Stripe and retried with the exact same idempotency identifier, delta, and timestamp until confirmed, preventing lost acknowledgements from double-billing.

Failed exports and start-up reconciliation holds (`subscription_reconcile_holds`) are stored in the database and carry their original month in `pending_export_periods`, so UTC midnight rollovers clamp timestamps inside the closed month and standby leaders honor holds across handoffs.

`UsageBill` adds `recorded_overage` and `estimated` so the `usage` report shows recorded Stripe exports (including pre-grant R2 overage) and Solana collection receipts, keeps cap usage in `over` without billing unbillable plans (`hobby`, grant months, or fixed-allowance subscriptions) into `total`, and labels recomputed amounts as estimates.

SQLite and Postgres migrations include a forward repair backfilling `grant_months` from `plan_grants.created_at`.

#### Name build caches and collections by organisation ID

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1138](https://github.com/leptoskit/leptoskit/pull/1138)

A build worker's caches are now named by the organisation's and project's IDs instead of their slugs: the folder that holds Cargo, sccache and BuildKit state (`tenants/org_<id>/project_<id>`), the remote S3 cache, and the fallback Dockerfile's cache mounts.

A slug can be given up and taken by another organisation, and a cache named by it would have handed the new holder the last one's compiled output and private checkouts.

`claim` sends the IDs with every build and publish as `tenant`, read from the job's row, so a build queued before a slug changed is named the same as one queued after.

A job from a control plane that sends no IDs is still named by its slugs, apart from any ID's.

The upgrade costs each project one cold build on each worker; the caches named by slugs expire as any unused cache does, after 7 idle days by default.

Solana collection is now settled against the organisation ID a quote names.

`reserve_solana_collection` and `record_solana_collection` take `organization_id` in place of the `organization` slug, and `lk cloud operator solana collect` sends it, so a slug that changes hands between quoting and recording never moves a payment to another organisation.

- **Cloud's devices show where they are.** `LEPTOSKIT_CLOUD_LOCATION_HEADERS` tells the control plane which headers the edge in front of it says a request's city and country in: `cloudflare`, `vercel`, `cloudfront`, or two headers' names such as `x-geo-city,x-geo-country`. The account page's devices then show a place beside their address. `ControlConfig` gains `location_headers`, which `leptoskit_auth`'s `AuthBuilder::locate` reads. Set it only behind an edge that always sets those headers. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1228](https://github.com/leptoskit/leptoskit/pull/1228)

#### Support monorepo contexts, Dockerfiles, and services

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1458](https://github.com/leptoskit/leptoskit/pull/1458)

- Add optional `[cloud] context` and `[cloud] dockerfile` settings to `leptoskit.toml`, automatic Cargo workspace root detection for nested workspace crates, and app-scoped `.leptoskitignore` merging (`archive::pack_with_app_ignore`) when packing from a parent build context.
- Detect `rust-toolchain.toml` / `rust-toolchain` channels and propagate `[serve] port`, `app_dir`, `dockerfile`, and `toolchain` in `AppFacts` to control-plane build jobs and `leptoskit-cloud-worker build-app`.
- Add `[services.<name>] share_database = true` so `first-party` companion services can share the app's managed Postgres database (`DATABASE_URL` and pool cap `LEPTOSKIT_DB_MAX_CONNECTIONS`).
- Propagate per-service `env`, custom public `routes`, `port`, and `/app/services/<name>` commands into `ReleaseSpec`, along with cloud-managed `PORT`, `LEPTOSKIT_PUBLIC_ORIGIN`, `LEPTOSKIT_SERVICE_NAME`, `LEPTOSKIT_SERVICE_ADDR`, `LEPTOSKIT_APP_URL`, and `LEPTOSKIT_SERVICE_<NAME>_URL` variables.
- Validate `[cloud]` configuration, project slug collisions, and custom domain collisions across workspace apps in `lk workspace check` and report `cloud_project` in `lk workspace explain`.

#### Cloud organisations get single sign-on and directory sync

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1335](https://github.com/leptoskit/leptoskit/pull/1335)

Each organisation has a settings page in the console, `/<org>/settings/organization`, with an **Organisation** item in the rail.

It is leptoskit's drop-in organization page in the console's look: the name and slug, verified domains, single sign-on over OpenID Connect or SAML, directory sync over SCIM, a setup link for the organisation's IT admin, leaving, and deleting, then the members, their roles, requests to join, and invitations.

Each person sees and changes what their role lets them.

An invitation's link opens `/organizations/join?invitation=…`, and a setup link opens `/organizations/setup?setup=…`, each after signing in.

Invitations sent with `lk cloud` link there too, and those sent from the settings page are the cloud's own branded mail.

The control plane turns on auth's organization routes for these, with the cloud's rules on top:

- only the console's Organisations page and `lk cloud org create` make an organisation;
- only an owner renames one, to a slug the console can route, and not while a deployment is under way;
- one is deleted only after its projects and any subscription that would charge again, and someone's own organisation only with their account;
- joining, by invitation, a verified domain, single sign-on, or a directory, lets someone into an invite-only cloud;
- someone who leaves or is removed takes their API tokens and their invitations with them, and someone whose role drops takes the invitations they could no longer send.

Each change is in the audit log, by the system when an identity provider or a directory made it.

#### Cloud's organisations live in auth's tables

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1334](https://github.com/leptoskit/leptoskit/pull/1334)

An organisation's slug, name, and who is in it with what role are now auth's rows (`auth.organizations`, `auth.memberships`, and `auth.invitations`), so single sign-on, directory sync, verified domains, and setup links can work on them.

What only the cloud knows about each, its plan and whose personal organisation it is, is in the new `tenants` table, with the same ID, and every table that names an organisation points at `auth.organizations`.

A viewer is auth's built-in `member`.

The cloud makes its own checks and reads and writes auth's tables as the system, in the request's transaction.

The operations answer as before.

One migration for each dialect copies the rows.

A membership whose account has gone, and an invitation to an address auth wouldn't keep, are left behind.

An invitation whose inviter has gone keeps no inviter.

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

#### A control plane starts priced, or says so

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1267](https://github.com/leptoskit/leptoskit/pull/1267)

A control plane with no price catalogue used to start anyway, and then nothing capped or limited an organisation: no plan limits, no spend cap, no sweeper suspension.

The platform generator's generated deployments had this hole out of the box, because they mounted no catalogue.

Three things changed:

- `leptoskit-cloud-control serve` refuses to start without a price catalogue (`LEPTOSKIT_CLOUD_PRICE_CATALOGUE`). Only `serve --dev` can run without one, and only with `LEPTOSKIT_CLOUD_ALLOW_UNPRICED=true` written beside it: the control plane then prints a line saying it runs unpriced.
- An organisation whose plan the catalogue doesn't have — one whose plan was dropped since it moved onto it — is refused instead of unlimited: it makes no new project or domain, deploys nothing, its hosted pushes stop, and the sweeper puts what it runs to sleep, until its plan returns or it moves to a priced one. Its usage is still counted and shown. (A `--dev` control plane running unpriced by its operator's opt-in keeps letting everything through, as before.)
- The platform generator's `[control_plane]` gained `price_catalogue`: the operator's catalogue as JSON. Without it, the shipped catalogue is mounted read-only into the control plane and given to it as `LEPTOSKIT_CLOUD_PRICE_CATALOGUE`, so a generated deployment can no longer boot uncapped.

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

#### Cloud reaches an app's users through its own auth

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1366](https://github.com/leptoskit/leptoskit/pull/1366)

Each release LeptosKit Cloud makes now sets `LEPTOSKIT_PLATFORM_ISSUER` (the cloud's issuer), `LEPTOSKIT_PLATFORM_AUDIENCE` (the environment's ID) and `LEPTOSKIT_PLATFORM_NAME` ("LeptosKit Cloud"), so an app built with `leptoskit`'s `auth-platform` feature trusts the cloud on its `/auth/operator` routes.

The control plane serves `/api/<organization>/<project>/<environment>/operator/…` (`leptoskit_cloud::users::operator_routes`), which `leptoskit_auth_ui`'s operator screens take as their `.routes(…)`.

It passes each call on to the environment's own `/auth/operator` routes with a token it signs for that environment, that one operation and the person, which lasts two minutes and works once.

Before that it checks the person's role with four new permissions: `view_users` and `manage_users` for owners, admins and developers, and `manage_production_users` and `delete_users` for owners and admins.

A change needs a sign-in or step-up within the last five minutes, and signing in as someone in production needs a reason (`ImpersonationReason`).

The audit log keeps each change, by account or organization ID, and nothing the app answers is stored.

Its own refusals are `leptoskit_auth` error responses: `not_shipped`, `platform_unavailable`, `app_unavailable`, `reason_required` and `invalid_reason`.

`Idp::sign_jwt` signs claims of the app's own with the provider's current ES256 key, the one its JWKS publishes.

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

#### A CLI can ask for a recent sign-in

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1384](https://github.com/leptoskit/leptoskit/pull/1384)

A device that signs in with the device flow can now ask for a recent sign-in, as an app can at `/oauth/authorize`, so a CLI can do what needs one.

- `POST /oauth/device_authorization` takes `max_age`, in seconds. Approving with an older proof answers `step_up_required`, or `reauthenticate` for someone with no second factor, until the person confirms it's them; any proof given after the device asked counts, so `max_age=0` asks for a new one every time. The tokens' `auth_time` is when the person last proved who they are, a step-up included. `Idp::authorize_device` takes the `max_age`, and the device codes table gains a column for it.
- `leptoskit_auth_ui`'s `DeviceCode` asks the person to confirm it's them, or to sign in again, then approves. `ConfirmItsYou` is the same dialog for an app's own screens.
- `lk cloud login --fresh` asks for one, and LeptosKit Cloud's device page asks the person to confirm it's them before approving it. Changes that need a recent sign-in, such as changing an app's users, then work from the CLI for five minutes.

### Fixes

#### Add, confirm, and manage email addresses

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1196](https://github.com/leptoskit/leptoskit/pull/1196)

Signed-in people can now add more email addresses, each confirmed with a code sent to it, choose which one gets the account's mail, and remove one.

`Auth::emails`, `add_email`, `confirm_email`, `make_email_primary`, and `remove_email` do it on the server, under `GET`/`POST /auth/emails`, `/auth/emails/confirm`, `/auth/emails/primary`, and `/auth/emails/remove`; the client has the `use_emails()` query and the `add_email()`, `confirm_email()`, `make_email_primary()`, and `remove_email()` mutations, the same on every platform.

Changes need a recent sign-in or step-up, and the primary address hears about each one.

Confirming an address another account already has offers to merge that account (`EmailConfirmed::Merge`), since whoever receives its mail can sign in to it anyway; where emailed codes don't sign in, it answers `email_in_use`.

`EmailRenderer` gains `confirm_email_code`, which renders the built-in email unless you override it.

The `auth` pack's `challenges.purpose` and `events.kind` columns take new values (`add_email`; `email_added`, `email_removed`, `primary_email_changed`), so apps generate a migration with `lk db migration create`.

LeptosKit Cloud's migrations are included.

#### Password managers save passkeys after password sign-ins

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1251](https://github.com/leptoskit/leptoskit/pull/1251)

After someone signs in with a password, and its second step when the account has one, the browser client asks the password manager to save a passkey quietly with WebAuthn conditional create.

Google Password Manager in Chrome and Apple Passwords in Safari 18 and later do, so the next sign-in can use the passkey instead.

- `POST /auth/passkey/upgrade/options` and `POST /auth/passkey/upgrade` (`Auth::begin_passkey_upgrade`, `Auth::finish_passkey_upgrade`) take the saved passkey for a session signed in within ten minutes. The passkey is named like any other and the account is emailed.
- Nobody confirms a passkey saved this way, so `Passkey::automatic` and `PasskeyInfo::automatic` mark it, and it turns on no two-step verification and brings no recovery codes until the person adds an authenticator or a passkey themselves. Signing in with it still checks the person, at `aal2`.
- `[auth] automatic_passkeys = false` (or `AuthBuilder::automatic_passkeys(false)`) turns it off; the routes then answer `unsupported`.
- The drop-in Security screen and the generated one say "Saved by your password manager" beside such a passkey.

The auth tables gain `auth_passkeys.automatic`: run `lk db migration create` in apps with their own migrations.

#### The person chooses which second factor comes first

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1245](https://github.com/leptoskit/leptoskit/pull/1245)

An account with both a passkey and an authenticator app can choose which the second step of signing in, and step-up, ask for first.

A passkey comes first until they choose, since it can't be phished.

`Auth::set_default_factor`, `POST /auth/mfa/default` and the client's `set_default_factor()` take `Factor::Totp` or `Factor::Passkey`; a factor the account doesn't have, or recovery codes, answer `unavailable_factor`.

`MfaStatus::default_factor` says which comes first, and the second step's factors list it first.

Accounts gain a nullable `default_factor` column, so apps need a migration.

In `leptoskit_auth_ui`, two-step verification on `Account`'s Security page lists the passkeys beside the authenticator app, marks the first one "Default", and offers "Make default" on the other.

`SignIn`, `SecondStep` and "Confirm it's you" start with a passkey on its own when it comes first, with the codes behind "Use another method", and with the code field when the app does.

LeptosKit Cloud's control plane gets the migration.

#### Organizations sync their people over SCIM 2.0

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1303](https://github.com/leptoskit/leptoskit/pull/1303)

With `leptoskit_auth`'s new `scim` feature (`auth-scim` in `leptoskit`), an organization's identity provider, such as Okta or Entra ID, adds its people, changes them, and turns them off over SCIM 2.0.

Someone with `sso:manage` reads `Auth::organization_directory` for the base URL, `/auth/scim/{organization}/v2`, and makes a bearer token with `Auth::create_directory_token` after a fresh sign-in.

The token starts with `lkscim_`, is shown once, and replaces the older one at once; `Auth::remove_directory` turns sync off.

The routes are `GET` and `DELETE /auth/organizations/{id}/directory` and `POST /auth/organizations/{id}/directory/token`.

The endpoint serves discovery and `Users`: pages with `eq` filters, create, read, `PUT`, `PATCH` (with Entra ID's capitalised ops and string booleans), and `DELETE`.

`Groups` lists none and refuses changes with `501`.

`Auth::scim` answers a `ScimRequest` for servers on other frameworks.

Active users at the organization's DNS-proven domains are joined to the account with the address, or a new one, and join with the default role.

Turning a user off disables an account the organization manages and ends its sessions, keeping its role for when it's turned back on; any other account leaves the organization, never its last owner.

Two tables, `auth.scim_directories` and `auth.scim_users`, and four event kinds come with it: run the new migration.

#### Operators act on accounts, and can sign in as one

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1259](https://github.com/leptoskit/leptoskit/pull/1259)

`Auth::operator` gives anyone with one of the new `[auth] operator_roles` (`["admin"]` by default, read through the app's `Roles` hook) an `Operator`, for support staff and the admin's Users area.

It searches accounts by part of an address or by ID, shows an account's overview (addresses, factors, passkeys, connected accounts, wallets, devices with places, and recent activity), and disables with a reason and an optional end, enables, unlocks, resets two-step verification, deletes, or signs in as the account.

Changes need the operator's step-up, or sign-in, within the last five minutes (`OPERATOR_WINDOW`), never touch an operator's account (`AuthError::OperatorRefused`, `operator_refused`), and record the operator on the audit trail as `events.actor_id`; the owner's activity marks them `by_operator`, and the drop-in Security screen says "By support" beside them.

The same actions are `/auth/operator/*` routes; an access token from `leptoskit_idp` reaches them only with the `operate` scope (`OPERATE_SCOPE`).

Signing in as someone takes a one-time link, good for a minute in the operator's own signed-in browser, and starts an hour-long session (`IMPERSONATION_LIFETIME`) that `GET /auth/session` reports as `impersonated`, that names the operator on every event, and that can't change how the account signs in or delete it.

A disabled account's `disabled_until` lets it in again by itself.

Auth tables gain `accounts.disabled_reason`, `accounts.disabled_until`, `sessions.impersonator_id`, and `events.actor_id`, with new event kinds `disabled`, `enabled`, and `impersonated`: run `lk db migration create` in apps with their own migrations.

LeptosKit Cloud has its migration.

#### Verified domains: people at a company join its organization

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1271](https://github.com/leptoskit/leptoskit/pull/1271)

An organization can claim the email domain its people use, such as `acme.com`.

Someone with the new `domains:manage` permission (owners and admins) adds it with `Auth::add_organization_domain` or `POST /auth/organizations/{id}/domains`, and proves it by an address there: one already confirmed on their account, or a code `send_domain_code` emails to one (`EmailRenderer::domain_code`) and `confirm_domain` takes.

Or they prove the organization controls the domain with a DNS `TXT` record (`DomainInfo::record`, `check_domain_record`), read over DNS-over-HTTPS from Cloudflare's resolver unless `[auth.organizations] dns_resolver` names another; `AuthBuilder::domain_records` (`DomainRecords`, `DnsOverHttps`) reads records another way.

Public email domains, such as `gmail.com`, and throwaway ones can't be claimed.

Each proven domain's `DomainEnrollment` says what people with a confirmed address there may do: nothing more (`manual`, the default), join at once with the default role (`automatic_invitation`), or ask to join (`automatic_suggestion`), which someone with `members:manage` accepts or declines.

`GET /auth/organizations/suggestions` lists what a person may join, `POST /auth/organizations/{id}/join` joins or asks (`JoinOutcome`), and `GET /auth/organizations/{id}/requests` lists the requests.

Someone declined or removed isn't offered the organization again by its domains until an invitation.

Several organizations may have one domain, but once one proves it by DNS only its enrollment applies, and the latest DNS proof wins.

The client has a query or a change for each: `organization_domains()`, `membership_requests()`, `organization_suggestions()`, `add_domain()`, `remove_domain()`, `set_domain_enrollment()`, `send_domain_code()`, `confirm_domain()`, `check_domain_record()`, `join_organization()`, `accept_membership_request()`, and `decline_membership_request()`.

Auth tables gain `organization_domains` and `membership_requests`, with event kinds for verifying and removing a domain and asking to join: run `lk db migration create` in apps with their own migrations.

LeptosKit Cloud has its migration.

#### Ask an organization's members to sign in its way

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1352](https://github.com/leptoskit/leptoskit/pull/1352)

An organization's owners can now say how its members must have signed in for a session to work in it: through its single sign-on (`require_sso`, while that's on), with a second step (`require_second_step`), or within some hours (`session_hours`, 1 to 720).

`Auth::organization_policy` and `set_organization_policy` read and set it for those with `sso:manage`, after a fresh sign-in, at `GET` and `POST /auth/organizations/{id}/policy`.

A policy that would shut out the person setting it is refused, saying what to do first.

The policy holds for each session, as WorkOS's organization policies do.

Someone who signed in another way stays a member: `OrganizationInfo::needs` says what their session lacks (`OrganizationNeed::SingleSignOn`, `SecondStep`, or `SignInAgain`), choosing the organization answers `organization_policy`, `Auth::active_organization` says the session works in none, and the organization's routes refuse it until it does what's asked.

Leaving is always allowed.

An owner may still come in another way with a second step, so an identity provider that breaks can't lock everyone out.

`Auth::my_organizations` lists a person's organizations with what each asks of their session, and `Auth::organization_needs` checks one for the app's own routes.

`SsoRoute::required` tells the sign-in screen an organization asks for its single sign-on.

Sessions keep the organization whose single sign-on signed them in (`sso_organization_id`), and organizations keep their policy, so apps generate a migration.

#### Organizations sign their people in with their own SSO

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1280](https://github.com/leptoskit/leptoskit/pull/1280)

With `oauth` and `organizations`, an organization can have its people sign in at their company's identity provider, such as Okta, Entra ID, or Google Workspace, over OpenID Connect.

Someone with the new `sso:manage` permission (owners only, unless the app gives it to another role) registers the app at the provider with the redirect URI that `Auth::organization_sso` (`OrganizationSso`) gives, then saves its issuer, client ID, and secret after a fresh sign-in, with `Auth::save_organization_sso` or `POST /auth/organizations/{id}/sso` (`SaveSsoConnection`).

A new issuer or client ID forgets the identities the old one gave.

Saving reads the issuer's discovery document and fails with `sso_issuer` when it doesn't check out.

Organizations' providers are reached only over `https` at public addresses: never `localhost`, a private or link-local address, or a name that resolves to one.

The secret is sealed with the server's keys.

It signs people in only for the domains the organization proved by DNS.

`POST /auth/sso/lookup` (`Auth::sso_for_email`, `SsoRoute`) says where someone typing such an address signs in, and the provider flow starts with its provider, `sso-` and the organization's ID, as with any other.

The address the provider vouches for must be at one of those domains.

The identity joins the account with that address, confirmed, or makes a new one.

The person joins the organization with the default role, and the session works in it.

The account's own second step is still asked for unless the connection sets `trust_idp_mfa` and the ID token's `amr` says the provider asked for more than one factor.

Single sign-on signs people in only; it can't be connected to an account.

The client has `organization_sso()`, `save_organization_sso()`, `remove_organization_sso()`, and `sso_lookup()`.

Auth tables gain `sso_connections`, with event kinds for saving and removing one: run `lk db migration create` in apps with their own migrations.

LeptosKit Cloud has its migration.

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

#### The platform hosting an app can act on its accounts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1356](https://github.com/leptoskit/leptoskit/pull/1356)

With `leptoskit_auth`'s new `platform` feature (`auth-platform` in `leptoskit`), an app trusts the platform hosting it, such as LeptosKit Cloud, to act on its accounts as its operators do: `AuthBuilder::platform(Platform { issuer, audience, name })`, or `LEPTOSKIT_PLATFORM_ISSUER` and `LEPTOSKIT_PLATFORM_AUDIENCE` for `Auth::from_config`.

The platform calls the `/auth/operator` routes with a token in the `leptoskit-platform` header (`PLATFORM_HEADER`): a JWS of type `lk-platform+jwt`, signed with a key its OpenID discovery document publishes, whose `PlatformClaims` name this deployment, one `PlatformOperation`, and the person acting, and which works once and lives five minutes at most.

A refused token answers `401` with `platform_token` (`AuthError::PlatformToken`).

Changes keep an operator's rules: a sign-in at the platform in the last five minutes, never an operator's account, and the app's own hooks.

Events gain `actor_name`, such as "LeptosKit Cloud: Ana Lima", which operators see on `Activity`; owners see only `by_operator`.

Sessions gain a private `impersonator_name`.

The platform's impersonation link needs no session and keeps its reason as the event's detail, so `Auth::impersonate_with` takes `Option<&SignedIn>`, and `Operator::account` is an `Option`.

Cloud and Huddle gain a migration for each database, and the admin shows who acted for the platform in an account's activity.

#### Send SAML sign-in requests by HTTP POST

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1344](https://github.com/leptoskit/leptoskit/pull/1344)

An identity provider whose metadata offers only HTTP POST for sign-in requests, as Google Workspace's and Secureworks' do, can now be set up from its metadata, which was refused before.

The browser goes to `GET /auth/sso/request`, a page on the app's own site that posts the request to the identity provider.

What it posts rides in its address sealed with the server's keys, so it posts only a request the server made, to the identity provider it was made for, while the sign-in lasts.

Metadata that offers HTTP redirect too is still read that way, since SAML's conformance rules require every identity provider to take it, and it needs no page.

`SamlBinding` (`redirect` or `post`) says which.

`SsoConnectionInfo::sso_binding` shows it, and `SaveSsoConnection::sso_binding` sets it; left out, it follows where the SSO URL came from.

Changing it forgets the last test sign-in.

`sso_connections` gains `sso_binding`: generate a migration.

The single sign-on form in `OrganizationProfile`, and on the setup link's page, has a "Sign-in requests" choice under the SSO URL, and a connection that posts its requests says so.

`Messages` has the words, from `sso_binding_label` to `sso_requests_posted`.

#### Organizations sign their people in over SAML too

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1294](https://github.com/leptoskit/leptoskit/pull/1294)

With `leptoskit_auth`'s new `saml` feature (`auth-saml` in `leptoskit`), an organization's single sign-on can speak SAML 2.0 as well as OpenID Connect.

`SaveSsoConnection` has a `protocol` (`SsoProtocol::Oidc` or `SsoProtocol::Saml`).

A SAML connection takes the identity provider's `metadata`, as its XML or the `https` URL it's published at, or its entity ID (`issuer`), `sso_url`, and signing `certificates` as PEM.

Saving reads each certificate, and `SsoConnectionInfo` lists them (`SsoCertificate`: subject, SHA-256 fingerprint, and expiry).

`OrganizationSso::saml` (`SamlServiceProvider`) gives what to type in at the provider: the app's entity ID, `/auth/sso/{organization}/metadata`, which serves the app's SAML metadata, and its ACS URL, the `/auth/callback/sso-{organization}` an OpenID Connect provider returns to.

Switching protocols forgets the old identities, as a new issuer does.

The sign-in request goes by HTTP redirect.

The signed response is posted back and checked strictly, in Rust, with no C library.

It must answer this browser's request, once, and be sent to the ACS URL.

It must be meant for the app's entity ID, come from the provider's, and be in force now.

It must hold exactly one assertion, signed, or inside a signed response, by a key in the saved certificates.

The person is read from that assertion only.

With `trust_idp_mfa`, an authentication context of REFEDS MFA or Microsoft's `multipleauthn` counts as the second step, and sign-in gates see it as `amr: ["mfa"]`.

Encrypted assertions, transient name IDs, and native apps aren't supported yet.

`SsoConnectionInfo::client_id` is now an `Option`: SAML connections have none.

`auth.sso_connections` gains `protocol`, `sso_url`, and `certificates`, and its `client_id` may be empty: apps that export the auth tables need a migration (`lk db migration create`).

#### Owners send their IT admin a setup link

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1312](https://github.com/leptoskit/leptoskit/pull/1312)

Someone with `sso:manage` makes a setup link for their organization's IT admin with `Auth::create_setup_link`, after a fresh sign-in, naming what it sets up: the domains, single sign-on, directory sync, or several.

It's emailed when it names an address and shown once either way, works for seven days, and replaces the organization's older link.

`Auth::setup_link` reads it and `Auth::revoke_setup_link` ends it, at `GET`, `POST`, and `DELETE /auth/organizations/{id}/setup-link`.

The IT admin signs in and opens it: `POST /auth/setup/lookup` says what it asks, even signed out, and `POST /auth/setup/claim` opens it, each with the token in the body.

The first person to open it holds it, and a link sent to an address needs that address confirmed.

They then set up what it covers through the usual routes, without joining the organization, so the app's own membership checks keep its data from them.

Removing domains and choosing how people there join stay the owners'.

`POST /auth/organizations/{id}/setup/finish` ends the link when they're done.

`[auth.organizations] setup_page` (`/setup` by default) is the page the link opens, and `setup` can't name an app's role.

`EmailRenderer::setup_link` renders the email.

A new table, `auth.setup_links`, and four event kinds come with it: run the new migration.

#### A build worker's report is held to its bounds

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1296](https://github.com/leptoskit/leptoskit/pull/1296)

A build worker's report at `finish` is now held to its bounds whole, whatever it sends: at most 1,000 migrations and 32 processes, every name, checksum, command word, argument, and path in it cut to 500 bytes, and a failed build's reason cut to 500 bytes the way a publish's is.

Before, the build's steps were bounded but its migrations and processes were kept as reported, so a compromised or mistaken worker could leave hundreds of kilobytes of names in the job, the deployment, its events, and the migrations line it writes.

The migrations line now keeps a line's worth of names, cut with an ellipsis like every other detail a deployment keeps, and the check that compares a build's migrations against the database's history no longer compares every name against every name.

A report within the bounds is kept exactly as before.

#### Deployments refuse to move a database across Postgres tiers

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1282](https://github.com/leptoskit/leptoskit/pull/1282)

An environment's `[cloud.database]` size can still change inside a tier — `s`, `m`, and `l` resize the dedicated instance in place, and `shared` keeps its database and shard — but a deploy that moves the database between `shared` and a dedicated size, or drops `[cloud.database]` from an environment running one, is refused with `database_tier_change` until a migration between tiers exists: nothing tore down the dedicated CloudNativePG cluster a downgrade left behind, which kept running unbilled until the environment was deleted, and nothing dropped the shared database an upgrade left behind.

Backups stay a shared-Postgres feature: `lk cloud db backup` and `restore` answer `backups_shared_only` for a dedicated instance instead of silently dumping the shared server.

#### Remove dead Cloud/RPC code and pre-launch rollout shims

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1408](https://github.com/leptoskit/leptoskit/pull/1408)

- Delete the orphaned `leptoskit_rpc/src/server/effects.rs` legacy stub.
- Remove obsolete pre-launch Cloud rollout shims (`plans::repair_redemptions`, `account::admitted_with`, and `subscriptions::misplaced`), eliminating per-sweep full-table scans over `cloud_grants` and Stripe `billing_accounts` while retaining startup reconciliation (`reconcile_at_start`).
- Delete unused write-only `Org.created_by`, dead `FakeSolanaRpc` helpers (`remove_account`, `account_calls`), unused `Stop::is_stopped`, and redundant `build_server_output` wrapper.
- Unify `leptoskit_cloud_worker` job reporting (`finish_and_clear_job`) and crash-recovery state on per-job `jobs/<job>.{marker,result}.json` files, deleting the legacy single-file state path.
- Remove dead `Deployments`/`Billing` trait-object indirection and `NotAvailableYet`/`Services` allocations in `leptoskit_cloud_app`.

- **Deleting an environment abandons its queued resume release.** Deleting an environment, or its project, while its wake-from-hibernation release was still waiting for a cluster worker left that release queued forever. Every claim the cluster's worker made then failed on the environment's already-deleted deployment, so no job on that cluster — of any organisation on it — could start again until an operator repaired the database by hand. The removal now abandons the queued release (and a queued suspend) the way it already abandoned queued backups and publishes, and a release claim whose deployment has since been removed fails that release cleanly instead of failing the claim. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1263](https://github.com/leptoskit/leptoskit/pull/1263)
- **A failed release keeps no secret value in its reason.** When a release ends without applying, the reason its worker reported is kept for the tenant to read on the deployment's page. If that reason quoted a secret's value the release had leased — a worker echoing what a process printed does exactly that — the value is now replaced, the same way a publish's report and failure reason already are, before anything is stored. The rest of the reason is kept, and no table the platform serves carries the value. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1302](https://github.com/leptoskit/leptoskit/pull/1302)
- **Redeeming a cloud invite needs a live owner's membership.** `redeem_cloud_invite` found a personal organisation through its `personal_owner` marker alone, which outlives the membership: someone a co-owner had removed, or demoted below owner, still got the organisation's summary with a fabricated owner role, and a plan-carrying invite was applied to it. Redemption now checks the caller's membership and its role as they stand, and is refused — naming nothing of the organisation — when they are no longer its live owner. An organisation left without any owner stays out of reach this way. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1326](https://github.com/leptoskit/leptoskit/pull/1326)
- **Sharded notifications hubs pair every shard with one code.** `issue_pairing` takes `uses` for the `notifications` role, so one code pairs one worker per hub shard (up to 64, the most shards a cluster runs) instead of only the first shard that asks. The platform's sharded render names that count in the `hub-pairing` requirement it asks the operator to issue, and every hub pod now receives its `StatefulSet` pod name as `POD_NAME`, which is the variable `leptoskit-cloud-notifications` reads its shard index from. Unsharded codes pair once, as before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1327](https://github.com/leptoskit/leptoskit/pull/1327)
- **Zero-byte sweeps keep the object-storage meter moving.** An organisation whose stored bytes reached zero — its source archives expired and its logs were pruned — had its object-storage meter cursor frozen for the whole gap. When it uploaded again, the next sweep billed the returned bytes for up to a month, no matter how briefly it had stored them. Sweeps now advance every organisation's cursor, including those storing nothing, as often as the storage tick, so a zero-byte period is skipped and reappeared bytes are billed only from the moment they reappeared. Organisations returning after a storage gap see smaller object-storage lines on their next bill. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1300](https://github.com/leptoskit/leptoskit/pull/1300)

#### Hold Cloud's own checks to an organisation's policy

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1355](https://github.com/leptoskit/leptoskit/pull/1355)

When an organisation asks its members to sign in through its single sign-on, with a second step, or again every few hours, Cloud's own operations on that organisation now ask for it too.

A browser session that doesn't meet the policy gets `organization_policy` with what it asks, as the drop-in pages do.

API tokens and the command line are held to the organisation's roles, not to its sign-in policy.

Setup links for an organisation's IT admin now come in Cloud's own email, with the organisation, what the link sets up, who asked and how long it works.

The sign-in sheet drops "Email me a code instead" when the organisation asks for its single sign-on.

The console's drop-in organisation pages say "organisation" throughout.

#### Show no plan charge on a granted plan nobody pays

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1170](https://github.com/leptoskit/leptoskit/pull/1170) · _Related issues:_ [#1142](https://github.com/leptoskit/leptoskit/issues/1142), [#1158](https://github.com/leptoskit/leptoskit/issues/1158)

The usage report's plan charge is now the one in force.

On a granted plan with no subscription, `plan_price` is `0` and isn't added to `total`, so the billing page no longer shows the plan's monthly price on a trial or other grant nobody pays for.

With a subscription beside a grant on another plan, `plan_price` is the price of the plan the subscription pays for.

Usage beyond the plan (`over`, and its part of `total`) is reported exactly as before.

A Solana collection reserved from a quote with overage in it is now refused as `stale_collection_quote` when a plan was granted for that month while the reservation waited on the chain, so overage a grant waives is never collected.

A grant put as a month turns is recorded for the month its row was made in: a grant whose mutation read the time just before midnight and wrote its row just after no longer waives the month before, and a sweep that read the time before midnight no longer records that month for a grant made after it.

- **Waking routes only held domains and reports lost secrets.** Waking a hibernated environment used to replay its live release's recorded spec untouched: a custom domain detached while the environment was asleep went back on the cluster, and the detach never completed — the hostname kept answering from the edge and stayed claimed until the next normal deploy. A resume release now routes only the hostnames the environment still holds, and once applied it finishes the detach, freeing the hostname. A wake whose live release names a secret the environment no longer has now answers `secret_missing` and keeps the environment suspended, instead of reporting a successful wake while nothing runs to serve it. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1328](https://github.com/leptoskit/leptoskit/pull/1328)
- **Rollbacks refuse a database the live release changed.** `lk cloud rollback` now compares the deployment it returns to with the one that is live, and answers `rollback_unavailable` when their databases differ — the app moved between SQLite and managed Postgres, or managed Postgres moved between `shared` and a dedicated size — telling the caller to deploy a fix forward instead. Rolling back used to accept those and queue the old release's recorded spec, so the environment would run again against the target's stale database while its current one kept everything written since the switch. A rollback within the same database shape works exactly as before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1315](https://github.com/leptoskit/leptoskit/pull/1315) · _Related issues:_ [#2](https://github.com/leptoskit/leptoskit/issues/2)

#### Simplify LeptosKit Cloud schema and prune stale rows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1410](https://github.com/leptoskit/leptoskit/pull/1410)

Consolidated seven fragmented control-plane tables into two unified tables (`org_metering_state` and `cloud_admissions`) and inlined single-row billing state onto `billing_accounts` and `meter_exports`, yielding a net reduction of 5 tables and 18 dead or duplicate columns across both SQLite and Postgres with lossless data-preserving forward migrations:

- **Schema & Query Simplification**: Merged `log_usage` + `meter_states` into `org_metering_state` (with `ON DELETE CASCADE` to eliminate orphan log-usage rows), merged `cloud_grants` + `waitlist_entries` into `cloud_admissions`, collapsed 6 `billing_accounts.solana_*` columns into `solana` JSON (reusing indexed `subscription`), inlined `subscription_reconcile_holds` and `pending_export_periods` onto `billing_accounts`, and inlined `pending_meter_exports` onto `meter_exports.pending`.
- **Performance & Indexing**: Added missing indexes on `billing_accounts(subscription)`, `payment_events(organization_id)`, and `worker_pairings(expires_at)`; eliminated 2 extra queries per `billing::usage` call and collapsed Solana collection event persistence from 3 round-trips to 1 atomic insert.
- **Bounded Growth**: Added sweeper pruning for expired `worker_pairings` (> 24h) and terminal `jobs` (> 30d).

- **A cap past the plan's holds only while metering is on.** When metered billing is off for an organisation's billing provider (no Stripe meter events configured, or Solana overages disabled), the spend cap in force never exceeds its plan's own, even if a higher cap was stored while metered billing was on. Until now such a stored cap stayed in force after metered billing was turned off, letting usage run uninvoiced past the plan's ceiling. The stored cap is untouched: it applies again if metered billing comes back on. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1314](https://github.com/leptoskit/leptoskit/pull/1314)

#### Let people delete their account and see recent activity

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1211](https://github.com/leptoskit/leptoskit/pull/1211)

People can now delete their own account, as Apple's and Google's app stores require of apps that make accounts.

`Auth::delete_own_account`, `POST /auth/account/delete`, and the client's `delete_account()` mutation ask for a step-up when the account has a second factor, or otherwise a sign-in within the last 10 minutes, then delete the account and email its primary address that it's gone.

A native app forgets its tokens, and a browser its session cookie.

- `OnDeleteAccount`, added with `AuthBuilder::on_delete_account::<T>()`, runs in the transaction that deletes an account, before it goes, so an app can deal with rows that don't cascade from it, or refuse with `AuthError::delete_refused("…")`, which people see as `delete_refused`. It runs for `Auth::delete_account` too.
- `[auth] account_deletion = false` or `AuthBuilder::account_deletion(false)` turns self-service deletion off; an administrator can still delete accounts. LeptosKit Cloud turns it off until its console can deal with organisations and billing.

People can also see what happened to their account lately: `Auth::activity`, `GET /auth/activity`, and the client's `use_activity()` list sign-ins, failed attempts, new passkeys, changed passwords, connected apps and the rest, newest first, 50 at a time, each with the browser, operating system, IP address, and place (`Activity`).

`ActivityQuery { before }` pages back.

The `auth` pack's audit trail now keeps each event's city and country, private like its IP address, and sessions, events, and email addresses gain an index on their account, which deleting an account, the device list, and recent activity all read by.

Apps generate a migration with `lk db migration create`; LeptosKit Cloud's migrations are included.

#### Disabling an account stops its cloud API tokens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1270](https://github.com/leptoskit/leptoskit/pull/1270)

An app can now register `OnDisableAccount` with `AuthBuilder::on_disable_account`, which runs in the transaction that disables an account, so rows the schema can't see can end with it.

LeptosKit Cloud registers that hook: disabling an account revokes the API tokens it minted, with an entry in the audit log.

API-token authentication and live-connection leases also refuse a token whose creator's account is disabled, so a token minted before the disable stops working even if its revocation was missed, just as the account's sessions and CLI delegation already do.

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

#### Tokens for one server, and OAuth metadata for MCP

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1232](https://github.com/leptoskit/leptoskit/pull/1232)

Sign in with your app now speaks the two standards MCP clients look for first.

- `/.well-known/oauth-authorization-server` (RFC 8414) serves the discovery document beside `/.well-known/openid-configuration`, and the document lists the servers its tokens are for as `protected_resources` (RFC 9728 §4).
- An app may name the server it wants a token for, such as an MCP server, as the `resource` (RFC 8707) at `/oauth/authorize`, `/oauth/par`, `/oauth/device_authorization`, or, acting as itself, `/oauth/token`. The access token's `aud` is then that server, and the code, device code or refresh token keeps it, so it can't be traded for another server's tokens. A server the provider doesn't know is refused with `invalid_target`.

Register the servers with `IdpBuilder::resource` or `[auth.idp] resources`, as a path on the issuer's origin such as `/mcp` or as an `https` URL.

`Idp::verify_access_token_for` checks a token for one of them; `verify_access_token` and `#[api]` functions still take only tokens for the provider's audience, while `userinfo` and introspection read any, and introspection reports the token's own `aud`.

`AccessToken` gains `audience`, `TokenRequest` and `AuthorizeRequest` gain `resource`, and `Idp::authorize_device` takes the resource as a third argument.

The `idp` tables `authorizations`, `device_codes` and `families` gain a `resource` column, so apps with the `idp` pack need a migration.

LeptosKit Cloud's are included.

#### Merging an account away retires its cloud credentials

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1266](https://github.com/leptoskit/leptoskit/pull/1266)

An app's `OnMerge` now runs when a merge moves only the login, not just when it brings the account's data, so an app whose rows the schema can't see can resolve them in the merge's transaction.

LeptosKit Cloud registers that hook: merging an account revokes the API tokens it minted and the invitations it had pending, moves its memberships and their roles to the surviving account (whose own role stands when it's the stronger one), carries its personal organisation on as a team's, and moves its operator, cloud grant, and waitlist rows to the survivor.

API-token authentication also stops answering for a token whose creator's account is gone, so no credential outlives the account that minted it even if older rows were left behind by an earlier merge.

#### Email the account about a sign-in from a new device

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1203](https://github.com/leptoskit/leptoskit/pull/1203)

A sign-in from a device the account hasn't used, on a network it hasn't used either, now emails the account's primary address: "New sign-in from Chrome 131 on macOS", with roughly where (the city, when an edge says, and the IP address) and when, and what to do if it wasn't them.

Needing both to be new keeps it quiet for a new laptop at home or a phone that travels, and not for someone else's computer somewhere else.

- A browser is known by a new device cookie, `__Host-device` (`device` over plain HTTP): a random key it gets at its first sign-in and keeps for 400 days. `RequestInfo::device_key` carries it, `SignIn::device_key` is the one to set, and sessions keep its hash. A native app is known by its device name and `User-Agent`.
- A network is known when any of the account's earlier sessions or sign-ins came from the same /24 (IPv4) or /48 (IPv6), or its session was in the same city.
- An account's first sign-in never sends one, nor does a request with no known address.

The email is a security notice, so a custom `EmailRenderer` styles it.

`[auth] new_sign_in_email = false` or `AuthBuilder::new_sign_in_notices(false)` turns it off.

The `auth` pack's `sessions` table gains a secret `device_hash` column, so apps generate a migration with `lk db migration create`.

LeptosKit Cloud's migrations are included.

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

- **A scale edit can no longer wake a suspended environment.** An environment the spend cap or the plan's limits put to sleep stays asleep: editing its scale while it is suspended is refused with the same answer `wake_environment` gives, instead of queueing a release that restarted the environment's workload and cleared the suspension. A build that finishes after its environment was suspended fails the deployment instead of releasing past the suspension, and an applied release clears a suspension only when the release was allowed to end it (an idle hibernation). Raising the spend cap, upgrading the plan, or `wake_environment` remain the ways to bring a suspended environment back. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1273](https://github.com/leptoskit/leptoskit/pull/1273)
- **Unpacking a deep path no longer grows memory with its square.** Unpacking a source archive used to record every ancestor of an entry's path as its own copy, so one entry with a very deep path allocated memory proportional to the square of the path's length before any limit was consulted. A tiny hostile archive could push the shared build worker past its memory limit, crash-looping it and stalling every queued build behind it. Ancestors are now recognised from the entries themselves, so the unpacker's memory for one entry stays proportional to the path's length. An entry whose path is 4096 bytes or longer is refused as well, when packing and when unpacking: Linux cannot write a path that long, so no archive that could have built is lost. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1260](https://github.com/leptoskit/leptoskit/pull/1260)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Cloud metering, Stripe meter exports and auto-sleep

_Owner:_ Ifiok Jr. · _Introduced in:_ [3ad256a](https://github.com/leptoskit/leptoskit/commit/3ad256a811904d4ae20c3c677bd4587d911fa149) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- **Default price catalogue & unit-economics cost model (`leptoskit_cloud_platform`)**: adds `pricing.rs` with a validated USD price catalogue covering `hobby`, `pro`, and `team` plans and all 15 `Meter` codes, plus a unit-economics cost model across Launch, Growth, Scale, and Hyperscale tiers, exposed via `leptoskit-cloud-platform catalogue` and `leptoskit-cloud-platform cost-model [--json]`.
- **Complete resource metering (`leptoskit_cloud`)**: extends status-report metering to record `database_storage_mb_months`, `egress_mb`, and dedicated Postgres `database_hours_{s,m,l}` with persisted sub-unit carries on `environment_statuses`, and extends `jobs::sweep` to meter prorated `object_storage_mb_months` (with sub-unit carry in `meter_states`) and idempotent high-water `custom_hostname_months`.
- **Stripe Billing Meter Events (`leptoskit_cloud`, `leptoskit_cloud_app`)**: adds `Payments::report_meter_event` / `Stripe::report_meter_event` (`POST /v1/billing/meter_events` with `Idempotency-Key`), `LEPTOSKIT_CLOUD_STRIPE_METER_EVENTS`, the `meter_exports` table, and periodic idempotent delta exports during `jobs::sweep`. When metered billing is configured, paid organisations can raise their spend cap past the plan default.
- **Automatic spend-cap & downgrade sleep enforcement (`leptoskit_cloud_runtime`, `leptoskit_cloud`, `leptoskit_cloud_worker`)**: adds `Runtime::suspend` (scaling Deployments to 0 and deleting managed autoscalers on `Sleep`, or tearing down compute workloads on `Hibernate`, without touching managed databases or PVCs), `JobKind::SuspendEnvironment`, `Placement::{suspended_reason, suspended_at}`, automatic sleep/auto-resume enforcement on spend caps and plan downgrades, and SQLite + Postgres `metered_billing_and_suspension` migrations.

#### Accounts, tokens and projects for LeptosKit Cloud

_Owner:_ Ifiok Jr. · _Introduced in:_ [9bd21da](https://github.com/leptoskit/leptoskit/commit/9bd21da8b6fcad9589adc4968b71fb92a656c42a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_cloud` now declares the control plane's first operations, so a client such as the CLI can call them without building the server: `whoami`, organisations, members and invitations, API tokens, and projects and their environments.

Their tables and argument types build everywhere, including wasm; their bodies, sign-in and routes are behind the new `server` feature, with SQLite and Postgres migrations.

The server keeps tenants apart and checks every call against one permission table: an organisation or project you can't see answers "not found" whether it exists or not, an organisation always keeps an owner, and a token never does more than its scopes and its maker's current role allow, or reaches a project it isn't bound to.

API tokens look like `lkc_<prefix>_<secret>`, are shown once, stored only as a hash, expire after 90 days unless asked otherwise, and stop the moment they're revoked.

Invitations are mailed, single-use, expire in a week, and work only for the address they were sent to.

The CLI signs in with the device flow, and every change is written to an audit log that never holds a secret.

A queued deployment can now fail before any work starts, when no builder is available, or a quota, the spend cap or a payment stops it.

#### Back up and restore a managed database

_Owner:_ Ifiok Jr. · _Introduced in:_ [dddcd97](https://github.com/leptoskit/leptoskit/commit/dddcd97281bb14d1648cfb3b77517c23e27bca13) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_cloud::databases` adds three operations.

`create_backup` asks an environment's cluster for a dump of its Postgres database, kept for 30 days.

`database_backups` lists them, with the latest restore.

`restore_backup` puts one back over the database it was taken from, for owners and admins who type `<project>/<environment>` to confirm, after the cluster has taken a backup of what it replaces.

The control plane keeps a record of each backup and never its bytes.

`JobKind`, `JobInput` and `JobOutcome` gain `BackupDatabase` and `RestoreDatabase`, with the contract a cluster worker must keep on `BackupDatabaseInput` and `RestoreDatabaseInput`.

`deploy` and `rollback` answer `database_restoring` while a restore is under way.

Backups on a schedule are not available yet.

#### Add environment variables and the secrets vault

_Owner:_ Ifiok Jr. · _Introduced in:_ [25cddbe](https://github.com/leptoskit/leptoskit/commit/25cddbed387b5b2483808d0171a5b063884ba739) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_cloud::config` adds `variables`, `set_variable`, `unset_variable`, `secrets`, `set_secret` and `unset_secret`, behind a new `manage_config` permission for owners, admins and developers.

Variables are written into the next deployment's release; secrets are named in it and their values are sealed per organisation with AES-256-GCM-SIV, bound to where they were stored, and leave the control plane only in a cluster worker's claim of that release, with a lease row for each.

A release whose secrets can't be read fails with the new `secret_unavailable` blocker.

The control plane needs `LEPTOSKIT_CLOUD_VAULT_KEYS`, and `ControlConfig` gains `vault`.

An environment's variables take at most 256 KiB together and its secrets 512 KiB, and `set_secret` takes a `SecretValue`, which is never repeated in an error.

#### Give Postgres apps a managed database

_Owner:_ Ifiok Jr. · _Introduced in:_ [ac56912](https://github.com/leptoskit/leptoskit/commit/ac56912d7456e158da2a78464c5e19a4940b5ec1) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

An app whose `[db]` is Postgres can now be deployed to a cluster that has a Postgres server.

`deploy` gives its environment a database and a login role of its own, and the app's process starts with `DATABASE_URL` as a secret, handed by value only to the cluster worker that claims the release.

`leptoskit_cloud::databases` adds `database`, which answers the database's name, size and whether a release has used it, and never its password.

`ClusterFacts` gains `postgres`, operators get `set_cluster_facts`, `ReleaseInput` and `DestroyEnvironmentInput` gain `database`, and `PlanError::PostgresUnavailable` now means the environment's cluster has no Postgres server.

Dedicated instances and backups are not available yet.

#### Uploads, deployments and workers for LeptosKit Cloud

_Owner:_ Ifiok Jr. · _Introduced in:_ [f3c87dd](https://github.com/leptoskit/leptoskit/commit/f3c87dd0aa250554006aecfcdc607cd0d7bc95d1) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The control plane can now ship an app.

A client uploads its source archive straight to object storage through a presigned address, which the server checks for size and SHA-256 before anything may deploy it.

It then calls `deploy` and watches the deployment go from queued through building, migrating and rolling out to live, as live queries.

Each deployment records who signed it off and from where, the configuration it resolved, and its source.

Its sheet shows a line per part (server, services, migrations, web assets) with stamps, build steps and fine print.

An environment has one deployment in flight at a time.

`cancel_deployment`, `rollback` and `preview_release` (with a monthly estimate when the operator configures prices) round it out, along with paged, redacted `build_logs` and `runtime_logs` and `environment_status`.

Build and cluster workers have their own protocol and keys (`lkw_…`), paired once with a code an operator issues.

Workers `claim` one job at a time with a long poll, `renew` their lease (which says when a deployment was cancelled), stream logs, and `finish` idempotently.

A build whose worker disappears is retried, then fails as `builder_unavailable`.

A release whose worker disappears is never replayed: it waits for the worker's saved result or an operator's `reconcile`.

Operators register clusters, pair and revoke workers, and list jobs; an environment is placed on a cluster in its region at its first deployment.

Deleting an environment that ran queues its teardown.

The `server` feature now needs object storage: an S3-compatible store, or a local directory for development and tests.

The tables are compiled only with `server`, so a client build sees just the plain types the operations take and return, whatever database features the rest of its build turns on.

A new `deploy` permission, held by owners, admins and developers and granted to tokens by the `deploy` scope, covers uploading, deploying, cancelling and rolling back.

#### Add custom domains to the control plane

_Owner:_ Ifiok Jr. · _Introduced in:_ [bbccf61](https://github.com/leptoskit/leptoskit/commit/bbccf6129b044e6d4e5221b7df8741b3cae96cb2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_cloud::domains` adds `domains`, `attach_domain`, `verify_domain` and `detach_domain`.

A domain is proved with a TXT record read over DNS-over-HTTPS, a verified hostname belongs to one environment in the whole cloud, and the environment's next release routes it with a certificate of its own.

A detached domain keeps its hostname until a deployment without it is live, and a rollback never routes a domain the environment no longer holds.

`ControlConfig` gains `resolver`, and the control plane reads `LEPTOSKIT_CLOUD_DNS_RESOLVER`.

#### Count usage, limit plans and cap spending

_Owner:_ Ifiok Jr. · _Introduced in:_ [4a543fe](https://github.com/leptoskit/leptoskit/commit/4a543fedc532f7671c20e435a0ca95181e19447a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_cloud::billing` adds `plans`, `usage` and `set_spend_cap`.

The control plane now counts build minutes and compute seconds per project and calendar month, and `usage` prices a month on the organisation's plan with the operator's catalogue.

Once a month's usage reaches the spend cap, `deploy` answers `spend_cap_reached`; nothing running is stopped.

A plan in the price catalogue can carry `limits` (`organizations`, `projects`, `custom_domains`) and a `spend_cap`; `create_organization`, `create_project` and `attach_domain` answer `quota_exceeded` at a limit.

A control plane now refuses to start with a catalogue that has no `hobby` plan.

`Permission` gains `ViewBilling` and `ManageBilling`, and `pricing::Plan` gains `limits` and `spend_cap`, so code that builds a `Plan` by hand must set them.

Nothing charges anyone yet.

#### Control-plane scaling, HA sweeper, CA TLS, and billing

_Owner:_ Ifiok Jr. · _Introduced in:_ [713fddf](https://github.com/leptoskit/leptoskit/commit/713fddf6095efdf17fbbbbd7e6ea87d9c2d586a6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- `leptoskit_db` now supports custom Postgres CA PEM bundles via `sslrootcert=` or `PGSSLROOTCERT`, and adds session-scoped `Db::try_advisory_lock` for HA leader coordination.
- `update_environment` enforces plan scale limits (`max_size`, `max_replicas`, `require_sleep`, also exposed on `PlanLimits` and enforced on `rollback`) and queues an immediate live-scale cluster release when the caller holds `Permission::Deploy` (allowing scale-down even over spend cap, skipping no-op rollouts, honoring cluster facts, and preserving `schema_uncertain`). Forward deploys clear `scale_differs` once applied.
- Added `cluster_environments` worker RPC so restarted cluster workers immediately re-hydrate tracked environments for status, logs, and compute metering.
- `ShippingSettings` gains O(1)-tracked `organization_runtime_log_cap` (via `log_usage.runtime_bytes`), `run_sweeper` (`LEPTOSKIT_CLOUD_SWEEPER`), and Postgres advisory-lock sweeper leader election across HA replicas.
- Hardened `S3Store` (disabled redirects, bounded streaming hash concurrency, `400`/`403`/`501` checksum fallback, content-length check), `Stripe` (sanitized error telemetry and key length check), `subscriptions` (concurrent checkout customer conflict handling and overdue sweep rotation), and `bootstrap_operator` (concurrency-safe, checks disabled accounts, runs once per database and is not repeated after a revoke).
- `leptoskit_cloud_app` adds a `production = ["ssr", "postgres"]` feature flag.

#### Limit request rates and estimate a `[cloud]` table

_Owner:_ Ifiok Jr. · _Introduced in:_ [373ad29](https://github.com/leptoskit/leptoskit/commit/373ad295394a26e69e883a6b28983d35b7e3f02d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The LeptosKit Cloud control plane now counts every operation against who asked: a person, an API token and its organisation's tokens together, a worker, or the address of a request that is nobody's.

A caller past their rate is answered `429` (`rate_limited`) until the window ends.

`ControlConfig` gains `rate_limits` and `client_ip_header`, so code that builds one by hand must set them; the server reads the header's name from `LEPTOSKIT_CLOUD_CLIENT_IP_HEADER`.

An organisation's checkout and portal pages have a rate of their own.

`leptoskit_cloud::billing` adds `estimate`: what a month of a whole `[cloud]` table is expected to cost on a plan, before anything is deployed.

A backup's dump has a size limit, `ShippingSettings::backup_cap`.

Workers are told it in `BackupDatabaseInput::max_bytes` and `RestoreDatabaseInput::max_bytes`, and a dump a worker reports as larger is a backup that failed.

`leptoskit_rpc::Error` gains `TooMany`, answered as `429`, for an operation or an `Identify` that refuses a caller who asks too often.

`Identify` gains `admit`, asked before each subscription, mutation, action and stream a live connection sends, so a limit on how often a caller asks covers a connection that is identified once.

It admits everything unless implemented.

A `[cloud]` table with more than 50 environments, 50 services or 50 hostnames in an environment is now refused as `invalid_config` before it is resolved.

#### Only people manage members and tokens in LeptosKit Cloud

_Owner:_ Ifiok Jr. · _Introduced in:_ [9bd21da](https://github.com/leptoskit/leptoskit/commit/9bd21da8b6fcad9589adc4968b71fb92a656c42a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

An API token can no longer invite people, revoke invitations, change a member's role, remove a member, or list, make or revoke tokens, whatever its scopes: those answer `403 person_required` to a token, and need someone signed in, in the browser or through the CLI.

The `admin` scope now means deleting projects and environments, and nothing more.

A leaked token can't turn itself into a membership or a longer-lived token.

`create_token` is now an action, so a token's value is never stored anywhere, not even as the remembered answer to a request with an `Idempotency-Key`; the header is ignored.

Instead a live token's name is unique in its organisation, and asking again for a name a live token has answers `409 token_name_taken`, naming that token so it can be revoked, rather than quietly making a second one.

An invitation is only as good as its sender's authority when it is accepted: if they were demoted or left, it no longer works, and their pending invitations they can no longer give are revoked.

Inviting an address again needs the authority to cancel each invitation it replaces, and each one cancelled is written to the audit log.

A personal organisation's name falls back to a random suffix after `ana`, `ana-2` and `ana-3`, so nobody can stop someone's first sign-in by taking every name their address suggests.

#### Sell plans through Stripe

_Owner:_ Ifiok Jr. · _Introduced in:_ [9dcd16a](https://github.com/leptoskit/leptoskit/commit/9dcd16acc5aabae6efd69e03663913cf48aed3d6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_cloud::billing` adds `subscription`, `checkout` and `portal`.

With a Stripe key, a webhook secret and a price ID for each plan that is sold, an organisation's owners and billing members can subscribe to a plan on Stripe Checkout and manage it on Stripe's customer portal.

The plan changes only when Stripe says the subscription did: the control plane verifies each event's signature at `/webhooks/stripe`, then asks Stripe what the subscription is now.

`ControlConfig` gains `payments`, so code that builds one by hand must set it (`None` sells nothing).

The `leptoskit_cloud_app` server reads `LEPTOSKIT_CLOUD_STRIPE_KEY`, `LEPTOSKIT_CLOUD_STRIPE_WEBHOOK_SECRET`, `LEPTOSKIT_CLOUD_STRIPE_PRICES`, `LEPTOSKIT_CLOUD_STRIPE_AUTOMATIC_TAX` and `LEPTOSKIT_CLOUD_STRIPE_TEST_MODE`; a Stripe test key is refused outside `--dev` without the last.

A plan that is sold needs a `monthly` price and a `spend_cap` in the catalogue, and `set_spend_cap` now refuses a cap above the plan's own (`cap_above_plan`).

Usage beyond what a plan includes is still not invoiced.

#### Add cross-replica cloud coordination and rate limiting

_Owner:_ Ifiok Jr. · _Introduced in:_ [cb7f58a](https://github.com/leptoskit/leptoskit/commit/cb7f58aae38643d95e82173b0ed60fb3e77c3827)

Adds Postgres `LISTEN/NOTIFY` cross-replica worker wakeups and optional database-backed distributed rate limiting so multi-replica LeptosKit Cloud control planes stay responsive and enforce shared rate budgets across pods.

- **Postgres channel pub/sub (`leptoskit_db`):** adds `Db::notify_channel`, `Db::listen_channel`, and `ChannelListener` with validated channel names, TLS and TCP keepalives, exponential reconnect backoff, and SQLite no-op behaviour.
- **Cross-replica worker wakeups (`leptoskit_cloud`):** wakes workers waiting in `claim` across replicas over the `leptoskit_cloud_jobs` Postgres channel whenever jobs are queued or recovered, keeping the 1s `POLL` interval as a resilience fallback.
- **Distributed rate limiting (`leptoskit_cloud`, `leptoskit_cloud_app`):** adds the `rate_limit_windows` table (SQLite and Postgres migrations), `ControlConfig::distributed_throttle` (`LEPTOSKIT_CLOUD_DISTRIBUTED_THROTTLE`, default `false`) with local shard short-circuiting and atomic fixed-window upserts across HTTP, live WebSocket, and payment-page throttles, plus bounded expired-window pruning in `jobs::sweep`.

- **The groundwork for LeptosKit Cloud.** `leptoskit.toml` accepts a `[cloud]` table that says where LeptosKit Cloud should run your app and how big: a project, an optional region, and per-environment size, replicas, sleeping when idle and custom domains, plus the database's size and backups. Config checks it as it loads, with errors that name the table and key, such as a SQLite app asking for more than one replica, or sleeping while it serves live queries. The new `leptoskit_cloud` crate holds the shared types behind it: slugs, sizes, deployment states, the source archive a deploy will upload (deterministic, with secret files refused), and a monthly cost estimate for a `[cloud]` table. The cloud itself doesn't run yet, so nothing deploys there today. _Owner:_ Ifiok Jr. · _Introduced in:_ [403aaf0](https://github.com/leptoskit/leptoskit/commit/403aaf07e6df872150ffa904a48c1a9d55e1b6ed) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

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

#### Add multi-cluster scaling profiles and build isolation

_Owner:_ Ifiok Jr. · _Introduced in:_ [bfde4a3](https://github.com/leptoskit/leptoskit/commit/bfde4a342d39c8432c2af9e6bf549874f6efc10c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Adds multi-cluster placement controls, configurable high-density platform scaling profiles, and build worker sandboxing, remote caching, and static web asset offload across LeptosKit Cloud:

- **`leptoskit_cloud`:** `ClusterFacts` adds backwards-compatible `max_environments`, `cpu_capacity_millis`, `memory_capacity_mib`, `draining`, `weight` (default `100`, `1..=10_000`), and `ingress_domain` with validation and audit summaries. `choose_cluster` skips draining and full clusters (`placed >= max_environments`) and distributes new environments by exact weighted utilization (ties to oldest `created_at`), while existing placements on draining/full clusters continue deploying. `WebAssets` adds a backwards-compatible `Offloaded` variant for content-hashed static asset manifests.
- **`leptoskit_cloud_platform`:** Adds optional `[scaling]` (`invite_only`, `control_plane_db_max_connections`, `hibernation_after_days`, `traefik_daemonset`, `traefik_replicas`, `cloudflared_{replicas,memory_mib,cpu_millis}`, `keda_interceptor_{replicas,max_replicas}`, `cluster_worker_{replicas,concurrency}`, `build_worker_replicas`, `build_sandbox_profile`, `notifications_shards`, `sysctl_tuning`) and `[edge].multi_cluster` while leaving baseline `launch.toml`/`growth.toml` manifests unchanged when omitted. Replaces the hardcoded 240-node cluster ceiling with dynamic capacity derived from `private_cidr` (`/24` -> 240, `/20` -> 4,080, `/16` -> 65,520), emits `/etc/sysctl.d/99-leptoskit-scale.conf` when `sysctl_tuning = true`, and adds `examples/scale-1m.toml`.
- **`leptoskit_cloud_worker`:** `build-app` adds `--sandbox-runner` (`LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`) for direct non-shell execution under an external sandbox/microVM wrapper, remote OCI registry and S3/R2 `BuildKit` cache flags (`--cache-registry-ref`, `--cache-s3-{bucket,endpoint,region}`), and symlink-safe deterministic SHA-256 static web asset discovery/staging (`--web-assets-dir`, `--web-assets-staging-dir`, `--web-assets-prefix`).

#### Multi-cluster routing, sharded Postgres, and verify

_Owner:_ Ifiok Jr. · _Introduced in:_ [23e2249](https://github.com/leptoskit/leptoskit/commit/23e224929eb38a221408e089ef0d87f2147d05c2)

LeptosKit Cloud now wires multi-cluster edge routing and multi-shard shared Postgres end-to-end across the control plane, cluster worker, and platform generator:

- **Multi-cluster edge routing (`ClusterFacts.ingress_domain`):** Clusters registering an `ingress_domain` (such as `eu-eu-2.apps.example.com`) automatically assign new placements hostnames beneath that domain, predict the same hostname in `preview_release`, return `ingress_domain` as the custom-domain CNAME target, and refuse tenants attempting to attach hostnames equal to or beneath any registered cluster's `ingress_domain`.
- **Multi-shard shared Postgres (`ClusterPostgres.shards`):** Operators can declare up to 63 additional shared CNPG shards per cluster. New shared databases are deterministically distributed across the primary server and configured shards, remain pinned to their shard across redeploys, lease the shard's PgBouncer/Postgres address, refuse removing in-use shards via `set_cluster_facts`, and propagate shard names to release, backup, restore, and destroy jobs.
- **Cluster worker shard wiring & platform manifests:** `leptoskit-cloud-worker run` adds `--postgres-shard` and `--postgres-shard-ca` (reading per-shard administrator URIs from `LEPTOSKIT_CLOUD_WORKER_POSTGRES_URL_<SHARD>` so secrets never appear in process arguments) and routes provisioning, backups, restores, drops, and storage-quota metering to the owning shard. `leptoskit-cloud-platform` wires shard secrets, CA mounts, arguments, and `up` readiness waits automatically when `[postgres].shards > 1`.
- **Live-cluster operator acceptance harness:** `leptoskit-cloud-platform verify` checks live node readiness, `RuntimeClass`, `ValidatingAdmissionPolicy`, baseline `NetworkPolicy` objects, operator CRDs, KEDA HTTP interceptor, every CNPG shard and pooler, control plane, workers, and an optional disposable `--probe-isolation` gVisor pod, outputting plain text or `--json`.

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

#### Rotate notifications credentials when a worker is revoked

_Owner:_ Ifiok Jr. · _Introduced in:_ [188e2b9](https://github.com/leptoskit/leptoskit/commit/188e2b93aa068084af3ef2791751026d83ee9465) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Revoking a cluster's worker or its notifications hub now gives every hosted notifications tenant on that cluster a new database password and token.

The next deployment applies them: until then, the hub accepts the old and the new values, and the `notifications` summary reports `rotating`.

`ServiceCallers::forwarded_identity` can now be called more than once, so a service accepts people forwarded with either token while its token is being replaced.

When the cluster's worker sets a notifications tenant's database password, it now ends that role's other sessions, so a connection made with the old password doesn't outlive it.

Its Postgres administrator needs superuser access or the `pg_signal_backend` role.

#### Add Postgres PgBouncer pooling, quotas, and dedicated DBs

_Owner:_ Ifiok Jr. · _Introduced in:_ [2c00ec2](https://github.com/leptoskit/leptoskit/commit/2c00ec278440fbd77c105eadb7c135b04e599c95) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Adds connection pooling, horizontal sharding, per-tenant disk quota enforcement, and dedicated managed Postgres (`s`/`m`/`l`) support across LeptosKit Cloud:

- **`leptoskit_cloud_platform`:** `[postgres]` now configures a CloudNativePG PgBouncer `Pooler` (`[postgres.pooler]`, enabled by default with `transaction` mode, 2 instances, `max_client_conn = 2000`, `default_pool_size = 25`, `max_db_connections = 50`), `tenant_storage_limit_mib` (default `1024`, forwarded to `cluster-worker` via `--postgres-storage-limit-mib`), and `shards` (`1..=64`) to emit additional shard CNPG `Cluster`, `ScheduledBackup`, and `Pooler` manifests (`shared-2`, ..., `shared-N`).
- **`leptoskit_cloud_runtime`:** `Observed` gains backwards-compatible optional `database_bytes` and `egress_bytes` telemetry fields. `ReleaseSpec` gains an optional `database: Option<DedicatedDatabase>` (`s`/`m`/`l`), rendering in-namespace CloudNativePG `Cluster/db`, `Pooler/db-pooler`, `Secret/db-credentials`, `NetworkPolicy/allow-dedicated-database`, and `LimitRange` ephemeral-storage defaults with `Quota::for_release` accounting. `DatabaseAccess` adds optional `pooler_port`.
- **`leptoskit_cloud`:** `ClusterPostgres` adds optional `pooler_host`, `pooler_port`, `dedicated_supported`, `dedicated_storage_class`, and `shared_storage_limit_mib`. App `DATABASE_URL` routes through `pooler_host`/`pooler_port` while worker admin and hosted notifications retain direct `host` access. Managed Postgres processes automatically receive `LEPTOSKIT_DB_MAX_CONNECTIONS` (`4` direct shared, `8` pooled shared, `20`/`40`/`80` dedicated `s`/`m`/`l`) unless overridden. Dedicated Postgres tiers (`s`/`m`/`l`) plan and lease `DATABASE_URL` (via `db-pooler:5432`) plus `LEPTOSKIT_DB_PASSWORD` when `dedicated_supported` is enabled, and `DatabaseStep` carries `storage_limit_bytes` and `dedicated`.
- **`leptoskit_cloud_worker`:** `Postgres` adds single-DB and single-query batch size metering (`measure_database_bytes`, `measure_all_database_bytes`), read-only toggling (`set_read_only`), and `enforce_storage_quota`. `ClusterRole::report_all` populates `Observed::database_bytes`, flips over-quota shared databases read-only (`default_transaction_read_only = on`), and restores read-write once back within quota, controlled by `--postgres-storage-limit-mib` (default `1024`, `0` = unlimited). Dedicated database releases skip shared-server provisioning.

- **Store publishing needs the `publish` token scope.** An API token with only the `deploy` scope can no longer publish to the app and extension stores. Publishing has its own permission now, which owners, admins and developers hold and which only the `publish` scope grants to a token, so that scope now lets a token publish where before it granted nothing but reading. A CI job that runs `lk cloud publish` needs both scopes, because the command uploads the source archive before it queues the publish: `lk cloud token create ci --scope deploy --scope publish`. A token with `deploy` alone is refused by `publish` with `403 insufficient_scope`. Reading a publish, its report and its log is unchanged. _Owner:_ Ifiok Jr. · _Introduced in:_ [b2f38fb](https://github.com/leptoskit/leptoskit/commit/b2f38fb0e3ffb4aad87342a3576b2e5abfc1efd8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Publish to app and extension stores from the cloud

_Owner:_ Ifiok Jr. · _Introduced in:_ [101b2ee](https://github.com/leptoskit/leptoskit/commit/101b2ee1e7acf5a060554a6a0bd7c9f597ff7903) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_cloud::publishing` adds `publish`, which builds an uploaded archive for its stores and uploads it on one of the organisation's build workers, as `lk publish` does, with the environment's secrets named as `lk publish` reads them.

`publication`, `publications` and `publication_log` read a publish back, with its report and its log.

A publish is never run twice, since it may have reached a store.

`JobKind`, `JobInput` and `JobOutcome` gain `Publish`; store credentials may now be set as secrets, and no release is given them.

`leptoskit publish` takes a keystore's `_BASE64` variable in place of its path for Google Play and the Solana dApp Store, and with `LEPTOSKIT_PUBLISH_CONTENTS_ONLY=1` refuses a credential that names a file.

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

#### Add cloud backups, egress metering, and CDN asset offload

_Owner:_ Ifiok Jr. · _Introduced in:_ [0eb7d37](https://github.com/leptoskit/leptoskit/commit/0eb7d37bafde53ad211ab73615c3e912cd325ad9)

Completes three LeptosKit Cloud cluster/build worker and platform capabilities:

- **Managed Postgres backups and restores (`leptoskit_cloud_worker`):** implements `BackupDatabase` (`pg_dump --format=custom --no-owner --no-privileges` with streaming `max_bytes` abort and atomic `.meta.json` ownership/SHA-256 sidecars) and `RestoreDatabase` (ownership + checksum verification, safety backup before restore, locked-down staging restore via `pg_restore`, connection termination + atomic database rename swap with rollback on failure) across both local directory storage (`--backup-dir`) and SigV4 S3/R2 buckets (`--backup-s3-*`), plus expired-backup pruning and destroy cleanup.
- **Real pod network egress telemetry (`leptoskit_cloud_runtime`, `leptoskit_cloud_worker`, `leptoskit_cloud_platform`):** populates `Observed::egress_bytes` from an optional Prometheus/Traefik exposition scrape URL (`--egress-metrics-url` / `Cluster::with_egress_metrics_url`) with automatic fallback to deduplicated kubelet `/api/v1/nodes/{node}/proxy/stats/summary` queries (including interface-level `txBytes` fallback and graceful `None` degradation), and adds `nodes/proxy` + `nodes/stats` read access to `worker_rbac`.
- **Static web-asset SigV4 offload and CDN routing (`leptoskit_cloud_worker`, `leptoskit_cloud_platform`):** adds `--web-assets-s3-*` flags and concurrency-bounded AWS SigV4 `HEAD`-deduplicated immutable `PUT` uploads with accurate `Content-Type` / `Content-Encoding` headers in `build-app`, plus `object_storage.web_assets_public_url` validation, Traefik `/pkg/*` CDN offload manifests, build-worker offload environment wiring, and OpenTofu `cloudflare_r2_custom_domain` generation.

#### Add worker concurrency, batch telemetry, and hibernation

_Owner:_ Ifiok Jr. · _Introduced in:_ [0ac67f4](https://github.com/leptoskit/leptoskit/commit/0ac67f44bbf2ec11dd8324b009a5b858b664f0d7)

Scales the LeptosKit Cloud cluster worker, control-plane telemetry path, idle environment lifecycle, and hosted notifications hub:

- **Concurrent cluster worker (`leptoskit_cloud`, `leptoskit_cloud_worker`, `leptoskit_cloud_app`):** Adds `ShippingSettings.max_cluster_worker_concurrency` (`LEPTOSKIT_CLOUD_MAX_CLUSTER_WORKER_CONCURRENCY`, default `32`, `1..=256`) and backwards-compatible `claim` `max_in_flight` so cluster workers hold multiple leases concurrently across distinct environments while preserving per-environment serialization and keeping build workers strictly single-job. `leptoskit-cloud-worker` adds per-job state files under `jobs/<id>.{marker,result}.json`, `--concurrency` (`LEPTOSKIT_CLOUD_WORKER_CONCURRENCY`, default `16` for cluster workers), and a `Semaphore` + `JoinSet` dispatch loop with graceful in-flight drain.
- **Batched status & metering (`leptoskit_cloud`, `leptoskit_cloud_worker`):** Adds `report_status_batch` (up to `MAX_STATUS_BATCH = 100` environments in one transaction with secret-redaction fast-path) and updates `ClusterRole::report_all` to scrape up to 16 environments concurrently, paginate `cluster_environments`, and submit batched reports with automatic 404 fallback to `report_status`.
- **Zero-footprint idle hibernation (`leptoskit_cloud`, `leptoskit_cloud_app`):** Adds `ShippingSettings.hibernation_after_days` (`LEPTOSKIT_CLOUD_HIBERNATION_AFTER_DAYS`, `0` disables, `1..=3650` enables), queues `SuspendEnvironment` (`Hibernate`) for sleeping zero-replica environments past the threshold during `jobs::sweep` (`Swept.hibernated`), skips hibernated namespaces in `cluster_environments`, and adds `wake_environment` to replay a hibernated environment's saved `ReleaseSpec` while enforcing billing and plan limits.
- **Sharded notifications hub (`leptoskit_cloud`, `leptoskit_cloud_worker`, `leptoskit_cloud_notifications`):** Adds deterministic SHA-256 `shard_for_environment`, optional `shard_index`/`shard_count` parameters on `notification_tenants`, and `--shard-count` / `--shard-index` / `POD_NAME` StatefulSet ordinal derivation on `leptoskit-cloud-notifications`.

#### Responsive HTML emails with `leptoskit_email`

_Owner:_ Ifiok Jr. · _Introduced in:_ [a1483bc](https://github.com/leptoskit/leptoskit/commit/a1483bc734b5615aa5f878d221eeb9d7989959ea)

Adds a new `leptoskit_email` crate (re-exported as `leptoskit::email` behind the `email` feature) modeled on React Email for building responsive, cross-client HTML emails with automatic plain-text fallbacks:

- **Components**: `Html`, `Head`, `Font`, `Style`, `Preview`, `Body`, `Container`, `Section`, `Row`, `Column`, `Heading`, `Text`, `Button`, `Link`, `Img`, `Hr`, `CodeInline`, `CodeBlock`, `Markdown`, `Badge`, `Callout`, `Span`, `Strong`, `Em`, `Br`, and `RawHtml`.
- **Pixel-based Tailwind CSS inlining**: static utilities compile directly into inline `style` attributes in pixels for Outlook compatibility, while `dark:`, `sm:`, `md:`, `max-sm:`, and `hover:` variants emit deduplicated stylesheet rules in `<head>`.
- **Cross-client hardening**: XHTML 1.0 Transitional DOCTYPE, Outlook VML/Office XML 96 DPI scaling, MSO ghost-table container widths, MSO hair-space button padding, Yahoo/AOL body table wrapping, Outlook/Klaviyo `<td>` padding splitting, and spam-filter-safe inbox preheader padding.
- **HTML + plain-text delivery in `leptoskit_auth`**: `Mail` now carries an optional `html` body; `SmtpMailer` sends RFC 2046 `multipart/alternative` messages (`text/plain` fallback + `text/html`), `WebhookMailer` includes `"html"` in its signed JSON payload, and `AuthBuilder::email_renderer` lets apps customize templates (defaulting to `DefaultEmailRenderer`).
- **Branded LeptosKit Cloud emails**: sign-in verification codes, organization invitations, and account security notifications sent from LeptosKit Cloud now use `leptoskit_email` in the cloud console's paper-and-ink palette with dark mode support, mobile responsiveness, and plain-text fallbacks.

### Fixes

- **Build logs are charged what they keep, and bounded in chunks.** A build's log is charged to the build's cap (`ShippingSettings::build_log_cap`) and to its organisation's (`organization_log_cap`) as its chunks are stored, not as the worker sent their lines. A chunk of blank lines used to be kept and charged nothing, so neither cap ever engaged; it now counts like any other. A job's log also has at most `MAX_BUILD_LOG_CHUNKS` (4,096) chunks over all its attempts, whatever their bytes, and a chunk past that is refused with `409 log_full`. _Owner:_ Ifiok Jr. · _Introduced in:_ [0696997](https://github.com/leptoskit/leptoskit/commit/0696997b3d6d4e549e19a8e2b21713da4dbde9f6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Hold a build's reported steps to a bound.** A build worker's report is held to at most 200 steps, whatever it sent. Each step becomes an event of its deployment's and goes on its sheet, and one report could carry as many steps as its output file fits. Past the bound the last step kept says how many were left out, and a step's name is kept to 500 bytes. A report within the bound is kept as it was sent. _Owner:_ Ifiok Jr. · _Introduced in:_ [81054a0](https://github.com/leptoskit/leptoskit/commit/81054a09cf174adcc8509131104b170f42054055) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Hold an organisation's own spend cap to its plan's cap.** An organisation's own spend cap could only be set up to the cap of the plan it was on at the time. When the organisation later moved to a plan with a lower cap, its own cap stayed as it was, so usage was allowed past the new plan's cap. Now, when a plan change moves an organisation to a plan whose cap is lower than its own cap, the own cap comes down to that plan's cap. An own cap that already fits is left as it is, whichever way the organisation moves. _Owner:_ Ifiok Jr. · _Introduced in:_ [ee00cca](https://github.com/leptoskit/leptoskit/commit/ee00cca1030469e08f62ffb4449d4ad503c052c8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Close the control plane's second security review

_Owner:_ Ifiok Jr. · _Introduced in:_ [dedf032](https://github.com/leptoskit/leptoskit/commit/dedf032eb758ec35adc6689619328df598e6c427) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

An upload keeps the size it was begun with, and each archive has its own object key, so no ticket uploads more than the storage cap counted and a swept archive never takes a later upload with it.

`claim` filters by role, organisation and cluster and pages through the queue, so one cluster's or organisation's backlog no longer starves the rest.

A build's log, an organisation's build logs, and the time one attempt at a build may run are all capped (`ShippingSettings::build_log_cap`, `organization_log_cap`, `build_deadline`).

A build's lease past its end no longer renews, logs, or finishes.

A build can only name images in the repository its job was given.

`rollback` is refused while the database's migrations are uncertain.

A removal that failed stays in front of operators, with its reason in `JobSummary::failure`, until it is reconciled or its worker reports it done.

A status report's lines are stored in chunks small enough to read back.

Log lines hide a secret split over a chunk's lines, and write control characters out instead of passing them to a reader's terminal.

- **Invitation mail to one address is limited to five an hour.** Inviting an address again mailed it again and replaced its earlier invitation, so the cap on pending invitations never grew: anyone who could invite could send one address any amount of mail from the platform's sender. An organisation may now send five invitations to one address in an hour. After that, `invite_member` answers `rate_limited` until one of that hour's invitations is an hour old, and changes nothing; other addresses aren't held up. The limit is for each organisation on its own: several organisations can still each send five. _Owner:_ Ifiok Jr. · _Introduced in:_ [2ae5db1](https://github.com/leptoskit/leptoskit/commit/2ae5db1aa020157c4fced7ce54d39c325412e116) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Promote the bootstrap operator once per database.** With `LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL` set, `leptoskit-cloud-control` makes that address an operator while the database has never had one. Before, it did so again at every start or `migrate` that found no operator, so revoking that address was undone by the next start. The promotion now stops once the audit log holds an `operator.bootstrap` or `operator.grant` entry, so `operator revoke` stays final. `operator revoke` says so when it removes the configured address and no operator remains. _Owner:_ Ifiok Jr. · _Introduced in:_ [a53a454](https://github.com/leptoskit/leptoskit/commit/a53a4542f7ffd915ae725ede071581ebb9891300) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### A platform hostname is held until its removal is reported

_Owner:_ Ifiok Jr. · _Introduced in:_ [5debb82](https://github.com/leptoskit/leptoskit/commit/5debb829cfe5edc864b81d75c29f6d5b5dd62c97) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Deleting an environment, or the project that holds it, used to free its platform hostname at once, while the cluster could still serve it until its worker finished the removal.

Another organisation could take the hostname in that window and be served at it to the environment's former visitors.

A placement now outlives its environment, marked `removing`, and keeps the hostname until the cluster's worker reports the removal done or an operator settles it.

A placement being removed isn't counted as an environment its cluster runs, so it doesn't send new work to that cluster.

The `placement_claims` migration (`20261125T222120_placement_claims` on SQLite, `20261125T222243_placement_claims` on Postgres) adds `environment_placements.removing`, `false` for every row a database already has, and removes the foreign key that deleted a placement with its environment.

Its reverse restores that foreign key, so it fails while a removal is still pending.

- **Refuse `rollback` at the spend cap, as `deploy` is.** Once an organisation's usage for the month reaches its spend cap, `rollback` answers `spend_cap_reached` and makes no deployment, as `deploy` does. Until now a rollback could still put an earlier release live past the cap, and bring back a larger scale than the one running. What already runs keeps running: nothing is slept, stopped or deleted. Under the cap, rolling back works as before. _Owner:_ Ifiok Jr. · _Introduced in:_ [ef1837a](https://github.com/leptoskit/leptoskit/commit/ef1837a3eb2b7bd8d5672b5839912d68dd810837) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Keep control-plane tables and authentication dependencies behind the server feature so client types compile independently of database backend features.** Check isolated clients with no backend, SQLite, Postgres, both backends, and WebAssembly. _Owner:_ Ifiok Jr. · _Introduced in:_ [5e39638](https://github.com/leptoskit/leptoskit/commit/5e396387225c6d0f53e7762277214b6e54998208) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### The control plane's sweeper runs with several replicas

_Owner:_ Ifiok Jr. · _Introduced in:_ [1dc5cd4](https://github.com/leptoskit/leptoskit/commit/1dc5cd4261a10990a6b1a49726698cca5f276ed6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A control plane generated with two or more `[control_plane] replicas` was deployed with `LEPTOSKIT_CLOUD_SWEEPER=false`.

A Deployment gives that value to every replica, so none of them ran the background sweeper: a worker's expired lease was not taken back, and expired archives and logs were not deleted.

The generated manifest now sets the variable to `true` whatever the replica count.

The sweeper already lets one replica sweep at a time with a Postgres advisory lock, and `LEPTOSKIT_CLOUD_SWEEPER=false` still switches it off.

The documentation of `LEPTOSKIT_CLOUD_SWEEPER` in `leptoskit_cloud_app` no longer says to set it to `false` on secondary replicas.

The `run_sweeper` setting's documentation in `leptoskit_cloud` no longer tells operators to set it to `false` on secondary replicas.

- **Runtime logs hide the environment's own secrets.** A cluster's worker reports an environment's runtime logs to the control plane, which kept each line as the worker sent it. A process that printed one of the environment's secret values left it readable in the logs by anyone who could view the project. The control plane now opens the environment's current secrets as a report arrives and hides them from its lines and from a failed process's reason, from eight bytes up. A value shorter than that, or one the environment replaced or removed after the process started, is still kept as printed. A report is refused while a secret can't be opened, rather than kept as printed. _Owner:_ Ifiok Jr. · _Introduced in:_ [c3c3a55](https://github.com/leptoskit/leptoskit/commit/c3c3a553b9bc0fb69126dcdb22c1356cb2e13a9e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
