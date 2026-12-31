# Releasing to the Stores

`leptoskit publish` (`lk publish`) builds the app, uploads it to each configured upload target, and writes **What to do next** (`.leptoskit/publish/next-steps.json` and `.md`) detailing every step a store API cannot perform.

<!-- {=publishingTwoHalves} -->

`lk publish` separates **artifact upload** from **store submission**:

1. **Upload (automated by CLI):** builds the signed release artifact, validates store metadata/icons/screenshots, uploads it to the store API (App Store Connect, Google Play, Meta Horizon, Solana dApp Store, Chrome Web Store, Firefox Add-ons, Edge Add-ons), and writes a machine-readable `next-steps.json` describing what remains.
2. **Submit (human or explicit approval):** review screenshots, privacy declarations, and release notes in the store dashboard (or pass `--submit` where supported) before releasing to end users.

<!-- {/publishingTwoHalves} -->

**Never pass `--submit` unless the user explicitly asks to release to end users.**

## Release workflow, step by step

1. **Preflight.** Run `lk publish --preflight` before loading credentials. For CI, add `--json` and stop on a nonzero exit. Review warnings and manual checks separately. Preflight checks local files only and never builds or uploads. The store names `mac_app_store`, `microsoft_store`, and `appgallery` require `--preflight`. Microsoft Store and AppGallery uploads are manual. Use `lk publish apple --platform macos` for a separately signed package containing a sandboxed Mac app. Keep `lk publish macos` for Developer ID downloads.
2. **Dry run:** Run `lk publish --dry-run`. It builds packages and validates listings, icons, and screenshots without touching store APIs. Fix every error first.
3. **Credentials:** Run `lk publish credentials`. It reports which environment variables are present or missing and where to create them. **Never create developer credentials yourself and never ask users to paste secrets in chat.**
4. **Upload:** Run `lk publish <stores>` (e.g. `lk publish chrome firefox edge`, `lk publish app_store`, `lk publish play`, `lk publish quest`, `lk publish solana`, `lk publish macos`). Override auto-incremented build numbers with `--build-number <n>`.
5. **Complete remaining dashboard steps:** Read `.leptoskit/publish/next-steps.json`. Each item has `store`, `by` (`agent` or `person`), `what`, `url`, `enter`, `why`, and `done_when`.
   - For `by: "agent"` steps: follow the computer-use rules below.
   - For `by: "person"` steps: stop, show the user the exact `url` and requirements, and wait for confirmation.
6. **Verify the upload.** Check the existing `next-steps.json` against the store dashboard. Use `lk publish --preflight` for local checks. Running `lk publish <stores>` again can upload another build.
7. **Submit when approved:** Only after explicit user confirmation, run `lk publish <stores> --submit` (pass `--yes` in non-interactive scripts).

## Release signing environment variables

`lk build --release --platform android|quest|ios|macos` reads signing keys strictly from environment variables (never store keys in the repo and never pass `--unsigned` for a store release):

<!-- {=releaseSigningEnvVars} -->

| Platform                 | Environment variables                                                                                                                                                                             |
| ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Android**              | `LEPTOSKIT_ANDROID_KEYSTORE` (base64 or path), `LEPTOSKIT_ANDROID_KEYSTORE_PASSWORD`, `LEPTOSKIT_ANDROID_KEY_ALIAS`, `LEPTOSKIT_ANDROID_KEY_PASSWORD`                                             |
| **iOS**                  | `LEPTOSKIT_IOS_CERTIFICATE_P12`, `LEPTOSKIT_IOS_CERTIFICATE_PASSWORD`, `LEPTOSKIT_IOS_PROVISIONING_PROFILE`, `LEPTOSKIT_IOS_TEAM_ID`                                                              |
| **macOS**                | `LEPTOSKIT_MACOS_CERTIFICATE_P12`, `LEPTOSKIT_MACOS_CERTIFICATE_PASSWORD`, `LEPTOSKIT_MACOS_NOTARY_KEY`, `LEPTOSKIT_MACOS_NOTARY_KEY_ID`, `LEPTOSKIT_MACOS_NOTARY_ISSUER`                         |
| **Code Push**            | `LEPTOSKIT_CODEPUSH_SIGNING_KEY` (publisher Ed25519 key pinned in `codepush.public_keys`), `LEPTOSKIT_CODEPUSH_APPROVER_KEY` (independent reviewer key pinned in `codepush.provenance.approvers`) |
| **Desktop Auto-Updater** | `LEPTOSKIT_UPDATER_SIGNING_KEY` (Ed25519 signing key pinned in `[updater].public_keys` for `lk updater release`; required by default on macOS and Windows, optional on Linux)                     |

<!-- {/releaseSigningEnvVars} -->

## Listings & screenshots

- Listing copy lives in `store/`: `listing.toml`, `en-US/summary.md`, `en-US/description.md`, `en-US/release_notes.md`, and `permissions.toml`. Always add missing copy into those files rather than typing one-off text in dashboards.
- Capture store screenshots with `lk publish screenshots` (configured in `store/screenshots/screenshots.toml`, saved to `store/screenshots/<size>/` using valid size names like `iphone-6.3`, `ipad-13`, `android-phone`, `android-tablet-7`, `android-tablet-10`, `play-feature-graphic`, `solana-icon`, `solana-banner`, `solana-previews`, `chrome-1280x800`). App Store, Google Play, and Firefox upload screenshots automatically; Chrome Web Store, Edge, and Solana require uploading the generated folder in the dashboard.

## Computer use in store dashboards

- **Sign-in / 2FA:** Stop whenever a page asks for login or 2FA; ask the user to sign in in the browser.
- **Screenshot first, paste verbatim:** Match fields by visible label, paste `enter` values without rewording, save, and screenshot again to verify persistence.
- **Stop for legal/financial steps:** Agreements, payments, tax forms, age/content ratings, privacy/data-safety certifications, or unexpected prompts belong to the user.
- **Never click the dashboard's own Publish/Submit button:** Release through `lk publish --submit` once approved.

## Per-store notes

- **Chrome Web Store** (`chrome.google.com/webstore/devconsole`): One-time item creation & fee by account holder. Justify every permission in `store/permissions.toml`; prefer `activeTab` over broad host permissions.
- **Microsoft Edge Add-ons** (`partner.microsoft.com/dashboard/microsoftedge/overview`): API keys expire every 72 days (account holder refreshes).
- **Firefox Add-ons** (`addons.mozilla.org/developers/`): First submission uploads `.leptoskit/extension/firefox.zip` and `.leptoskit/extension/firefox-source.zip` (reproducible via `BUILD.md`) and picks a license; subsequent versions submit via CLI. Set `[extension.firefox].data_collection`.
- **App Store Connect** (`appstoreconnect.apple.com/apps`): Needs macOS + Xcode. Account holder creates app once and puts Apple ID in `[publish.app_store].app_id`. Provide working demo account when auth is enabled and clear `NS*UsageDescription` strings. Set `ITSAppUsesNonExemptEncryption` in `Info.plist`.
- **Google Play** (`play.google.com/console`): Account holder creates app once, invites service account under Users and permissions, and uploads the very first `.aab` manually; subsequent uploads use the API.
- **Solana dApp Store** (`publish.solanamobile.com`): Account holder completes publisher profile/KYC/App NFT mint once and funds publishing wallet (~0.02 SOL). Use a dedicated release key distinct from Google Play. `--submit` invokes Solana Mobile's `dapp-store` CLI.
- **Meta Horizon Store (Quest)** (`developers.meta.com/horizon/manage/`): Uses `LEPTOSKIT_PUBLISH_QUEST_APP_SECRET` or `LEPTOSKIT_PUBLISH_QUEST_TOKEN` plus Android keystore and `ovr-platform-util`. Uploads as `--draft` unless `--submit` + `age_group` are set; final review submission happens in the Meta dashboard.
- **macOS Developer ID:** `lk publish macos` signs, notarizes, and staples `.dmg` and `.zip` in `.leptoskit/publish/macos/`. With `[publish.macos].github_release`, `--submit` attaches them to GitHub release `v<version>`.

## Releasing from CI

- `.github/workflows/release.yml` (scaffolded by `lk new` or `lk publish workflow`) runs `lk publish` on `v<version>` tags (and `--submit` on manual workflow dispatch).
- Bump `app.version`, commit, tag `v<version>`, and push. Never resubscribe/resubmit while a store review is pending.
