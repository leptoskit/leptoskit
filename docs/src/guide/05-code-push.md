# Code push

<!-- {=codePushOverview} -->

For an internal iOS or Android build, or an Android build you distribute directly, you can use strict code push tracks to deliver a UI fix to a specific native build. Run `lk native bundle` to compile the WebAssembly guest, `lk codepush release` to sign it, and `lk codepush publish` to upload it. The host verifies the signature and runtime requirements and rolls back a failed launch. Interpreting WebAssembly does not authorize downloaded code. Confirm that your distribution permits the update before publishing.

<!-- {/codePushOverview} -->

The generated iOS and Android hosts support over-the-air code push updates; generated macOS, Windows, Linux, and HarmonyOS hosts do not run automatic update checks yet.

To see a release's whole life in one process — signing, serving, staging on a device, a delta, refusing a release that crashes, and mirroring a channel to a bucket — run the `release_lifecycle` example in [`leptoskit_codepush`](https://github.com/leptoskit/leptoskit/tree/main/crates/leptoskit_codepush/examples/release_lifecycle.rs): `cargo run -p leptoskit_codepush --example release_lifecycle`.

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

Offline, the last signed control can authorize a trial until it expires. A received pause keeps staged bytes, and withdrawal discards them. Neither recalls a confirmed guest. Keep the installer directory private and exclude it from backups. A damaged policy record blocks new trials. Restoring the entire directory, including the selector and version floor, can restore earlier authority. Detecting that requires a trusted counter outside the restored storage. Expiry also depends on the device clock.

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

The iOS and Android apps `leptoskit new` generates check approvals before they download a release and again every time they launch one. The generated macOS, Windows, and Linux apps don't install code push releases yet, so there is nothing for them to check. HarmonyOS has no code push, and web apps don't use it.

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

Approvals only work when building the same commit gives the same bytes on someone else's machine. Pin the Rust toolchain in `rust-toolchain.toml`, commit `Cargo.lock`, and don't put timestamps, absolute paths, or machine names into your bundle. When something differs, `approve` names the first file that does, so the approver can tell you what to fix.

### Approvals in the registry

A release's approvals live at `<app>/<channel>/<version>+<build>/approvals/<bundle hash>.json`. Unlike every other release file, it grows after the release is published, so it is cached for 60 seconds like `index.json`, and `serve` sends it with `Cache-Control: no-cache`. `publish` uploads the store's approvals for every release, keeping any approvals the bucket already has. A bucket or CDN can withhold approvals, but it can't forge one.

## Delivering updates safely

An activated update is a trial. If it traps, the host rejects it, keeps the working release on screen, and refuses that release from then on. A refused release isn't downloaded again: while the channel still names it, a check reads only `index.json` and reports the device up to date, until you publish a newer release. A trial that never renders is never confirmed, so like a trial cut short by the app being killed, it is rejected on the next launch. This only covers startup: a release that renders and then misbehaves stays installed. To roll that back, release the previous build again under a new build number.

Keep anything that needs new native capabilities, such as new plugins, entitlements, or custom widget kinds, in a new native release, and change `native.update_contract` in that release. Bundles whose `runtime.json` names a different ABI, contract, or a plugin the shell lacks are refused before they are stored. Each native bundle also signs its `required-plugins`, `required-capabilities`, and `optional-capabilities` as a versioned capability contract. The installed host checks every required identifier against the descriptor it shipped in `codepush.json`; an unsupported, experimental-without-opt-in, or unknown requirement is refused before the release is stored or activated. An unclassified plugin grant whose host implementation is unavailable or unknown keeps the existing missing-plugin fallback, but the report is `incomplete`. Make it required to reject the update, or optional when the app can run without it. Only legacy channels accept releases that predate capability contracts. Strict tracks require versioned guest requirements.
