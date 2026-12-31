# Code push

<!-- {=codePushOverview} -->

For internal iOS, Android, macOS, Windows, or Linux builds, or direct Android and desktop distributions, you can use signed code push releases to deliver UI and guest-logic updates without rebuilding the native shell. On desktop, code push supports seamless in-app hot refresh without restarting the process as well as `next-launch` and `force-restart` activation modes, plus automatic cleanup of old bundles. Run `lk native bundle` to compile the WebAssembly guest, `lk codepush release` to sign it (with optional compact `LKD2` binary deltas), and `lk codepush publish --cloud` (for LeptosKit Cloud) or `--endpoint`/`--bucket` (for S3/CDN) to upload it. The host verifies the signature and runtime requirements and rolls back a failed launch. Interpreting WebAssembly does not authorize downloaded code. Confirm that your distribution permits the update before publishing.

<!-- {/codePushOverview} -->

When a [flavor](46-flavors.md) is active, `--channel` defaults to the flavor's `codepush.channel` instead of `production`.

Generated iOS, Android, macOS, Windows, and Linux hosts all support over-the-air code push updates; HarmonyOS and watch hosts do not run code push yet. For shipping full native desktop binaries (new native plugins, OS entitlements, or host upgrades), see [Native desktop auto-updater](#native-desktop-auto-updater) below.

To see a release's whole life in one process — signing, serving, staging on a device, a delta, refusing a release that crashes, and mirroring a channel to a bucket — run the `release_lifecycle` example in [`leptoskit_codepush`](https://github.com/leptoskit/leptoskit/tree/main/crates/leptoskit_codepush/examples/release_lifecycle.rs): `cargo run -p leptoskit_codepush --example release_lifecycle`.

## Choose a release route

Before publishing an update, check whether the native app people have installed can run it and whether its distribution allows code push. For example, to plan the first iOS App Store build, save this as `release.json` with your target, package ID, full Git commit ID, version and build number.

```json
{
	"app_id": "com.example.notes",
	"target": "ios",
	"platform": "ios",
	"distribution": "app-store",
	"intent": "bootstrap",
	"candidate": {
		"commit": "0123456789abcdef0123456789abcdef01234567",
		"version": "1.0.0",
		"build": 1
	},
	"shipped": null
}
```

Run `lk release plan --input release.json` from the app's repository root. It works offline and prints the request with a stable `release_id`, a `route` and a list of `reasons`. This example returns `store`. Save the decision by ID so a retry of the same build can resume. The planner never signs, uploads or publishes anything.

- **`store`** requires a reviewed native release. The first build, disabled code push, unknown changes and missing compatibility evidence take this route. So do the App Store (`app-store`), Mac App Store (`mac-app-store`) and Google Play (`google-play`), even for a Wasm-only change.
- **`ota`** requires a verified guest change on an existing native line. Only use `internal` on iOS or Android, or `direct` on Android, for a distribution you have explicitly cleared for downloaded code. Internal store testing still uses the store's distribution name.
- **`reject`** stops the release with a nonzero exit status. Fix the version, build number or intent. Invalid inputs, unverifiable Git history and tampered files also exit nonzero and produce no usable plan.

### Compare with an installed build

For later releases set `shipped` to the same kind of record as `candidate`, naming the native build that actually shipped to that audience. Keep one record per app, platform, distribution and native line. While 2.0.0 awaits review, compare a 1.0.1 fix with the shipped 1.0.0 build. Never select a baseline by the newest tag. Keep both commits and their connecting history locally.

If you have already delivered a guest update, add the trusted `previous` revision alongside `shipped` and `candidate`. For example, after shipping native 1.0.0 and delivering guest 1.1.0, use these fields for a patch.

```json
{
	"intent": "patch",
	"shipped": { "commit": "<native commit>", "version": "1.0.0", "build": 1 },
	"previous": {
		"commit": "<previous guest commit>",
		"version": "1.1.0",
		"build": 2
	},
	"candidate": {
		"commit": "<new guest commit>",
		"version": "1.1.1",
		"build": 3
	}
}
```

Use full commit IDs in ancestry order. The planner checks each commit's `leptoskit.toml` for the target platform, native package ID and app version, and `build.json` for the positive integer `build`. Both the stable version and build counter must increase. The previous guest must belong to the shipped major. Set `intent` relative to `previous` when present, otherwise to `shipped`. Use `patch` for the same minor line, `minor` for a later minor on that major, or `major` or `breaking` for a new major.

The native comparison always starts at `shipped`. Native modules, dependencies, permissions, entitlements, host, ABI and data contract changes require a new major. To enable code push on an existing disabled host, ship an enabled native build first.

The planner compares both committed trees, including deleted files, both paths of a move and lockfiles. It recognizes version-only changes to the root Cargo package, workspace and local lockfile entries. Only Rust sources under the selected frontend's `<package>/src/` or `crates/<package>/src/` qualify as guest changes. Keep native code separate. The planner cannot infer breaking behavior from source code alone.

For MonoChange releases, keep the first-parent history and the original `.monochange/releases/<id>/release.json` files. The planner supports schema 0.12 with a single primary package or a group containing one package. It checks each new record at the commit that introduced it, including its target, filename, version and build counter. It recognizes the listed changeset deletions, `CHANGELOG.md`, `WHATS_NEW.md` and versioned JSON release notes. Editing an earlier record, adding unrelated files or supplying inconsistent metadata blocks code push.

### Approve a release before the merge commit exists

When MonoChange has prepared the release files, you can review the exact Git tree before the final commit ID is known. From the reviewed release checkout, run `git --no-replace-objects rev-parse --verify 'HEAD^{tree}'`. Save that full lowercase ID with a `tree:` prefix in `candidate.commit`. Keep the request outside the tree and protect its exact bytes and lowercase SHA-256 separately. If merging changes the tree, review the new tree and request again.

For example, assume Whelmo shipped iOS 1.0.0 build 1. Save this as `whelmo-ios.json`, replacing both placeholders with the corresponding full Git IDs.

```json
{
	"app_id": "dev.leptoskit.quant",
	"target": "ios",
	"platform": "ios",
	"distribution": "app-store",
	"intent": "patch",
	"shipped": { "commit": "<shipped commit>", "version": "1.0.0", "build": 1 },
	"candidate": {
		"commit": "tree:<reviewed tree>",
		"version": "1.0.1",
		"build": 2
	}
}
```

For OpenBudgetFun on Google Play, assume Android 1.0.0 build 2 shipped. Use that app's release tree and shipped commit in `openbudget-android.json`.

```json
{
	"app_id": "com.openbudget.app",
	"target": "android",
	"platform": "android",
	"distribution": "google-play",
	"intent": "patch",
	"shipped": { "commit": "<shipped commit>", "version": "1.0.0", "build": 2 },
	"candidate": {
		"commit": "tree:<reviewed tree>",
		"version": "1.0.1",
		"build": 3
	}
}
```

After the merge, run the matching command from each app's Git root. Supply the approved digest from protected storage and the full commit ID from the verified merge event.

```bash
lk release plan --input "$RELEASE_DIR/whelmo-ios.json" \
  --request-sha256 "$WHELMO_REQUEST_SHA256" --merged-commit "$WHELMO_MERGED_COMMIT"

lk release plan --input "$RELEASE_DIR/openbudget-android.json" \
  --request-sha256 "$OPENBUDGET_REQUEST_SHA256" --merged-commit "$OPENBUDGET_MERGED_COMMIT"
```

Both flags are required together. The planner checks the raw request digest, verifies that `HEAD` equals the supplied commit and compares its tree with the approved ID. It substitutes the commit in memory and prints the usual plan with the resolved `candidate.commit`. A compatible patch in either example still takes the `store` route. A native change on the same major produces `reject`.

Always include `shipped` in a tree request. Only the first release uses `"intent": "bootstrap"` and `"shipped": null`. Keep real commit IDs for `shipped` and any `previous` guest. Include archived evidence pins as usual. Tree approval grants no permission to distribute code. Your release job must independently verify the merged release pull request and tag, protect approvals and retain the decision by release ID.

### Supply build evidence

Keep the evidence for each native build so you can check future guests against the host you shipped. On an iOS or Android build machine, start in a clean Git root at the candidate's full commit ID. Put the trusted request outside the checkout. Supply a nonempty JSON object describing your persistent data, such as `{"database_schema":3,"preferences":1}`. Keep secrets out of it. The planner compares the exact bytes.

```bash
lk release evidence --input "$RELEASE_DIR/release.json" \
  --data "$RELEASE_DIR/data.json" --out candidate
```

The command runs native release preparation for the named target with the explicit `candidate.build` counter. It executes project build code and needs the platform toolchain. Use an isolated trusted build job with a pinned CLI, dependencies and stable checkout paths. Start without a generated `.leptoskit/ios` or `.leptoskit/android` directory for that platform. Set `app.name` explicitly. On Android the app's `build.gradle.kts` must declare a single literal `applicationId = "com.example.notes"` matching your package ID. The command refuses stale inputs and existing output directories. It does not sign or publish the app.

Save stdout, shaped like `{"path":"candidate/receipt.json","sha256":"…"}`, as `candidate.evidence` in the trusted request. Keep the whole new directory beside the request. It contains the receipt, data contract, guest requirements, host runtime, exact `app.wasm` and `codepush.json`, and hashes of generated inputs including permissions, entitlements and plugin sources. Generated paths can affect the hashes.

For automatic updates, enable [native tracks](#keep-updates-on-the-native-build-they-target) on the shipped and candidate builds. Supply the pinned `shipped.evidence` and any `previous.evidence` before capturing the candidate. The receipt binds the request, including those pins. Changing the request requires fresh evidence. Legacy receipts cannot authorize automatic updates.

An `ota` plan includes the shipped app and signed channel in `ota.app` and `ota.channel`. Use the verified files named by `ota.codepush` from the shipped build and `ota.wasm` and `ota.runtime` from the candidate. Each includes a relative path and SHA-256 digest. Check the bytes again before packaging. The candidate's own channel belongs to its future native build.

Pin the digest independently of the app code. Only promote the receipt to `shipped.evidence` once you have verified those prepared inputs went into the distributed build. A receipt covers preparation and cannot attest to later packaging or signing changes. Without that assurance, omit evidence and use the store route.

### Stage an approved guest in a local store

Suppose your internal iOS target `phone` for `example.app` needs a 1.0.1 fix while 2.x is already active. Keep the 1.0.0 build 1 receipt in `first/`. Prepare 1.0.1 build 2 with `intent` set to `patch` and the first receipt pinned under `shipped.evidence`. Save the second receipt in `second/` and pin it under `candidate.evidence`. Both builds need the same strict track settings and publisher trust. Use the complete request that produced the `ota` plan.

For example, save this request as `delivery-1.json` beside both directories, substituting the full commit IDs and receipt digests from the two builds.

```json
{
	"app_id": "example.app",
	"target": "phone",
	"platform": "ios",
	"distribution": "internal",
	"intent": "patch",
	"shipped": {
		"commit": "<shipped commit>",
		"version": "1.0.0",
		"build": 1,
		"evidence": { "path": "first/receipt.json", "sha256": "<first digest>" }
	},
	"candidate": {
		"commit": "<fix commit>",
		"version": "1.0.1",
		"build": 2,
		"evidence": { "path": "second/receipt.json", "sha256": "<second digest>" }
	}
}
```

Have the reviewer retain the SHA-256 of the final request bytes independently. In this example the trusted job supplies that lowercase hex digest as `APPROVED_REQUEST_SHA256` and MonoSecret injects the existing `LEPTOSKIT_CODEPUSH_SIGNING_KEY`. Run from the Git root. Only pass `--policy-approved` after confirming this distribution permits this specific guest.

```bash
msr --reason "Stage the approved internal iOS 1.0.1 fix" \
  lk release deliver --input "$RELEASE_DIR/delivery-1.json" \
  --request-sha256 "$APPROVED_REQUEST_SHA256" --store "$RELEASE_DIR/origin" \
  --revision 1 --expires-unix 2000000000 --basis-points 10000 --policy-approved
```

This example admits all installations on the shipped 1.0.0 track. Use a future Unix expiry and choose the initial cohort before approval (100 basis points admits 1%). The command plans again, signs only the pinned `app.wasm` and `runtime.json`, and writes the release and signed rollout to the local store. It prints the release ID, destination, version, build, bundle hash and policy as JSON. It never uploads the update.

Keep the whole store, including its private `.deliver` journal, on a trusted local filesystem with a writable parent. Retry with the identical request bytes, key and options before expiry. For a later guest, keep `shipped` unchanged, move the last delivered `candidate` including its receipt pin to `previous`, and use a higher revision. The store must still contain that release and its decision. A changed retry, a stale revision or a different native track cannot replace an approved decision. Use `lk codepush rollout` for subsequent policy changes.

## The release flow

```bash
leptoskit codepush keygen --out ~/.config/leptoskit/codepush.key
leptoskit native bundle --target ios --out dist/ios
leptoskit codepush release --from dist/ios --platform ios --channel production --signing-key ~/.config/leptoskit/codepush.key
leptoskit codepush publish --platform ios --channel production --endpoint https://s3.us-west-004.backblazeb2.com --bucket my-app-updates --region us-west-004
```

1. **`keygen`** creates your publisher key, once. It writes the secret key to a file only you can read and prints the public key for `codepush.public_keys`. The public key ships inside the app shell.
2. **`native bundle`** compiles the selected platform's guest to `dist/ios/app.wasm` and writes `dist/ios/runtime.json`, which names the native ABI, platform-specific shell contract, and plugins the guest needs.
3. **`release`** packs a built directory into a release: a single-file container with a content-hashed manifest, signed with your publisher key. It also computes a binary delta from the channel's previous release, and keeps it when it's at most three quarters of the size of the full container.
4. **`publish`** uploads the channel to an S3-compatible bucket. A CDN in front of the bucket is the whole registry. If you'd rather run a server, `leptoskit codepush serve` serves the same files over HTTP under `/api/codepush`.
5. **Devices download, try, and confirm.** In the generated iOS and Android hosts, the user taps **Check for update**. The [`CodePushClient`](https://docs.rs/leptoskit_codepush) reads the channel's `index.json` and checks its signature before downloading anything. If the release is newer than what the device runs, it asks for the delta from its exact current release, downloads the full container if there isn't one, and verifies every hash. `InstalledBundles` then checks `runtime.json` against the installed shell and stores the signed container. **Activate update** runs it as a trial, and the release becomes the device's working release only after it renders native controls. See [native application projects](../platforms/host-projects.md#code-push-in-the-generated-apps) for the full lifecycle. With a release track, the hosts skip the buttons and install updates at the next cold start instead; see [quiet updates](../platforms/host-projects.md#quiet-updates).

## Keep a store build separate from internal updates

To ship an iOS app through the App Store and test updates on an internal iOS build, give each build a named target. In this example both use the existing `phone` frontend. Replace the example registry and key placeholder with your HTTPS registry and the 64 hexadecimal characters of your publisher's public key.

```toml
[codepush]
enabled = false

[targets.store]
platform = "ios"
frontend = "phone"

[targets.store.codepush]
enabled = false

[targets.testing]
platform = "ios"
frontend = "phone"

[targets.testing.codepush]
enabled = true
server = "https://updates.example.org"
public_keys = ["<publisher public key>"]

[targets.testing.codepush.native_track]
distribution = "internal"
```

Select the destination explicitly for each build.

```bash
lk --app-target store native build ios --release --build-number 47
lk --app-target testing native build ios --release --export-method ad-hoc --build-number 47
```

The store build has code push disabled. The testing build accepts only its strict internal track. Use `--app-target testing` for the corresponding guest and code push commands. For release planning and evidence, set `target` and `distribution` in the request to `store` and `app-store`, or to `testing` and `internal`. Native builds for the same platform share a generated directory. Use separate clean checkouts for concurrent builds and archive each build's files before rebuilding.

On Android use `platform = "android"` and keep the Google Play target disabled. An enabled Android override accepts `internal` or `direct`. Use `direct` only when distributing outside a store.

Each override replaces the whole `[codepush]` table. Omitted settings use their built-in defaults, including `enabled = false`. Supply the registry, keys, track and any required source approval policy in the override itself. A target without an override uses the app-wide policy. Without a selection or an `app.default_target`, the app-wide policy also applies. Changes to these settings require a new native build.

## Keep updates on the native build they target

Suppose your internal iOS 1.0.0 build needs a hotfix while the 2.0.0 app already runs guest 2.2.0. Give each native build its own track. Add this table alongside your existing code push server and publisher keys before building the native app.

```toml
[codepush.native_track]
distribution = "internal"
baseline = "baselines/ios-1.0.0-47.json"
```

Strict tracks accept `internal` on iOS and Android and `direct` on Android only. They exclude App Store Connect, Google Play and other stores. For store releases, ship the change in a new native build through your normal review process.

1. Build the internal app with `lk native build ios --release --export-method ad-hoc --build-number 47`. Strict releases require a positive build number. The build generates its own track from the app name, native package ID, platform, distribution, logical channel, native version, build number and host runtime. It ignores the `baseline` path.
2. Archive the generated `.leptoskit/ios/mobile/codepush.json` at the configured path before building again. Use `.leptoskit/android/mobile/codepush.json` for Android. Projects without platform runner directories use `.leptoskit/mobile/codepush.json`. Keep this trusted build artifact outside the guest directory.
3. Set `app.version` to the guest version, for example `1.0.1`. Run `lk native bundle --target ios --out dist/ios`, then use `--platform ios` and the same logical `--channel` for `codepush release`, `codepush rollout` and `codepush publish`, in that order. Every strict release needs a [signed rollout](#leptoskit-codepush-rollout). The publisher reads the archived host from `baseline`, relative to the project root. Guest builds start at 1 for each new version, independent of native build 47.

To target 2.0.0 instead, select its archived file and set a compatible guest version. A strict host checks only its own signed channel. It rejects a different major or a version below the native version before downloading the payload, and checks the guest's runtime requirements before activation. A missing track index means there is no update. Apps built without the table keep their existing channels.

For example, to admit every eligible installation on the internal production track, run this after signing the guest. Choose a future expiry and advance the revision for every change, including a pause or renewal.

```bash
lk codepush rollout --platform ios --channel production --revision 1 \
  --status running --basis-points 10000 --expires-unix 2000000000 \
  --signing-key ~/.config/leptoskit/codepush.key
```

A Rust host uses `InstalledBundles::sync_with` to check the control even when the guest is already staged. It can download silently during a session. Report unsaved edits and outstanding operations through `observe_rollout`, then report `Work::SavedOrRecovered` after saving or reconciling them. Use `snooze_rollout_until` to defer interruptions. A trial can start only on the first `launch` after opening the installer at cold start. Keep one owner for the entire session.

Offline, the last signed control can authorize a trial until it expires. After expiry, `observe_rollout` still records work and returns `Action::Recovery` without a prompt. Let users finish, save and recover their work. Only an overdue security minimum on a running rollout restricts new sensitive operations, and only for admitted installations still below that minimum. A higher signed revision must renew the control before an update can proceed.

A received pause keeps staged bytes, and withdrawal discards them. Neither recalls a confirmed guest. Keep the installer directory private and exclude it from backups. A damaged policy record blocks new trials. Restoring the entire directory, including the selector and version floor, can restore earlier authority. Detecting that requires a trusted counter outside the restored storage. Expiry also depends on the device clock.

## Code push with no server

A release never changes once it's published, and every file in it is addressed by its version or by a hash. The only thing that changes is which release is newest. So the registry is a tree of static files that any object store or CDN can serve:

```text
<app>/<channel>/index.json                                 the newest release: its manifest and signature
<app>/<channel>/<version>+<build>/release.lkb              the container
<app>/<channel>/<version>+<build>/release.sig              the publisher signature
<app>/<channel>/<version>+<build>/deltas/<hash>.jsondelta  the delta from the container with that SHA-256
<app>/<channel>/<version>+<build>/approvals/<hash>.json    source approvals of the release with that bundle hash
```

A device makes plain GET requests and nothing else:

1. `index.json`. A 404 means the channel has no releases yet.
2. `approvals/<bundle hash>.json`, only when the app [requires source approvals](#requiring-source-approvals). A 404 means the release has none yet.
3. `deltas/<sha256 of my container>.jsondelta`. A 404 means there's no delta from what the device runs, so it moves on.
4. `release.lkb`, only when there was no usable delta.

A delta carries only what changed. The container compresses each file in chunks of about 64 KiB, and a chunk whose bytes didn't change compresses to exactly what it did in the previous release, so the delta copies it from the container the device already has. An update that rebuilds one part of your wasm module ships as the few chunks around that part. An update that changes most of the module has no delta worth keeping, and neither does a device still running the bundle that shipped in the native build, since no release was ever computed against it: those devices download the full container.

The release store on disk already has this layout. `release` writes `index.json` after the release's other files, and `publish` uploads every new release file before it touches the bucket's `index.json`. A device therefore never learns about a release whose files aren't there yet. If a publish is interrupted, the channel stays on its previous release, and running `publish` again picks up where it stopped.

The bucket doesn't need to be trusted. `index.json` carries the signed manifest, so the client rejects anything you didn't sign, before it downloads anything. A bucket or CDN can only withhold updates, or keep serving an old index, which the client treats as "up to date".

Point the client at the CDN's base URL, for example `https://updates.example.com`. If you used `--prefix`, include it: `https://updates.example.com/<prefix>`.

### Hosting

- **Backblaze B2 behind Cloudflare.** Create a public bucket, then proxy a Cloudflare hostname to the bucket's friendly URL. Egress from B2 to Cloudflare is free. Publish with `--endpoint https://s3.<region>.backblazeb2.com --region <region>`.
- **Cloudflare R2.** Connect a custom domain to the bucket. Publish with `--endpoint https://<account id>.r2.cloudflarestorage.com`, using the default `--region auto`.
- **AWS S3, behind CloudFront or not.** Publish with `--endpoint https://s3.<region>.amazonaws.com --region <region>`.
- **MinIO and other local servers.** Add `--path-style`.

Each object is uploaded with its `Content-Type` and `Cache-Control`. Release files are `immutable` and cached for a year. `index.json` is cached for 60 seconds, so that's about how long a new release takes to reach devices behind a CDN. Some CDNs, Cloudflare included, don't cache `.json` or `.lkb` files by default. Add a cache rule for the update hostname that respects the origin's `Cache-Control`.

A device that runs a container with no matching delta asks for one and gets a 404. If your CDN caches 404s, keep that short. Missing deltas never appear later anyway, because `publish` writes deltas before the index that names their release.

## Commands

Each platform gets its own update channel. In a project created with `leptoskit new`, a channel named `production` becomes `production-ios` for iOS and `production-android` for Android, and the app, its built-in release, and the publisher all use that name. Keep `codepush.channel` and `--channel` set to the plain name, and pass `--platform` to `release`, `publish`, `pull`, and `check`: each platform then has its own newest release and its own build numbers. A release's `runtime.json` must match the platform you pass, and the CLI checks that before it reads the signing key.

### `leptoskit codepush keygen`

| Flag           | Default | Meaning                                                                                                          |
| -------------- | ------- | ---------------------------------------------------------------------------------------------------------------- |
| `--out <PATH>` | —       | Where to write the secret key. An existing file is kept.                                                         |
| `--approver`   | off     | Creates an approver key, and prints its public key for `codepush.provenance.approvers` instead of `public_keys`. |

The secret key is 64 hex characters. Keep it out of version control, and never paste it into logs or issues.

### `leptoskit codepush release`

| Flag                    | Default      | Meaning                                    |
| ----------------------- | ------------ | ------------------------------------------ |
| `--from <DIR>`          | `dist`       | The built directory to release.            |
| `--store <DIR>`         | `releases`   | The release store.                         |
| `--channel <NAME>`      | `production` | The channel to publish to.                 |
| `--platform <PLATFORM>` | —            | The bundle's application platform.         |
| `--mandatory`           | off          | Asks devices to install without prompting. |
| `--signing-key <PATH>`  | —            | The file holding the publisher key.        |

Every release is signed. Without `--signing-key`, the key is read from the `LEPTOSKIT_CODEPUSH_SIGNING_KEY` environment variable, which suits a CI secret. When `codepush.public_keys` is set, releasing with a key that isn't in it is an error, since no app would install the result.

The release is versioned as `app.version+<build>`. The build number goes up by one for each release of the same version. Releasing a version older than the channel's latest is an error, and so is releasing a version and build that already exist. A published release never changes.

### `leptoskit codepush rollout`

To try an iOS release with 5% of installations, start on a separate channel whose hosts require signed rollouts. Run this after `release` and before the first `publish`. Keep the store private until the first rollout is signed.

```bash
lk codepush rollout --platform ios --channel pilot --revision 1 \
  --status running --basis-points 500 --expires-unix "$EXPIRY"
lk codepush publish --platform ios --channel pilot --endpoint "$S3_ENDPOINT" --bucket my-app-updates
```

Set `EXPIRY` to a future Unix timestamp in seconds. The command uses the same `--store`, `--platform`, `--channel` and signing key as `release`. It signs the exact app, resolved channel and latest local bundle. Only `index.json` changes. Repeat both commands with a higher revision to pause (`paused`), resume (`running`), expand (up to 10000 basis points) or discard a staged candidate (`withdrawn`). A withdrawal cannot recall a confirmed release. Offline devices can keep using their last verified policy until expiry.

Each revision replaces the whole policy. For a security update, include `--minimum-bundle 1.2.0+4`, `--minimum-native 1.0.0+2` or both, plus `--deadline-unix` with an absolute time before expiry. Only admitted installations below a minimum are affected. Keep the same deadline on renewal to preserve the grace period.

After the first rollout, `release` leaves the previous index in place until you sign a higher revision for the new build. A fresh publisher should `pull` first, even for a policy-only change. It can authenticate an expired revision for renewal. Keep previous public keys configured during rotation. Run one publisher per channel at a time.

Governed channels use index format 2. Legacy update checks refuse these indexes. In a Rust host, call `CodePushClient::latest_with_rollout(now)` even on the current release. Require a signed control and check and persist it with `RolloutState` before downloading or activating. A registry can withhold a control or replay an older index, so never fall back to an unrestricted check on this channel.

### `leptoskit codepush publish`

| Flag                    | Default      | Meaning                                                 |
| ----------------------- | ------------ | ------------------------------------------------------- |
| `--store <DIR>`         | `releases`   | The release store.                                      |
| `--channel <NAME>`      | `production` | The channel to publish.                                 |
| `--platform <PLATFORM>` | —            | The application platform to publish.                    |
| `--endpoint <URL>`      | —            | The S3 API endpoint of the bucket's provider.           |
| `--bucket <NAME>`       | —            | The bucket.                                             |
| `--region <REGION>`     | `auto`       | The bucket's region. `auto` suits R2.                   |
| `--prefix <PATH>`       | —            | A key prefix, so the bucket can hold other things too.  |
| `--path-style`          | off          | Address the bucket as `<endpoint>/<bucket>`, for MinIO. |

Credentials come only from the environment: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, and `AWS_SESSION_TOKEN` for temporary credentials. They're never printed. The key only needs to read and write objects in the bucket.

`publish` uploads every release newer than the one the bucket's `index.json` names, oldest first, then points the index at the store's newest release. It refuses to:

- roll the channel back, when the bucket already names a newer release than the store holds;
- replace a file, when the bucket has different contents for a release or file the store also has, because another store released the same version and build;
- publish an unsigned release.

`release` numbers builds and computes deltas from the local store, so the store needs the bucket's newest release before you release. On a machine that keeps `releases/`, that's already true. On a CI runner that starts empty, run `pull` first. Run one publisher per channel at a time.

### `leptoskit codepush pull`

Copies the channel's newest release from the bucket into the store. It takes the same flags and credentials as `publish`.

Before importing the release, `pull` checks its signature against `codepush.public_keys`, compares the container's manifest with the signed one before decompression, then verifies every file hash. It copies only the newest release and its rollout, if any. Pulling the same release can still refresh its policy. An empty bucket leaves the store unchanged.

A stateless CI job without a rollout uses three commands.

```bash
leptoskit codepush pull --platform ios --endpoint "$S3_ENDPOINT" --bucket my-app-updates --region us-west-004
leptoskit codepush release --from dist/ios --platform ios --channel production
leptoskit codepush publish --platform ios --channel production --endpoint "$S3_ENDPOINT" --bucket my-app-updates --region us-west-004
```

The signing key comes from `LEPTOSKIT_CODEPUSH_SIGNING_KEY`, and the bucket credentials from `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`.

### `leptoskit codepush serve`

| Flag            | Default    | Meaning                                           |
| --------------- | ---------- | ------------------------------------------------- |
| `--store <DIR>` | `releases` | The release store.                                |
| `--dir <DIR>`   | `dist`     | Static files served next to the registry.         |
| `--port <PORT>` | `4100`     | The port. The address comes from `serve.address`. |

`serve` answers with the same files a published bucket holds, so devices can't tell the two apart. It sends `index.json` with `Cache-Control: no-cache`, which means a new release shows up on the next check. The older `check`, `download`, and `delta` endpoints still work too.

Downloads stream in 64 KiB chunks and support Range and HEAD requests. Each router allows 16 active responses and returns 503 when they are all occupied. Put a proxy or CDN in front of a public origin to limit sustained request rates and slow connections. Dynamic checks use hashes saved when releases are ingested or imported; older stores without these hashes offer full downloads until the releases are imported again.

### `leptoskit codepush check`

Asks the store what a device on a given release would be offered:

| Flag                    | Default      | Meaning                            |
| ----------------------- | ------------ | ---------------------------------- |
| `--store <DIR>`         | `releases`   | The release store.                 |
| `--channel <NAME>`      | `production` | The channel to check.              |
| `--platform <PLATFORM>` | —            | The application platform to check. |
| `--version <SEMVER>`    | `0.1.0`      | The version the device runs.       |
| `--build <N>`           | `1`          | The build number the device runs.  |

### `leptoskit codepush approve`

Run by an approver, not the publisher. It unpacks a release, compares it with a directory the approver built themselves, and signs an approval only when both hold exactly the same files with exactly the same bytes. Otherwise it names the first file that differs, is missing, or is extra, and writes nothing.

| Flag                    | Default      | Meaning                                                                                 |
| ----------------------- | ------------ | --------------------------------------------------------------------------------------- |
| `--release <PATH>`      | —            | The release container to approve, such as a `release.lkb` downloaded from the registry. |
| `--version <SEMVER>`    | —            | Instead of `--release`, the version of a release in the store. Needs `--build`.         |
| `--build <N>`           | —            | The build of that release.                                                              |
| `--store <DIR>`         | `releases`   | The release store, with `--version`.                                                    |
| `--channel <NAME>`      | `production` | The channel, with `--version`.                                                          |
| `--platform <PLATFORM>` | —            | The application platform, with `--version`.                                             |
| `--rebuilt <DIR>`       | —            | The directory you built yourself, such as the `--out` of `leptoskit native bundle`.     |
| `--repository <URL>`    | —            | The public GitHub repository you built from, `https://github.com/<owner>/<repo>`.       |
| `--commit <SHA>`        | —            | The full commit id you built, as `git rev-parse HEAD` prints it.                        |
| `--approver-key <PATH>` | —            | The file holding your approver key.                                                     |
| `--out <PATH>`          | —            | Where to write the signed approval.                                                     |

Without `--approver-key`, the key is read from the `LEPTOSKIT_CODEPUSH_APPROVER_KEY` environment variable. Run inside a leptoskit project, `approve` refuses a key that's in the project's `codepush.public_keys`: an approver has to be someone other than the publisher.

### `leptoskit codepush attach`

Attaches approval files to the releases they approve in the store, so `publish` uploads them and `serve` serves them. The releases and their signatures don't change.

| Flag            | Default    | Meaning                                                |
| --------------- | ---------- | ------------------------------------------------------ |
| `--store <DIR>` | `releases` | The release store.                                     |
| `<APPROVAL>...` | —          | The approval files `leptoskit codepush approve` wrote. |

Every approval has to verify and name a release in the store, or nothing is attached. When `codepush.provenance` is set, an approval signed by a key it doesn't list, or for another repository, is refused too, since no app would count it, and `attach` says whether each release now has enough approvals.

## What the client checks

Everything a device downloads is untrusted until it has been verified:

- `index.json` has to carry an ed25519 signature, made by a key in the client's trusted set, over the manifest hash. The manifest names the app, channel, version, build, the mandatory flag, and every file's hash, so the signature covers all of them. This is checked before anything is downloaded.
- The release has to be for the client's own app and channel.
- The release has to be newer than the one the client runs, comparing version and then build. An old release stays validly signed forever, so this is what stops a registry from rolling devices back or replaying a release they already have. An index that isn't newer means "up to date". That's also what a device sees when a CDN still serves the index from before it updated.
- The container's manifest has to be exactly the signed one, which is checked before anything is decompressed, and every file has to match its hash in the manifest.
- Each file has to decompress to exactly its declared size, which stops decompression bombs. A container with anything after its last file, or after a file's compressed data, is rejected.
- Manifest paths have to be relative and stay inside the bundle. Absolute paths and `..` are rejected before anything touches the disk.
- `index.json` is read on every check, so the client stops reading it after 2 MiB.
- A container has to fit the client's size limit, whether it's downloaded whole or rebuilt from a delta. The limit is 32 MiB, the largest container a client can read. A delta's output size is checked against it before any memory is allocated.
- If a delta can't be fetched, doesn't parse, or doesn't apply, the client falls back to the full download.
- `CodePushClient::sync` replaces its staging directory whole, so no file of the previous release survives the update, and a failed sync leaves the previous staging as it was.
- When the app [requires source approvals](#requiring-source-approvals), enough of its approvers have to approve the release, all naming the same commit, before the container is downloaded.

A release that fails these checks is an error, never a silent "up to date", and nothing is staged. In the apps leptoskit generates, a validly signed release that the installed app can't run, because it needs a newer shell, ABI, or plugin, is remembered and isn't downloaded again on later checks. A new native build of the app forgets that list.

The generated iOS and Android apps also refuse a release older than the newest one the device has confirmed, even after losing that release. Say a device confirmed build 5 and later can't read it, because the file was damaged or the disk returned an error. It goes back to running the bundle from the native build, but a stale or hostile index that offers build 4 is still reported as up to date. The device records the newest confirmed release in a small file of its own, apart from the releases it downloaded, and keeps a second copy with its other update state, so either one is enough. If both are damaged, it uses the newest release it can still read. A new native build starts over from the bundle it ships.

Your platform's `Transport` has to report a 404 as `CodePushError::NotFound`. That's how the client tells "no releases yet" and "no delta from here" apart from a network failure.

### What signing doesn't cover

The registry, whether that's a server, a bucket, or a CDN, can still withhold updates: it can keep serving an old `index.json` or serve nothing at all, and the client can't tell that apart from a quiet week. Serve the registry over HTTPS so a network attacker can't do the same.

The client compares offers against the release you tell it is running. Pass the release the shell actually loads, whether that's the bundle from the native build or the last staged update. Otherwise an older signed release can look new.

Anyone who holds the secret key can ship code to your users. Keep it in a secret store, not in the repository. A signature also says nothing about what a release was built from; to have devices check that, [require source approvals](#requiring-source-approvals).

### Rotating keys

`TrustedKeys` holds a set of keys, so a rotation never strands devices:

1. Generate the new key and add its public key to `codepush.public_keys` next to the old one.
2. Distribute that native build and wait for it to reach your users.
3. Sign releases with the new key.
4. Remove the old public key in a later native release.

## Requiring source approvals

A publisher signature tells a device who shipped a release. It doesn't tell anyone what the release was built from: whoever holds your publisher key can sign a bundle built from code that was never pushed anywhere. If your app's source is public on GitHub, you can ask independent people, called approvers, to rebuild each release from a commit and vouch that they got the same files. Your app then installs only releases that enough of them vouched for.

The generated iOS, Android, macOS, Windows, and Linux hosts check source approvals before downloading a release and again every time they launch one. Generated Linux, Windows, and terminal Rust desktop runners also pin `[codepush.provenance]` constants and enforce `WasmHost::set_plugin_policy` from `[native].plugins` (with a host-owned GTK 4 verification bar in `leptoskit_gtk::verification`). HarmonyOS, watches, and browser extensions have no code push, and web apps don't use it.

### An example

The maintainers of a notes app ask two people, Alice and Bob, to approve every release, and require both. Each of them creates an approver key once and sends the maintainers the public key it prints:

```bash
leptoskit codepush keygen --approver --out ~/.config/leptoskit/approver.key
```

The app ships with those keys in `leptoskit.toml`:

```toml
[codepush]
enabled = true
server = "https://updates.example.com"
public_keys = ["<your publisher key>"]

[codepush.provenance]
repository = "https://github.com/example/notes"
approvers = ["<Alice's approver key>", "<Bob's approver key>"]
threshold = 2
```

You release from a commit you've pushed, and tell the approvers the version, the build, and the commit:

```bash
git push origin main
leptoskit native bundle --target ios --out dist/ios
leptoskit codepush release --from dist/ios --platform ios --channel production
leptoskit codepush publish --platform ios --channel production --endpoint https://s3.us-west-004.backblazeb2.com --bucket notes-updates --region us-west-004
```

Alice checks out that commit, builds it on their own machine, downloads the release from your registry (for iOS, the channel is `production-ios`), and approves it:

```bash
git clone https://github.com/example/notes && cd notes
git checkout 3f2c1b0e9d8a7c6b5a4f3e2d1c0b9a8f7e6d5c4b
leptoskit native bundle --target ios --out rebuilt/ios
curl -o release.lkb "https://updates.example.com/notes/production-ios/1.4.0%2B2/release.lkb"
leptoskit codepush approve --release release.lkb --rebuilt rebuilt/ios --repository https://github.com/example/notes --commit 3f2c1b0e9d8a7c6b5a4f3e2d1c0b9a8f7e6d5c4b --approver-key ~/.config/leptoskit/approver.key --out alice.json
```

Bob does the same. They send you `alice.json` and `bob.json`, and you attach them and publish again:

```bash
leptoskit codepush attach alice.json bob.json
leptoskit codepush publish --platform ios --channel production --endpoint https://s3.us-west-004.backblazeb2.com --bucket notes-updates --region us-west-004
```

Until both approvals are published, a device that checks for an update gets an error saying the release has 1 of the 2 source approvals the app requires, and downloads nothing. Once they are, it installs the release as usual.

### What an approval means

An approval says: "I built this commit of this repository myself, and got exactly the files in this release." It names the app, channel, version, build, and the release's bundle hash, which covers every file, and it is signed with the approver's key.

It doesn't say the code is safe, or that anyone reviewed it. Trust in the installed app, its keys and its policy depends on how you obtained that native build.

### What a device checks

A device counts an approval only when:

- it's signed by one of `approvers`. An approval signed by any other key, your publisher key included, counts for nothing. A key can't be in both `public_keys` and `approvers`;
- its signature covers the exact statement it came with, so an edited statement counts for nothing;
- it names this exact release and the `repository` in the policy.

Each approver counts once, however many approvals they signed. Every approval that counts has to name the same commit: if two approvers name different commits, the device refuses the release, whatever the threshold.

The approvals are checked after `index.json` and before anything else of the release is downloaded. The device keeps them next to the release and checks them again every time it loads it. If they no longer verify, because the stored file was changed or deleted, the release doesn't run, and the device falls back to its last working release.

The bundle that shipped in the native build needs no approvals: it's part of the installed app. Files inside a release are only ever bundle files, so a file named `approvals.json` in your `dist/` approves nothing. When a native update adds a policy, releases downloaded before it don't run any more, and devices go back to the native build's bundle until an approved release arrives.

The installed native app pins the policy. Changing approvers requires a new native release. Without `codepush.provenance`, a publisher signature is enough, as before.

### Rebuilding the same bytes

Approvals only work when building the same commit gives the same bytes on someone else's machine. Pin the Rust toolchain in `rust-toolchain.toml`, commit `Cargo.lock`, and don't put timestamps, absolute paths, or machine names into your bundle. For hermetic, containerized `wasm32-unknown-unknown` double-builds that enforce byte-for-byte reproducibility inside an offline digest-pinned container, use `leptoskit verify guest-build` (see [Reproducible native Wasm guest builds](30-verifying-releases.md#reproducible-native-wasm-guest-builds)). When something differs, `approve` names the first file that does, so the approver can tell you what to fix.

### Approvals in the registry

A release's approvals live at `<app>/<channel>/<version>+<build>/approvals/<bundle hash>.json`. Unlike every other release file, it grows after the release is published, so it is cached for 60 seconds like `index.json`, and `serve` sends it with `Cache-Control: no-cache`. `publish` uploads the store's approvals for every release, keeping any approvals the bucket already has. A bucket or CDN can withhold approvals, but it can't forge one.

## Desktop code push (macOS, Windows, and Linux)

When you ship a UI or business-logic fix to a desktop app without changing native host plugins or OS entitlements, code push updates the WebAssembly guest directly on macOS, Windows, and Linux. Because the Wasm runtime pools its engine and swaps the guest module in place, desktop apps can **hot-refresh inside the running window without restarting the process**.

Configure desktop code push in `leptoskit.toml`:

```toml
[codepush]
enabled = true
server = "https://cloud.leptoskit.dev/_leptoskit/codepush/acme/studio/production"
public_keys = ["<your 64-hex Ed25519 publisher public key>"]
activation = "in-app" # "in-app" (hot refresh, no restart), "next-launch", or "force-restart"
retain_previous_versions = 2

[codepush.native_track]
distribution = "direct" # "direct" or "internal" on macOS, Windows, and Linux
```

Build, sign with compact `LKD2` binary deltas, publish directly to LeptosKit Cloud (or any S3 bucket), and prune old releases:

```bash
lk native bundle --target macos --out dist/macos
lk codepush release --from dist/macos --platform macos --binary-deltas \
  --signing-key ~/.config/leptoskit/codepush.key
lk codepush publish --cloud --platform macos --org acme --project studio
lk codepush prune --cloud --platform macos --keep-previous 2
```

- **In-app hot refresh (`activation = "in-app"`):** stages the update in the background, verifies its Ed25519 signature and runtime contract, swaps the running Wasm guest in place via `launch_staged_in_app()` / `replace_guest`, and rolls back automatically to the previous working bundle if the trial traps before rendering.
- **Automatic cleanup:** after confirming a new bundle, the host automatically prunes older cached bundles beyond `retain_previous_versions` so old versions do not accumulate on users' disks. On LeptosKit Cloud, the background sweeper prunes superseded releases on the server according to each environment's retention policy.
- **Mac App Store builds:** keep `codepush.enabled = false` on Mac App Store targets (use `[targets.store.codepush]`) and ship updates through App Store Connect instead.

## Native desktop auto-updater

Code push updates your WebAssembly guest, but adding native plugins, updating the Rust host binary, or changing macOS/Windows entitlements requires updating the installed desktop application itself. `[updater]` (powered by `leptoskit_plugin_updater`) gives macOS, Windows, and Linux apps an Electron `autoUpdater`-class pipeline with **one-step setup**, free **LeptosKit Cloud** feed hosting (with optional zero-egress download forwarding to **GitHub Releases**), and full **self-hosted** support.

### One-step setup (`lk updater init`)

Run a single command from your project root to wire macOS, Windows, and Linux auto-updates (and optional desktop CodePush `in-app` hot refresh):

```bash
# LeptosKit Cloud + GitHub Releases forwarding (free, zero Cloud storage/egress):
lk updater init --org acme --project studio --github-repo acme/studio --with-codepush

# Or self-hosted without LeptosKit Cloud:
lk updater init --server https://updates.example.com --with-codepush
```

`lk updater init` handles every step automatically and is safe to re-run:

1. Generates Ed25519 signing keys outside the repository (`~/.config/leptoskit/<app>-updater.key`, plus `<app>-codepush.key` with `--with-codepush`) and pins their public keys in `leptoskit.toml`.
2. Writes `[cloud]`, `[updater]` (including `github_repo`), `[codepush]` (`activation = "in-app"`, `distribution = "direct"`), and `native.plugins = ["updater"]`.
3. Enables the `updater` feature on `leptoskit` in `<app>_app/Cargo.toml` and wires `leptoskit_plugin_updater` (`async-host`) into `macos/Cargo.toml`, `linux/Cargo.toml`, and `windows/Cargo.toml` (iOS and Android skip `"updater"` automatically).
4. Scaffolds a desktop-only `UpdateBanner` component in `<app>_app/src/components/update_banner.rs` ready to drop into your root screen with `.child(UpdateBanner())`.

### Configure `[updater]`

Here is the `leptoskit.toml` configuration `lk updater init` writes (you can also edit it directly). When `[cloud]` is configured, `provider` defaults to `"cloud"`; otherwise set `provider = "custom"` and `server` to your own update server or static CDN:

```toml
[cloud]
organization = "acme"
project = "studio"

[native]
plugins = ["updater"]

[updater]
enabled = true
provider = "cloud" # or "custom" with server = "https://updates.example.com"
channel = "stable"
mode = "prompt" # "prompt", "force-background", or "install-on-quit"
check_interval_secs = 3600
auto_download = true
install_on_quit = true
public_keys = ["<64-hex Ed25519 public key from `lk updater init`>"]
github_repo = "acme/studio" # optional: forward Cloud downloads to GitHub Releases for free
retain_previous_versions = 2
max_cache_mib = 512

[updater.signing]
macos = "required" # default: Ed25519 + macOS codesign / Team ID required
windows = "required" # default: Ed25519 + Windows Authenticode required
linux = "optional" # default: verified when signed, unsigned allowed unless set to "required"
```

Generated macOS, Windows, and Linux hosts synthesize the `updater` plugin configuration automatically from `[updater]` — no duplicate `[native.plugin-options.updater]` table is needed.

### Update modes and forced background updates

- **`prompt` (default):** checks in the background and reports `Status::Available { version, notes, mandatory }` / `Status::Ready { version, mandatory }` so your UI can display a "This app is ready to update" banner with a restart button. If a release is marked `--mandatory` (or the installed version is below `--minimum-version`), the updater automatically escalates to a background download, atomic swap, and restart.
- **`force-background`:** downloads every eligible update in the background (using compact `LKD2` binary deltas and 64 KiB streaming `Range` resume when available), atomically replaces the installed app bundle or executable at runtime, and relaunches into the new version.
- **`install-on-quit`:** downloads and stages the update silently in the background and swaps it in when the user closes the app.

From shared Rust UI code, mount the scaffolded `UpdateBanner()` or call `leptoskit::platform::updater::guest::UpdaterClient` directly (behind `#[cfg(all(feature = "native", target_arch = "wasm32"))]`, guarded with `TargetPlatform::current().is_desktop()`):

```rust,ignore
use leptoskit::platform::updater::Status;
use leptoskit::platform::updater::guest::UpdaterClient;

let client = UpdaterClient::new()?;
match client.check().await? {
	Status::Available { version, .. } => {
		client.download().await?;
		// Show "Version {version} is ready — Restart to update", then:
		client.install_and_restart().await?;
	}
	Status::Ready { .. } => {
		client.install_and_restart().await?;
	}
	_ => {}
}
// Reclaim disk space on demand (also runs automatically after every confirmed update):
let freed = client.cleanup().await?;
```

### Signing policy by operating system

- **macOS and Windows (`required` by default):** releases must be signed with an Ed25519 key (`--signing-key` or `LEPTOSKIT_UPDATER_SIGNING_KEY`) pinned in `[updater].public_keys`, and the installer verifies OS-native signatures (`codesign --verify --deep --strict` + optional Team ID on macOS; Authenticode verification on Windows) before replacing the running app. LeptosKit Cloud rejects unsigned macOS and Windows uploads at publish time.
- **Linux (`optional` by default):** signed Linux releases are verified whenever a signature or trusted key is present, while unsigned Linux artifacts are allowed unless you set `[updater.signing] linux = "required"`.

### Ship updates on LeptosKit Cloud (free via GitHub Releases) or your own server

When CI already uploads your desktop binaries to GitHub Releases, LeptosKit Cloud can host the signed update feed and **forward downloads directly to GitHub Releases with a `307 Temporary Redirect`** — giving you managed feeds, staged rollouts, and kill switches for free with zero Cloud storage or egress. If you later want Cloud CDN hosting or regional mirrors, drop `--from-github` and Cloud stores and serves the binaries + `LKD2` deltas directly without changing a single line in shipped apps.

```bash
# Option A (recommended / free zero-egress): sign & publish to LeptosKit Cloud in one command,
# forwarding downloads to GitHub Releases using `[updater].github_repo` and tag `v<VERSION>`:
lk updater release --version 1.2.0 --target macos-aarch64 \
  --artifact dist/MyApp-1.2.0-arm64.tar.gz \
  --signing-key ~/.config/leptoskit/updater.key \
  --cloud --from-github --os-signed --publish
# (Or override the repo/tag explicitly with `--github-release acme/studio@v1.2.0`.)

# Option B (Cloud-hosted storage + automatic LKD2 binary deltas):
lk updater release --version 1.2.0 --target macos-aarch64 \
  --artifact dist/MyApp-1.2.0-arm64.tar.gz \
  --signing-key ~/.config/leptoskit/updater.key \
  --cloud --os-signed --publish

# Option C (self-hosted without LeptosKit Cloud, or embed `leptoskit_plugin_updater::updater_router`):
lk updater release --version 1.2.0 --target macos-aarch64 \
  --artifact dist/MyApp-1.2.0-arm64.tar.gz \
  --signing-key ~/.config/leptoskit/updater.key \
  --public-url https://updates.example.com --os-signed
lk updater serve --store updater-releases --port 4200
```

Manage staged rollouts and automatic old-version cleanup on LeptosKit Cloud or in a local store:

```bash
# Adjust a Cloud release's rollout cohort (0..=100%) or pause it
lk updater rollout --release-id <UUID> --percent 25

# Configure automatic Cloud retention (sweeper prunes older releases and reclaims object storage)
lk updater retention --codepush-keep 3 --native-keep 2

# Prune older releases immediately (Cloud or local store)
lk updater prune --cloud --channel stable --keep-previous 2
lk updater prune --store updater-releases --channel stable --keep-previous 1
```

On user devices, `AutoUpdater::confirm_and_cleanup()` (run automatically on boot by the `updater` plugin) confirms the newly launched version, rolls back automatically if a trial crashes before confirmation, deletes Windows `.old` executables and orphaned `.part` downloads, and removes backup versions beyond `retain_previous_versions` or `max_cache_mib`.

## Delivering updates safely

An activated update is a trial. If it traps, the host rejects it, keeps the working release on screen, and refuses that release from then on. A refused release isn't downloaded again: while the channel still names it, a check reads only `index.json` and reports the device up to date, until you publish a newer release. A trial that never renders is never confirmed, so like a trial cut short by the app being killed, it is rejected on the next launch. This only covers startup: a release that renders and then misbehaves stays installed. To roll that back, release the previous build again under a new build number.

Keep anything that needs new native capabilities, such as new plugins, entitlements, or custom widget kinds, in a new native release, and change `native.update_contract` in that release. Bundles whose `runtime.json` names a different ABI, contract, or a plugin the shell lacks are refused before they are stored. Each native bundle also signs its `required-plugins`, `required-capabilities`, and `optional-capabilities` as a versioned capability contract. The installed host checks every required identifier against the descriptor it shipped in `codepush.json`; an unsupported, experimental-without-opt-in, or unknown requirement is refused before the release is stored or activated. An unclassified plugin grant whose host implementation is unavailable or unknown keeps the existing missing-plugin fallback, but the report is `incomplete`. Make it required to reject the update, or optional when the app can run without it. Only legacy channels accept releases that predate capability contracts. Strict tracks require versioned guest requirements.
