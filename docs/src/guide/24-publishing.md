# Publishing to the stores

Getting an app into a store is where a release usually loses a day. Every store has its own upload API, its own version rules, its own review form, and pages that can only be filled in by hand. `leptoskit publish` does the uploading, and finishes by telling you exactly what is left in each store's dashboard, with the text to paste.

<!-- {=publishingTwoHalves} -->

`lk publish` separates **artifact upload** from **store submission**:

1. **Upload (automated by CLI):** builds the signed release artifact, validates store metadata/icons/screenshots, uploads it to the store API (App Store Connect, Google Play, Meta Horizon, Solana dApp Store, Chrome Web Store, Firefox Add-ons, Edge Add-ons), and writes a machine-readable `next-steps.json` describing what remains.
2. **Submit (human or explicit approval):** review screenshots, privacy declarations, and release notes in the store dashboard (or pass `--submit` where supported) before releasing to end users.

<!-- {/publishingTwoHalves} -->

Today it publishes [browser extensions](../platforms/extension.md) to the Chrome Web Store, Microsoft Edge Add-ons, and addons.mozilla.org, [iOS apps](../platforms/ios.md) to TestFlight and the App Store, [Android apps](../platforms/android.md) to Google Play and the [Solana dApp Store](#the-solana-dapp-store), [Meta Quest apps](../platforms/quest.md) to the [Meta Horizon Store](#the-meta-horizon-store), and [macOS apps](../platforms/macos.md) as notarized downloads or [signed Mac App Store packages](#submit-a-signed-ipa-or-mac-app-store-package).

## An example

Commonplace's extension goes to all three stores. Name them in `leptoskit.toml`, with the IDs from each store's dashboard. Credentials never go in this file:

```toml
[publish.chrome]
publisher_id = "a1b2c3"
item_id = "abcdefghijklmnopabcdefghijklmnop"

[publish.edge]
product_id = "1f9c…"

[publish.firefox]
channel = "listed" # or "unlisted", for a signed add-on you host yourself
```

Then:

```bash
leptoskit publish --dry-run       # build, check, and list what's left; contact no store
leptoskit publish credentials     # which credentials each store needs, and which are missing
leptoskit publish                 # upload to every configured store, as a draft
leptoskit publish chrome --submit # send it to review
```

## Check a release before you build

Check listing lengths, links, icons and screenshots before you start a signed build. These examples check the App Store and Google Play together, then Google Play alone.

```bash
lk publish --preflight app_store play
lk publish --preflight play --build-number 42 --json
```

Omit the store names to check every configured store. Preflight reads local project files. It skips credentials, builds and store requests, and writes no files. Open the public links yourself to verify that they work.

If you keep a counter in `build.json`, use the form `{"build": 42}`. Pass the same number with `--build-number` to check the candidate against it. The JSON report shows the app's `version`, the requested `build_number` and the `checked_in_build`. With `auto`, `build_number` is `null`. Preflight cannot look up the highest build in a store.

In CI, use the exit status to stop on errors. With `--json`, read `ok`, `stores`, `preflight_only`, `errors`, `warnings` and `manual` from standard output. Warnings and manual checks do not fail the command. For example, test reviewer access yourself and verify privacy declarations in each store dashboard.

Once the checks pass, run `lk publish --dry-run` separately to rehearse the store-specific build and packaging steps. A dry run can write files under `.leptoskit/publish/`. Neither command uploads a build.

## Preflight-only stores

The store names `mac_app_store`, `microsoft_store` and `appgallery` are accepted only with `lk publish --preflight`. Microsoft Store and AppGallery uploads are manual. For a separately signed, sandboxed Mac App Store package, use [`lk publish apple --platform macos`](#submit-a-signed-ipa-or-mac-app-store-package). Configure local checks in `leptoskit.toml`.

```toml
[publish.mac_app_store]
app_id = "1234567890" # the app's Apple ID in App Store Connect
team_id = "ABCDE12345" # or set native.apple_team_id
category = "public.app-category.productivity" # an LSApplicationCategoryType

[publish.microsoft_store]
package = "msix" # or "installer"; the default is "msix"
identity_name = "Notes" # Partner Center > Product identity
publisher = "CN=Contoso"
publisher_display_name = "Contoso"

[publish.appgallery]
app_id = "1234567890" # optional AppGallery Connect APP ID
```

```bash
lk publish --preflight mac_app_store microsoft_store appgallery
```

- **Mac App Store (`mac_app_store`)** checks that `app.platforms` includes `macos`, the Apple ID is numeric, the team is a 10-character Apple Developer team, the category is an `LSApplicationCategoryType`, `native.package_id` is set, and `app.version` is three period-separated integers without a pre-release or build metadata. It checks the support URL like `app_store`, warns that the signed app must carry the App Sandbox entitlement (`com.apple.security.app-sandbox`, App Review Guideline 2.4.5(i)), and fails when code push is on, since Guideline 2.4.5(vii) requires Mac App Store apps to get updates only through the Mac App Store. Its manual steps cover the App Store Connect record, signing and uploading the `.pkg`.
- **Microsoft Store (`microsoft_store`)** checks that `app.platforms` includes `windows`. With `package = "msix"`, it checks the Partner Center product identity (`identity_name`, `publisher` starting with `CN=`, `publisher_display_name`) and that `app.version` fits an MSIX version (major 1 to 65535, minor and patch at most 65535, no pre-release or build metadata); with `installer`, it lists the signed installer hosting steps instead. It warns about a desktop screenshot of 1366×768 or larger and the privacy policy, and lists the manual packaging, certification and age rating steps.
- **AppGallery (`appgallery`)** checks that `app.platforms` includes `harmonyos`, code push is off, `native.package_id` is a valid HarmonyOS bundle name, `--build-number` and `build.json` counters are at most 2147483647, and `app.version` is at most 127 bytes. When the HarmonyOS host exists, it checks `AppScope/app.json5` matches the bundle name, version and build number; otherwise it warns to prepare the host. It warns to verify the host's own app icon and lists the manual certificate, profile and upload steps.

Naming one of these stores without `--preflight` fails before reading credentials or building anything. If a project configures only preflight-only stores, `leptoskit publish` points to `--preflight` or an upload store; if upload stores are configured too, `leptoskit publish` publishes those and names the skipped preflight-only targets on stderr. The JSON report lists checked preflight-only targets in `preflight_only`, and each target's manual portal steps appear in the report.

## Upload, then submit

Every store has two steps:

- **Upload.** `leptoskit publish` puts the build where the store keeps it as a draft:
  - in the Chrome Web Store, the item's draft;
  - in Edge Add-ons, the product's draft submission;
  - on addons.mozilla.org, a validated upload;
  - in App Store Connect, a build in TestFlight, for the testers in the groups you name;
  - in Google Play, a draft release on the track you name;
  - for macOS, a notarized `.dmg` and `.zip` in `.leptoskit/publish/macos/`.
  - the Solana dApp Store has no draft: without `--submit`, the signed APK is built, checked, and kept in `.leptoskit/publish/solana/`, and nothing is sent.
  - in the Meta Horizon Store, a draft Quest APK upload on the configured channel (`--draft`), so nothing reaches testers or Production users.

  Nobody else sees it yet.
- **Submit.** `--submit` sends it for review, and then to users. In a terminal, it asks once more first; `--yes` skips the question for scripts, and CI never asks. `--staged` keeps an approved Chrome Web Store version until you publish it by hand.

The store commands above build in release mode before uploading. The separate [Apple artifact command](#submit-a-signed-ipa-or-mac-app-store-package) verifies a signed file you supply.

## Credentials

| Store                  | Environment variables                                                                                                                                                                                                                                                                                                                                                                              | Where to get them                                                                                                                                                                                                         |
| ---------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Chrome Web Store       | `LEPTOSKIT_PUBLISH_CHROME_SERVICE_ACCOUNT`: the JSON key, or its path                                                                                                                                                                                                                                                                                                                              | A Google Cloud service account, added in the developer dashboard under **Account**, **API access**                                                                                                                        |
| Microsoft Edge Add-ons | `LEPTOSKIT_PUBLISH_EDGE_CLIENT_ID` and `LEPTOSKIT_PUBLISH_EDGE_API_KEY`                                                                                                                                                                                                                                                                                                                            | Partner Center's **Publish API** page. Keys expire after 72 days.                                                                                                                                                         |
| addons.mozilla.org     | `LEPTOSKIT_PUBLISH_FIREFOX_JWT_ISSUER` and `LEPTOSKIT_PUBLISH_FIREFOX_JWT_SECRET`                                                                                                                                                                                                                                                                                                                  | The add-on developer hub's **API keys** page                                                                                                                                                                              |
| App Store Connect      | `LEPTOSKIT_PUBLISH_APPLE_ISSUER_ID`, `LEPTOSKIT_PUBLISH_APPLE_KEY_ID`, and `LEPTOSKIT_PUBLISH_APPLE_KEY`: the `.p8` file's path, or its contents                                                                                                                                                                                                                                                   | **Users and Access**, **Integrations**, **App Store Connect API**: a team key with the App Manager role                                                                                                                   |
| Developer ID (macOS)   | `LEPTOSKIT_PUBLISH_MACOS_IDENTITY`: the certificate's name, plus the three App Store Connect variables, which notarize the app                                                                                                                                                                                                                                                                     | A **Developer ID Application** certificate, made in Xcode under **Settings**, **Accounts**, **Manage Certificates**; `security find-identity -v -p codesigning` shows its name                                            |
| Google Play            | `LEPTOSKIT_PUBLISH_PLAY_SERVICE_ACCOUNT`: the JSON key, or its path; and the upload key: `LEPTOSKIT_ANDROID_KEYSTORE` (its absolute path), `LEPTOSKIT_ANDROID_KEYSTORE_PASSWORD`, `LEPTOSKIT_ANDROID_KEY_ALIAS`, `LEPTOSKIT_ANDROID_KEY_PASSWORD`                                                                                                                                                  | A Google Cloud service account with the Google Play Android Developer API turned on, invited in Play Console under **Users and permissions**; the upload key from `keytool -genkeypair`                                   |
| Solana dApp Store      | `LEPTOSKIT_PUBLISH_SOLANA_API_KEY`: a Publisher Portal API key; `LEPTOSKIT_PUBLISH_SOLANA_KEYPAIR`: the publisher wallet's keypair file, or its JSON; and the signing keystore: `LEPTOSKIT_SOLANA_KEYSTORE` (its absolute path, or the keystore itself in `LEPTOSKIT_SOLANA_KEYSTORE_BASE64`), `LEPTOSKIT_SOLANA_KEYSTORE_PASSWORD`, `LEPTOSKIT_SOLANA_KEY_ALIAS`, `LEPTOSKIT_SOLANA_KEY_PASSWORD` | The Publisher Portal's **Settings**, **API keys** (`publish.solanamobile.com`); a new wallet from `solana-keygen new`, dedicated to publishing; a keystore from `keytool -genkeypair` that is **not** the Google Play one |
| Meta Horizon Store     | `LEPTOSKIT_PUBLISH_QUEST_APP_SECRET` (or `LEPTOSKIT_PUBLISH_QUEST_TOKEN`), plus the Android upload key (`LEPTOSKIT_ANDROID_KEYSTORE` or `LEPTOSKIT_ANDROID_KEYSTORE_BASE64`, `LEPTOSKIT_ANDROID_KEYSTORE_PASSWORD`, `LEPTOSKIT_ANDROID_KEY_ALIAS`, `LEPTOSKIT_ANDROID_KEY_PASSWORD`)                                                                                                               | The Meta Horizon Developer Dashboard under **Development**, **API** (App Secret) or an Oculus platform utility user token; the Android upload key from `keytool -genkeypair`                                              |

Set them in the environment, where [Monosecret](secrets.md) can provide them from your keyring or your team's provider, or put them in a TOML file outside the project and pass `--credentials <file>`. A file inside the project is refused unless git ignores it. Values are never printed, in output or in errors. (Xcode prints its own command line, which shows the App Store key's ID and issuer ID, but never the key.)

## The App Store

Your iOS app goes to TestFlight on every upload, and to App Review with `--submit`. If the app has a Safari extension, it is inside the app and goes with it. Create the app once in App Store Connect, then name it:

```toml
[publish.app_store]
app_id = "1234567890" # the Apple ID under App Information
team_id = "ABCDE12345" # or set native.apple_team_id
testflight_groups = ["Internal"]
```

```bash
leptoskit publish app_store          # archive, upload, and add the build to TestFlight
leptoskit publish app_store --submit # also send version app.version to App Review
```

This runs on a Mac with Xcode. An upload:

1. asks App Store Connect for the app's highest build number, and uses the next one. `--build-number 42` picks it instead.
2. builds the app in release mode, then archives it with `xcodebuild`, signed automatically with the API key. You don't install certificates or provisioning profiles; Xcode makes them on first use.
3. uploads the archive, and waits for App Store Connect to process it, which takes from a few minutes to an hour.
4. adds the build to each group in `testflight_groups`. External groups also need Apple's beta review, which the command asks for.

The version is `app.version` (a pre-release label like `-beta.1` is dropped, since Apple takes only numbers), and the build number is the one above. Both are set for the Safari extension too, which Apple requires.

With `--submit`, the command also creates the App Store version (or renames the one you were preparing), sets "What's New" from `store/en-US/release_notes.md`, attaches the build, and submits it for review. Apple refuses the submission until the steps below are done, and says what is missing.

Every upload also fills in the version's page from `store/`: its text, and its screenshots from `store/screenshots/`, replacing the ones there (see [Screenshots from the app](#screenshots-from-the-app)). These stay in App Store Connect's own pages, and the steps after each run list them:

- the version's page: whatever `store/` doesn't have yet;
- App Information: the category and the privacy policy's address;
- App Privacy, the age rating, and export compliance, which are legal declarations for the account holder. Set `ITSAppUsesNonExemptEncryption` in your app's `Info.plist` to answer export compliance in every build;
- App Review's contact details, and a demo account if the app needs signing in.

`--dry-run` checks the configuration and the screenshots, and writes `.leptoskit/publish/ios/ExportOptions.plist`, but doesn't build the app, since an archive needs your signing team.

### Submit a signed IPA or Mac App Store package

If your signing job has already verified the release, pass its file and recorded SHA-256 to `lk publish apple` on a Mac with Xcode. This submits that build for App Review and keeps release manual. For example, check an iOS release locally, then submit it once the account holder has completed the declarations.

```bash
release=(--platform ios --artifact Demo.ipa --sha256 "$IPA_SHA256"
         --app-id 1234567890 --bundle-id com.example.demo --team-id ABCDE12345
         --marketing-version 1.2.3 --build-number 42)
lk publish apple "${release[@]}" --preflight
lk publish apple "${release[@]}" --submit --declarations-confirmed
```

For the Mac App Store, [package the sandboxed app](../platforms/macos.md#package-a-single-app-for-the-mac-app-store) and sign the installer with Mac Installer Distribution. Use `lk publish apple --platform macos --artifact Demo.pkg --sha256 "$PKG_SHA256"` with the remaining flags above and that app's Apple ID and bundle ID. Keep using `lk publish macos` for Developer ID downloads.

Disable CodePush in the project and the packaged app for both stores. Supply `--team-id` unless the project sets `native.apple_team_id` or, for iOS, `publish.app_store.team_id`. If supplied, it must match the configured team. Before reading upload credentials, the command verifies the extracted app's signature and requires an unexpired embedded App Store profile authorizing the same distribution certificate, team and app. It rejects development, device and enterprise profiles and debug entitlements.

The platform must be in `app.platforms`. Match `native.package_id`, the numeric portion of `app.version`, and the positive build number in `build.json` if present. The command checks these against the packaged app and requires a Boolean `ITSAppUsesNonExemptEncryption` answer. It never builds or signs. Supply the SHA-256 from the trusted job that checked the signatures.

Provide `store/en-US/description.md`, `release_notes.md` in the same folder, and `keywords`, HTTPS `support` and `privacy_policy` in `store/listing.toml`. The command replaces the supplied screenshot sets for that platform. Use the iPhone and iPad folders below for iOS and `store/screenshots/mac/` for Mac (1280 × 800, 1440 × 900, 2560 × 1600 or 2880 × 1800). Include at least one set and cover every supported device.

Preflight uses no store credentials. For submission, supply the App Store Connect team key described above through the environment or `--credentials`. Pass `--declarations-confirmed` only after checking privacy, age rating, content rights, export compliance and reviewer access in App Store Connect. The command never answers these for you. It updates the privacy policy only on a single editable App Information record. If only the live record exists, its policy URL must already match.

Run one job per app and platform at a time. After an interruption, repeat the submission with **`--resume`** and the same inputs. It waits for the build without uploading again, even while Apple has no visible record. Processing is checked up to 120 times, 30 seconds apart. Check App Store Connect before starting a fresh upload.

Before attaching any build, the command finds its completed `buildUploads` record and follows `assetFile` to the matching `buildUploadFiles` resource. It requires `attributes.sourceFileChecksums.file.algorithm` to be `SHA_256` and `file.hash` to equal the pinned hexadecimal digest. Apple can omit this field or supply only MD5. In either case the command stops, even for a new upload. A build number alone cannot establish that Apple received the same file.

Multiple matches and unrelated reviews also stop delivery. An exact version already in review or awaiting manual release needs no second submission. After approval, release each platform yourself in App Store Connect.

## Google Play

Your Android app goes to Google Play as an App Bundle, on the track you name:

```toml
[publish.play]
track = "internal" # internal, alpha, beta, production, or a closed track
rollout = 0.1 # with --submit on production: a tenth of users first
```

```bash
leptoskit publish play          # build, sign, and upload a draft release to the track
leptoskit publish play --submit # release it, or start the staged rollout
```

An upload:

1. asks Google Play for the highest version code on any track, and uses the next one. `--build-number 42` picks it instead.
2. builds the App Bundle with Gradle, signed with your upload key. Google Play keeps the key that signs what people install (Play App Signing), so the upload key never reaches users.
3. uploads it, sets the store listing from `store/` (the text, the icon from `app.icon` at 512×512, the feature graphic, and the screenshots, replacing the ones there), and puts the bundle on the track as a draft. With `--submit`, the release goes to everyone on the track, or, on production with `rollout`, to that fraction of users first.

The Gradle script reads the upload key from the four `LEPTOSKIT_ANDROID_*` variables, so the keystore and its passwords stay out of the project. `leptoskit build --release --platform android` signs with the same key, and stops without it: see [Signing a release](24-signing.md). The app's `versionName` is `app.version`.

Before it uploads, the command checks the Gradle script: it must read the version code leptoskit gives it, sign with the upload key, and target API 36, the lowest Google Play takes for new apps and updates. Projects made by an earlier `leptoskit new` get the lines to add in the error.

Google Play can't create an app through its API, and takes API uploads only after the first bundle was uploaded in Play Console. The steps after the first run say so, with the bundle's path. These also stay in Play Console:

- the store listing's images until `store/` has them;
- App content: the privacy policy, and the data safety, content rating, target audience, and ads declarations, which are the account holder's.

### Upload an Android bundle you already signed

If a separate job signs your Android release, use `lk publish play-artifact` to check and upload those exact bytes. Keep the SHA-256 from the trusted signing job. Install the JDK's `jarsigner` and `bundletool` on your PATH, add `[publish.play]`, and check in a `build.json` such as `{"build":42}` beside `leptoskit.toml`.

```sh
lk publish play-artifact --artifact notes.aab --sha256 "$SIGNED_AAB_SHA256" \
  --bundle-id com.example.notes --marketing-version 1.4.0 --build-number 42 \
  --preflight
```

Build the bundle with `android` in `app.platforms` and `codepush.enabled = false`. All modes check the selected project and read the signed bundle itself. It must contain exactly one `base/assets/codepush.json` file with an explicit `"enabled": false`. If the file is missing or disagrees with the project, rebuild and sign a new bundle.

Preflight checks the signature, digest and base manifest locally. The package, version name and version code must match both the command and `native.package_id`, `app.version` and `build.json`. The command never rebuilds the app or advances the counter.

For a draft, set `publish.play.track` to an existing empty track. After the first Play Console upload and the account holder's App content declarations, replace `--preflight` with `--upload-draft --declarations-confirmed`. This leaves the listing alone and keeps the release in draft. New builds must exceed every existing bundle and track version code, including Wear OS.

For drafts and review, supply only `LEPTOSKIT_PUBLISH_PLAY_SERVICE_ACCOUNT`. The command connects directly to Google's production OAuth and Play endpoints. It ignores endpoint and proxy environment overrides and refuses redirects. If the service account key includes `token_uri`, it must be `https://oauth2.googleapis.com/token`.

If the draft commit response is lost, rerun the same draft upload. A matching draft and bundle digest count as success. Any other release on the destination track blocks the draft upload.

### Submit an Android update for review and publish it manually

For an app already fully available in production, you can send the signed bundle directly for Google review. Use this instead of uploading a draft. Remove `publish.play.rollout`. The explicit review track is always `production`, independent of the draft track. First releases, internal testing, existing drafts and partial or halted production rollouts are unsupported.

**Before each submission, the owner must turn on [Managed publishing](https://support.google.com/googleplay/android-developer/answer/9859654) in Play Console and keep it on until manual publication.** The command submits a completed production update. It cannot verify or enable Managed publishing through the Play API. If it is off, Google can publish automatically after approval. Require fresh approval in a protected job for the exact package, version, build, signed digest and production track. Pass the confirmation flags only after the owner checks the setting and declarations.

```sh
lk publish play-artifact --artifact notes.aab --sha256 "$SIGNED_AAB_SHA256" \
  --bundle-id com.example.notes --marketing-version 1.4.0 --build-number 42 \
  --submit --track production --declarations-confirmed --managed-publishing-confirmed \
  --state-dir "$PRIVATE_PLAY_STATE"
```

Use a durable, owner-only directory on a Unix runner (0700, files 0600). The default is `.leptoskit/publish/play-artifact`. Serialize submissions for the app and retain the directory across jobs and interruptions. The command refuses to cancel another review.

Read `observed` in the private receipt `<state-dir>/<package>-production-<build>.json` for the last verified status of this release. The value is `IN_REVIEW`, `APPROVED_NOT_PUBLISHED` (the owner can publish in Play Console), or `PUBLISHED`. Google uses `PUBLISHED` for staged and halted rollouts too. Check Play Console for the actual audience. If a new submission immediately returns `PUBLISHED`, the command saves that observation and fails because public rollout was not requested. An exact release already fully published before submission is recorded without another upload.

After an interruption, repeat the same command with `--resume` and the original state directory. It checks Play again even for older receipts without `observed`, then updates the local receipt without uploading or committing again. A draft, unsent change, rejection, missing release or ambiguous status fails the command. A failed check can leave an earlier observation in place, so check the exit status before treating it as current. If the record is missing or the upload or track change was interrupted, inspect the edit in Play Console before taking further action. Never clear the record to force another upload.

## The Solana dApp Store

The Solana dApp Store distributes Android apps to Solana Mobile's Seeker and Saga phones. Publishing an update is one run of Solana Mobile's official `dapp-store` command line tool, which uploads the APK, mints the release NFT, and submits the release for review. The tool has no draft stage, so `leptoskit publish solana` without `--submit` builds the signed APK, runs every check, and stops — nothing is sent until `--submit`.

The app must already exist in the [Publisher Portal](https://publish.solanamobile.com), matched by the Android package name the APK carries (`native.package_id`). The first app is created in the portal by hand: the account, the publisher profile, KYC or KYB, the publisher wallet, the app details, and the App NFT mint. The steps after each run walk through all of it.

```toml
[publish.solana]
# Everything here is optional:
# rpc_url = "https://your-mainnet-rpc.example" # for the balance check; the public RPC is the default
# cli_version = "1.0.1" # the pinned version of @solana-mobile/dapp-store-cli
```

```bash
leptoskit publish solana          # build the signed APK and check everything; send nothing
leptoskit publish solana --submit # submit the release for review
```

An upload:

1. checks the listing (a name of 25 characters and a short description of 50 at most, and "What's New" written in `store/en-US/release_notes.md`), the listing images from `store/screenshots/`, that the dApp Store keystore isn't your Google Play key, that the build supports `arm64-v8a`, and that the keypair parses;
2. reads the publishing wallet's balance from the Solana RPC and refuses to build under 0.016 SOL, which minting the release NFT costs; an RPC outage is only a warning, and the tool checks the balance again itself;
3. builds the release APK with Gradle, signed with the dApp Store keystore, and copies it to `.leptoskit/publish/solana/`. The keystore's values reach Gradle only in that one build's environment, under the same `LEPTOSKIT_ANDROID_*` names the script reads;
4. with `--submit`, runs `npx --yes @solana-mobile/dapp-store-cli` with the APK, the keypair, and "What's New". The portal API key rides only in that one tool's environment, and the tool's own output is captured rather than echoed.

The store takes an APK (not an App Bundle) of at most 2 GB that supports `arm64-v8a`, signed with a key that must differ from your Google Play upload key — an APK signed with the Play key is rejected. Each update needs a changed `versionName` (`app.version`) and a `versionCode` one higher than the store's, which the portal checks: pass `--build-number <n>` to set it. After `--submit`, updates are reviewed in 1 to 2 business days (a new app takes 3 to 4), and the result arrives by email. If a review is rejected, the email names the cause — most often a publisher site that doesn't load or Terms of Use and privacy policy addresses that aren't public — and fixing it is a step the run prints.

### Check a signed Solana APK

If another job already signed your Android app, check that exact file before approving review. Run this in the app directory with Android SDK `apksigner`, `aapt` and Java on a trusted `PATH`. Supply the approved SHA-256 values as 64 hex digits from your release records.

```bash
lk publish solana-artifact --preflight \
  --artifact release.apk --package com.example.app \
  --version-name 1.2.3 --version-code 42 --sha256 "$APK_SHA256" \
  --certificate-sha256 "$SOLANA_CERT_SHA256" \
  --play-upload-sha256 "$PLAY_UPLOAD_SHA256" \
  --play-app-signing-sha256 "$PLAY_APP_SIGNING_SHA256" \
  --app-mint "$APP_MINT" --publisher "$PUBLISHER_ADDRESS" \
  --whats-new "Improved offline search"
```

Preflight works offline without credentials. It checks the signed APK against the project and the approved build, requires `arm64-v8a`, and rejects either Google Play certificate. The native publisher accepts APKs up to 64 MiB. Disable CodePush in the project and in the APK's `assets/codepush.json`. The archive must contain exactly one copy of that file, at most 1 MiB after decompression.

**Submission is disabled until a compatible native publisher revision is approved.** The `--submit` path requires a Unix runner with a protected lock for the publisher revision, version and binary digest. Use MonoSecret to provide `LEPTOSKIT_PUBLISH_SOLANA_API_KEY` and `LEPTOSKIT_PUBLISH_SOLANA_KEYPAIR` (the 64-byte wallet JSON array) only for submission. Confirm the first listing, KYB, wallet funding, spending, App NFT, exact release and immediate public availability on approval. See `lk publish solana-artifact --help` for the individual flags.

Keep one persistent, runner-owned directory with mode `0700` for `--state-dir` across all runs. Each package and version code can start only once. Use `--submit --resume` with identical inputs only when the command explicitly reports an acknowledged interruption. Both `checkpoint.json` and `strict.json` must be intact and match the same release and session. If the response is lost, a transaction is pending or the state is unavailable, check the portal and wallet history before taking further action. Never clear the state or switch directories to retry.

## The Meta Horizon Store

Quest apps upload to a Meta Horizon Store release channel (`alpha`, `beta`, `rc`, `store`, or a subchannel like `alpha:quest3only`) through Meta's `ovr-platform-util` command. Add a `[publish.quest]` table with your Meta Horizon App ID:

```toml
[publish.quest]
app_id = "1234567890123456"
# Optional:
# channel = "alpha"              # alpha, beta, rc, store (Production), or a subchannel
# age_group = "teens_and_adults" # teens_and_adults, mixed_ages, or children
# draft = false                  # set true to always pass --draft even with --submit
# obb = "dist/main.obb"
# assets_dir = "assets/dlc"
# debug_symbols_dir = "target/quest-symbols"
```

```bash
leptoskit publish quest --dry-run # check everything, build and upload nothing
leptoskit publish quest           # build the signed APK, upload as a draft
leptoskit publish quest --submit  # upload to the channel, not as a draft
```

An upload:

1. checks that `platforms` includes `quest`, that `app_id` is set, that any optional `obb`, `assets_dir`, and `debug_symbols_dir` paths exist, that the Android Gradle script accepts `leptoskit.versionCode` and signs release builds for `arm64-v8a` without `x86` or `x86_64`, and that either `LEPTOSKIT_PUBLISH_QUEST_APP_SECRET` (preferred) or `LEPTOSKIT_PUBLISH_QUEST_TOKEN` is set alongside the upload keystore variables;
2. prepares the Quest host and builds the release APK with Gradle (`assembleRelease`), passing the keystore values only to that Gradle invocation, and copies the APK to `.leptoskit/publish/quest/app-release.apk`;
3. invokes `ovr-platform-util upload-quest-build` (or the executable set in `LEPTOSKIT_OVR_PLATFORM_UTIL`) with `-a`, `-s` / `-t`, `--apk`, `-c`, `--age-group` (mapped to `TEENS_AND_ADULTS`, `MIXED_AGES`, or `CHILDREN`), `-n` (from `store/en-US/release_notes.md`), and `--draft` unless `--submit` is passed with `age_group` set and `draft = false`. Secret values are redacted from error output if the command fails.

`ovr-platform-util` uploads the binary and release notes only. Store listing copy, cover art, Data Use Checkup, age ratings, and submitting a build for Meta Horizon Store / VRC review stay in the [Meta Horizon Developer Dashboard](https://developers.meta.com/horizon/manage/); every run prints the remaining steps for your app. See [Meta Quest](../platforms/quest.md) for headset builds and [Meta Horizon extension](../platforms/horizon.md) for Horizon Worlds TypeScript UI and MHCP web-zip submissions.

## A notarized macOS download

A Mac opens an app downloaded from the web only if it is signed with a Developer ID and notarized by Apple. `leptoskit publish macos` does both, for download from your own site or a GitHub release:

```toml
[publish.macos]
distribution = "developer_id"
github_release = "you/notes" # optional: --submit attaches the files here
```

```bash
leptoskit publish macos          # build, sign, notarize, and staple
leptoskit publish macos --submit # also attach them to release v<app.version>
```

This runs on a Mac with Xcode and the Developer ID certificate in its keychain. It builds the app in release mode, and then, on a copy in `.leptoskit/publish/macos/`:

1. sets its version to `app.version` (and its build number, with `--build-number <n>`);
2. signs the Safari extension inside it, then the app, with the hardened runtime and a secure timestamp. The app's entitlements let it run your app's machine code (`com.apple.security.cs.allow-unsigned-executable-memory`), which the hardened runtime otherwise refuses;
3. makes a `.dmg`, signs it, and sends it to Apple's notary service, which takes a few minutes. If Apple refuses it, the error gives the `xcrun notarytool log` command that shows why;
4. staples Apple's ticket to the `.dmg` and the app, so they open without a network connection, and zips the app.

With `github_release` and `--submit`, the `.dmg` and `.zip` are attached to the GitHub release `v<app.version>`, which is made if it's missing; this uses the `gh` command, signed in. Without `github_release`, put the `.dmg` wherever people download your app; the steps after each run remind you.

**An app that receives push** (`[native.macos] aps-environment`) also needs `[native.macos] provisioning-profile`, and for a download it must be a **Developer ID** profile for the app's bundle id with the Push Notifications capability, together with `aps-environment = "production"`. `leptoskit publish macos` checks that the profile file is there before it builds anything, copies it into the app as `Contents/embedded.provisionprofile`, and signs the app with the push entitlement and your `LEPTOSKIT_PUBLISH_MACOS_IDENTITY`. It does not read the profile, so one that does not match the bundle id or lacks the capability is reported by macOS when the notarized app is first launched: open the app once before you publish it. `LEPTOSKIT_MACOS_IDENTITY` is a different variable: it names the certificate for local builds only ([signing](24-signing.md#macos-apps-that-receive-push)). The notifications service that pushes to this build must run with `LEPTOSKIT_NOTIFICATIONS_APNS_ENVIRONMENT=production`.

The Developer ID download host does not enable App Sandbox. For the Mac App Store, run `lk publish --preflight mac_app_store` to check local inputs and list the portal steps. Disable code push and verify the signed app carries the App Sandbox entitlement. Submit the separately signed `.pkg` with [`lk publish apple --platform macos`](#submit-a-signed-ipa-or-mac-app-store-package).

## What to do next

Some steps have no API: the Chrome Web Store's listing and privacy practices, Edge's store listing, the first version of a new Firefox add-on, and the App Store's privacy and age rating answers. Every run, including `--dry-run`, ends with them, store by store:

```text
chrome: Commonplace 1.4.0 is uploaded as a draft.

  2. Fill in the privacy practices: the single purpose, a justification for each permission, and the privacy policy's address.
     Open   https://chrome.google.com/webstore/devconsole/a1b2c3/abcdefghijklmnopabcdefghijklmnop/edit/privacy
     activeTab: Reads the page you're on, only when you press the toolbar button or the shortcut, so you can clip from it.
     …
```

Each step says what to do, where, what to enter, why the API can't do it, and how you'll know it's done. Steps marked **(you, the account holder)** are the account holder's own: signing in, accepting agreements, legal declarations, choosing a license, and deciding to release. The same steps are written to `.leptoskit/publish/next-steps.md`, and as JSON to `next-steps.json`, which `--json` also prints.

## Keep the listing with the code

A store's listing text lives in a `store/` folder in your project, so it's reviewed like code. Each upload sends what the store's API takes, and the steps paste the rest:

```text
store/
├── listing.toml          name, keywords, privacy_policy, homepage, support, category
├── permissions.toml      one sentence per permission, for reviewers
├── en-US/
│   ├── summary.md        a sentence or two
│   ├── description.md
│   └── release_notes.md
└── screenshots/
    └── screenshots.toml  the screens `leptoskit publish screenshots` captures
```

```toml
# store/listing.toml
privacy_policy = "https://notes.example.com/privacy"
support = "https://notes.example.com/help"
category = "Productivity"
keywords = ["notes", "research", "quotes"]
```

What goes up with each upload:

| Store                  | Uploaded from `store/`                                                                                                        | Left for the steps                                                        |
| ---------------------- | ----------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------- |
| App Store              | description, keywords, summary (as promotional text), support and homepage addresses, privacy policy, What's New, screenshots | category                                                                  |
| Google Play            | name, summary (as the short description), description, release notes, icon, feature graphic, screenshots                      | nothing in the listing                                                    |
| addons.mozilla.org     | name, summary, description, screenshots                                                                                       | privacy policy                                                            |
| Solana dApp Store      | What's New, as the tool's text                                                                                                | the whole listing: the portal's form and its images                       |
| Meta Horizon Store     | release notes, via `ovr-platform-util -n`                                                                                     | store listing, cover art, Data Use Checkup, age rating, review submission |
| Chrome Web Store, Edge | release notes, on Edge                                                                                                        | the whole listing, screenshots too: their APIs don't edit it              |

Text a store would refuse as too long fails before anything is built: Google Play takes an 80-character summary and a 30-character name, the App Store 100 bytes of keywords and a 170-character summary, addons.mozilla.org a 250-character summary, and the Solana dApp Store a 25-character name and a 50-character short description.

```toml
# store/permissions.toml
activeTab = "Reads the page you're on, only when you press the toolbar button, so you can clip from it."
storage = "Keeps your sign-in and your chosen project on this device."
```

A permission without a sentence shows up in the steps as one to write. Store reviewers reject permissions they can't see a reason for more often than anything else.

## One icon for every platform

A missing icon size is the most common reason a store turns an app away, and every platform wants different ones. Point `app.icon` at one square image, and every build makes the rest — or use `[app.icons]` for Flutter-style per-platform images, adaptive layers, and a notification icon:

```toml
[app]
icon = "assets/icon.svg" # or a PNG, 1024×1024 or larger

# Richer form (overrides `app.icon` when `image` is set):
[app.icons]
image = "assets/icon.svg"
notification = "assets/notification.png"

[app.icons.android]
adaptive_background = "#FFFFFF"

[app.icons.ios]
dark = "assets/icon-dark.png"
tinted = "assets/icon-tinted.png"

[app.icons.web]
maskable = "assets/maskable.png"

[app.icons.extensions.my_tool]
flavor = "beta"
```

| Platform  | What the build makes                                                                                                                         |
| --------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| iOS       | The app's asset catalog with a 1024×1024 icon, laid over white, since the App Store refuses transparency; optional dark / tinted appearances |
| Android   | Launcher icons for every density, an adaptive icon, and optional `ic_notification` drawables for the status bar                              |
| macOS     | `AppIcon.icns`, from 16 to 1024 pixels, inside the app                                                                                       |
| Windows   | `AppIcon.ico` with common window sizes                                                                                                       |
| Linux     | hicolor PNG sizes under `icons/hicolor/`                                                                                                     |
| Web       | favicon, apple-touch, and maskable PNGs                                                                                                      |
| Extension | The 16, 32, 48, and 128 pixel icons, in the manifest                                                                                         |

An SVG is drawn at 1024 pixels; its text isn't, so turn text into shapes first. Design the image to work as a square: iOS rounds its corners, and Android crops it to a circle or another shape. The notification image should be a white silhouette on transparent; when present, the notifications plugin uses `@drawable/ic_notification`. Without `app.icon` / `[app.icons]`, the steps after `leptoskit publish` ask for one.

Projects made before `app.icon` add one line to `android/app/build.gradle.kts`, in the main source set, so the launcher icons reach the app; the Android build warns until it's there:

```kotlin
res.directories += "../../.leptoskit/android/res"
```

## A launch screen

Between the tap on the icon and the app's first screen, iOS and Android show a launch screen, and the web build can inject one into `index.html`. Without one, it's blank: a white flash before a dark app, or the system's default. Give `app.launch_screen` (also `[app.splash]`) a background colour and, if you like, an image to center on it:

```toml
[app.launch_screen]
background = "#0b0c10"
background_dark = "#000000" # optional: while the system is dark
image = "assets/branding/mark.svg" # optional: a square PNG or SVG, 1024×1024 or larger
image_size = 160 # optional: the image's side, in points and dp
branding = "assets/branding/wordmark.svg" # optional
fullscreen = true

[app.launch_screen.android_12]
background = "#0b0c10"
icon_background = "#111111"

[app.launch_screen.animated]
rive = "assets/splash.riv"
until = "manual" # or "first_frame"

[app.launch_screen.extensions.my_tool]
campaign = "winter"
```

| Platform          | What the build makes                                                                                                                                       |
| ----------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| iOS               | A `LaunchBackground` colour and a `LaunchImage` at 1×, 2×, and 3× in the app's asset catalog, named by `UILaunchScreen` in the generated `Info.plist`      |
| Android 12 and up | A launch theme for the launcher activity with the splash screen's background and icon; optional `[android_12]` overrides                                   |
| Android 8 to 11   | The same theme's window background: the colour with the image centered at `image_size` dp, replaced by your theme's background once the first screen draws |
| Web               | Splash CSS/HTML under `/splash/`, injected into `index.html`, faded out once the app's first render is painted                                             |

The image is read like `app.icon`: an SVG is drawn at 1024 pixels, so turn its text into shapes. Android 12 and later crop it to a circle two thirds the size of its canvas, so keep what matters in the middle. Without `image`, iOS shows the colour alone and Android 12 shows your app icon on it. Set `android`, `ios`, or `web` to `false` to skip a platform. macOS, Windows, and Linux have no cold-start splash; HarmonyOS's is not generated yet.

When `animated.until = "manual"`, call `leptoskit::splash::hold()` before the first screen and `leptoskit::splash::dismiss()` once initialization finishes. On the web, a held splash also stays over the first render until `dismiss()`.

The launch theme extends your application's own theme, from `android:theme` on `<application>` in `android/app/src/main/AndroidManifest.xml`, and only the launcher activity uses it. If that activity sets a theme of its own, the build warns and leaves it alone. Projects made before `app.icon` need the `res.directories` line above for the launch screen too.

## Screenshots from the app

Every store wants screenshots at its own sizes, and they go stale with every design change. `leptoskit publish screenshots` captures them from the app, into `store/screenshots/<size>/`, replacing the ones it made before. Name the sizes and the screens in `store/screenshots/screenshots.toml`:

```toml
url = "http://127.0.0.1:3000" # the app, as `leptoskit dev` serves it

[devices.chrome-1280x800] # the Chrome Web Store and Edge
viewport = [1280, 800]

[devices."iphone-6.9"] # the App Store's largest iPhone size
simulator = "iPhone 17 Pro Max"

[devices.android-phone] # Google Play
android = "emulator-5554"

[[screenshot]]
name = "library"
route = "/library"
# On the phones, the app starts at its first screen; these reach this one.
steps = [{ action = "tap", locator = { by = "text", value = "Library" } }]
wait_for = { by = "text", value = "Your library" }
```

```bash
leptoskit dev                           # in another terminal: browser sizes
leptoskit publish screenshots --dry-run # list the files it would make
leptoskit publish screenshots
```

- **A browser size** (`viewport`, and `scale` for a high-density screen) opens each screen's `route` in headless Chrome at exactly that size. It needs Chrome and chromedriver.
- **A simulator or Android size** launches your installed app, takes the screen's `steps`, and captures the app. The steps are the same ones [`leptoskit device`](../platforms/readme.md) and control documents use, so they need Appium with the platform's driver, a booted simulator or running emulator, and the app installed on it.
- A screen's `devices` list limits it to some sizes. Files are numbered in the order the screens are listed: `01-library.png`, `02-…`.

Each size's name says which store it is for, and `leptoskit publish` uploads the folders it knows, so name the sizes from this list. Each upload replaces the store's screenshots for that size with the folder's, in file name order:

| Folder                                  | Store and size                                                         |
| --------------------------------------- | ---------------------------------------------------------------------- |
| `iphone-6.9`                            | App Store, 6.9-inch iPhone: 1320×2868, 1290×2796, or 1260×2736         |
| `iphone-6.5`                            | App Store, 6.5-inch iPhone: 1284×2778 or 1242×2688                     |
| `iphone-6.3`                            | App Store, 6.3-inch iPhone: 1206×2622 or 1179×2556                     |
| `iphone-6.1`                            | App Store, 6.1-inch iPhone: 1170×2532, 1125×2436, or 1080×2340         |
| `iphone-5.5`, `iphone-4.7`              | App Store, iPhones with a Home button: 1242×2208, and 750×1334         |
| `ipad-13`                               | App Store, 13-inch iPad: 2064×2752 or 2048×2732                        |
| `ipad-12.9`, `ipad-11`, `ipad-10.5`     | App Store, older iPads, at the sizes App Store Connect lists for them  |
| `android-phone`                         | Google Play, phone screenshots                                         |
| `android-tablet-7`, `android-tablet-10` | Google Play, 7-inch and 10-inch tablet screenshots                     |
| `play-feature-graphic`                  | Google Play's feature graphic: one 1024×500 image, which you make      |
| `solana-icon`                           | Solana dApp Store's icon: one 512×512 image, no transparency           |
| `solana-banner`                         | Solana dApp Store's banner: one 1200×600 image                         |
| `solana-previews`                       | Solana dApp Store's previews: 4 to 8 images, all one size              |
| `chrome-1280x800`, `chrome-640x400`     | addons.mozilla.org (uploaded); the Chrome Web Store and Edge (by hand) |

App Store sizes may be upright or on their side. App Store Connect asks for the 6.3-inch iPhone size, and the 13-inch iPad for an app that runs on iPad, which leptoskit's iOS apps do; it scales those down for the smaller sizes. Google Play takes up to 8 screenshots per size, each side 320 to 3840 pixels and the long side at most twice the short one, and asks for at least two phone screenshots. addons.mozilla.org uses the first of the `chrome-` sizes that has screenshots, for a listed add-on.

Before anything is built or uploaded, and with `--dry-run` too, every image is checked against its store: the size, how many (10 per App Store size, 4 to 8 of one size for the Solana dApp Store's previews), and transparency, which the App Store, Google Play, and the Solana dApp Store's icon refuse. A PNG saved with an alpha channel but no transparent pixels is sent without the channel. A folder leptoskit doesn't know is refused, so a misspelled size isn't silently left out, and `leptoskit publish screenshots` refuses one in `screenshots.toml` before capturing anything. The Chrome Web Store and Edge have no API for images, so their steps name the folder to upload from.

## Publish from CI

`leptoskit new` writes `.github/workflows/release.yml`, a GitHub Actions workflow that runs `leptoskit publish` when you push a version tag. It does nothing until `leptoskit.toml` has a `[publish]` table, so it's safe to keep. A project made before it was written gets one with:

```bash
leptoskit publish workflow
```

1. Add each credential `leptoskit publish credentials` lists as a repository secret, under the same name (**Settings**, **Secrets and variables**, **Actions**). Four are files, stored base64-encoded instead:
   - `LEPTOSKIT_ANDROID_KEYSTORE_BASE64`: the upload keystore (`base64 -i upload.jks`), in place of `LEPTOSKIT_ANDROID_KEYSTORE`;
   - `LEPTOSKIT_SOLANA_KEYSTORE_BASE64`: the dApp Store signing keystore (`base64 -i dappstore.jks`), in place of `LEPTOSKIT_SOLANA_KEYSTORE`;
   - `LEPTOSKIT_MACOS_CERTIFICATE_BASE64` and `LEPTOSKIT_MACOS_CERTIFICATE_PASSWORD`: the Developer ID certificate, exported from Keychain Access as a `.p12`, and its password.
2. Raise `app.version`, commit, and tag the commit with the same version:

   ```bash
   git tag v1.4.0 && git push origin v1.4.0
   ```

The workflow runs on a Mac, checks that the tag matches `app.version`, installs the CLI version that wrote it, and sets up only what the configured stores need: the Android SDK and upload key for Google Play, Node and the dApp Store signing key for the Solana dApp Store, the certificate for a macOS download. A tag only uploads. To submit, run the workflow by hand from the **Actions** tab with **submit** checked. The run's summary shows "What to do next", and the macOS download is kept with the run.

## Let an agent finish the release

`leptoskit skill install` gives coding agents, such as Claude Code, leptoskit's skill for the version of the CLI you have. Its publishing guide walks an agent through a release: run the dry run and fix what fails, upload, then work through the steps in each dashboard with computer use. The agent stops for every step marked for the account holder, and never submits without being told to.

```bash
leptoskit skill install          # into .claude/skills and .agents/skills in this project
leptoskit skill install --global # for every project
leptoskit skill                  # print it, to paste into any agent
```

## What doesn't work yet

- **The Chrome Web Store and Edge screenshots** are uploaded by hand, since their APIs take no images. The steps name the folder.
- **Screenshots in other languages:** each upload sends the `en-US` screenshots, which the stores show in every language without their own.
- **Microsoft Store and AppGallery** support local preflight checks only. Upload through their portals.
- **Mac App Store signing** is a separate step. The Apple artifact command accepts a finished package. Safari's extension ships inside your iOS app, so it goes through the App Store with the app.
- **A brand new Firefox add-on** needs its first version submitted on the site. After that, `leptoskit publish firefox --submit` adds versions.
