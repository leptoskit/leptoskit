# Platform validation

How the repository proves that each platform works: the runtime probe, the widget verifiers, the native fixtures, and what CI runs. None of this is needed to build an app with leptoskit, so it lives here rather than on the public site.

## What CI runs

Pull requests run one fast Linux workflow, `ci.yml`:

| Job                                    | What it does                                                                                                                                                                                                                                                             |
| -------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `fmt`                                  | `leptoskit-fmt --check` for Rust and `view!` markup.                                                                                                                                                                                                                     |
| `workflow lint`                        | Offline `zizmor` audit of `.github`, mocked WebDriverAgent destination tests, and tests of the Cloud release scripts.                                                                                                                                                    |
| `repository lint`                      | Monostyle readability and complexity floors plus a pull-request readability drop check, image hosting rules, MDT documentation drift, dprint formatting, Kotlin lint, `leptoskit lint` on examples, and `cargo-deny` advisories, licenses, bans, and sources.            |
| `clippy`                               | Host Clippy for all workspace features and targets, plus the three standalone workspaces in `setup/scripts/clippy.sh`.                                                                                                                                                   |
| `unit and core runtime tests`          | `cargo test --lib` for core UI/config/watch crates, `cargo test --all-features --lib --tests` for `leptoskit_reactive`, `leptoskit_web`, `leptoskit_macros`, `leptoskit_codepush`, `leptoskit_wasm`, and `leptoskit_bridge`, plus generated configuration schema checks. |
| `workspace, lockfiles, and web builds` | Standalone lockfile checks, `cargo check --workspace` (excluding iOS/macOS Huddle hosts), standalone `lk` binary check, and `wasm32-unknown-unknown` web checks for gallery/observatory/postcard/file_routes.                                                            |

Swift changes also run strict SwiftLint on Ubuntu using `.swiftlint.yml`.

The toolchain is the channel in `rust-toolchain.toml`, installed with `.github/actions/rust` (`dtolnay/rust-toolchain`). Jobs install their own system libraries and Cargo tools. They do not install Nix or enter `devenv shell`.

Every push to `main` (and manual `workflow_dispatch`) also runs two cross-platform verification workflows with non-cancelling `main` concurrency queueing, with jobs split so each slice stays under ~20 minutes:

- `main-verification.yml`:
  - **Linux shards** (`workspace`, `cloud-core`, `cloud-control`, `cloud-apps`, `services`, `plugins`, `examples`, `cli`, `database`, `compile-errors` from [`setup/scripts/test-shard.sh`](../../setup/scripts/test-shard.sh)) with Postgres (PostGIS + pgvector) and NATS required where needed, plus standalone workspace tests (`examples/file_routes`, `examples/dev_client`, `devtools`) in `examples`.
  - **Linux runtime, guests, GTK4 parity, and Kotlin/JNI**: full `leptoskit_codepush` and async plugin host tests, guest isolation and `serde_json/arbitrary_precision` wire tests, all compiled `wasm32-unknown-unknown` guest-through-interpreter probes, Kotlin/JNI bridge lifecycle and smoke tests, and `grid_parity_gtk` under Xvfb.
  - **Wasm Clippy, Rive, and browser suites**: `setup/scripts/clippy.sh wasm32-unknown-unknown`, Deno/native Rive tests, and the Chrome `wasm-bindgen-test` suites of the plugins that still have them.
  - **Windows (`windows-clippy`, `windows-tests`, `windows-probe`, `windows-cli-lib`, `windows-cli-tests`)**: sharded host Clippy, the `windows` test shard, native `platform_probe`, and split Windows CLI/app unit and integration test legs. The integration leg also creates an app, builds it, and checks that its window opens, resizes, and closes ([`windows_app_start.ps1`](../../setup/scripts/windows_app_start.ps1)).
  - **macOS (`mac-widgets` on `macos-26-intel`)**: `swift test` over [`controller-tests`](../../crates/leptoskit_bridge_ffi/controller-tests), which draw a generated Mac app's widgets in real windows and check their pixels, keys, focus, dialogs and what VoiceOver is told.
  - **iOS (`ios-controls` on `macos-26-intel`)**: [`ios-controls`](../../crates/leptoskit_bridge_ffi/ios-controls), which builds the Swift of a generated iOS app against a bridge written in C and checks its controls, overlays, keys and accessibility in a simulator. `tests/ios_controls.rs` checks on every machine that the two still link.
  - **iOS (`ios-probe`, `ios-codepush` on `macos-latest`)**: [`setup/scripts/ios_probe_run.sh`](../../setup/scripts/ios_probe_run.sh) and the full [`mobile_codepush`](../../crates/leptoskit_cli/examples/mobile_codepush.rs) signed OTA update + rollback journey. For a fixture-only PR, each mobile code-push journey runs its own platform test. Native UI fixtures run in `native-ui.yml`.
  - **Android (`android-clippy`, `android-probe`, `android-codepush` on `ubuntu-latest`)**: `clippy.sh aarch64-linux-android`, [`setup/scripts/android_probe_run.sh`](../../setup/scripts/android_probe_run.sh) (`x86_64-linux-android`), and [`mobile_codepush`](../../crates/leptoskit_cli/examples/mobile_codepush.rs) (`--android-target android-x86_64`).
- `native-ui.yml`: real OS dialogs and pixel conformance on the iOS simulator, Android emulator, Windows, and an isolated Linux GTK 4 desktop. The iOS and Android jobs have independent change triggers.

Pull requests that change how an iPhone release is signed also run `ios-signing.yml` on a Mac. It archives a tiny app that has a Swift package with resources, signed by hand with made-up values, and checks that only the app's target gives a signing error. Then it archives the app ad hoc, to check that the package still builds. It uses no secrets and never runs on `main`.

Pull requests that touch verification, RPC/wire, reactive/query, or the rendering stack (`Cargo.lock`, `benchmarks/`, and affected `crates/leptoskit_*` crates) run `performance.yml`. It measures base and head side by side on one runner in alternating rounds across two speed lanes:

| Job                                           | What it measures                                                                                                                             |
| --------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| `verify`, `rpc`, `reactive_query` (fast lane) | Verification audit/crypto/receipts/bytes, RPC/wire bytes & resilience gates, and reactive/query cache & LZ4 persist bytes (~1–3 min).        |
| `web (headless Chromium)`                     | The screen benchmark (ticker, 1,000 cards, a 10,000-item virtual list) built for the browser with production release settings.               |
| `linux (native layers)`                       | `leptoskit_bench` on the runner's CPU: the view and layout layers, the wasm guest, the screens and the feed, taps, and the QuickJS baseline. |
| `android (x86_64 emulator)`                   | The same binary on an API 35 emulator, pushed with `adb`.                                                                                    |
| `ios` (optional)                              | The same in the iOS simulator. Regressions appear in the report and allow the workflow to pass.                                              |

Performance regressions against [`benchmarks/policy.json`](../../benchmarks/policy.json) are surfaced prominently in a red `> [!CAUTION]` banner and annotations as **advisory** (merge is not blocked unless `LEPTOSKIT_FAIL_ON_BENCH_REGRESSIONS=true`), while correctness _gates_ (blank scroll frames, audit parity, crypto/receipts, reactive glitches, RPC resilience) fail CI. `report-fast` posts the sticky comment immediately after the fast lane, and `report` updates it once rendering/device suites finish. Unrelated changes skip measurements and pass. [`docs/agents/performance.md`](performance.md) and [`benchmarks/README.md`](../../benchmarks/README.md#the-pr-performance-check) have the details.

Outside the rendering performance workflow, the `monochange` gate selects Windows, iOS, and Android checks on pull requests. CI uses Mac runners for the iOS simulator, and for the notifications plugin's Swift tests when its Swift changes and nightly. Release binaries still build on the operating system that artifact needs, in `publish.yml`, which is tag and dispatch only. Generated project and SDK acceptance run on Monochange release PRs and in `publish.yml`, before publication. Docs build on `main` and deploy on verified releases. HarmonyOS (`harmonyos.yml`, split into `contracts` and per-ABI `hap` builds) and notifications native (`notifications-native.yml`, split into `browser`, `apple-swift`, `android-mobile`, and `android-push`) run on gated PRs, nightly schedules, and `workflow_dispatch`; [`android-push.yml`](../../setup/android_push/readme.md) asks Google each week whether an Android app with no Firebase project still gets pushes while it is closed, and never runs on a PR; benchmarks, the hosted pilot, and the services deploy journeys remain `workflow_dispatch` only.

Platform suites below also stay available locally through `devenv shell`.

The packages whose tests change with the operating system are listed as the `windows`, `windows-cli`, `macos-core`, `macos-plugins`, `macos`, and `macos-cli` shards in [`setup/scripts/test-shard.sh`](../../setup/scripts/test-shard.sh). The Windows shards run in CI. The macOS shards, Swift bridge tests, and Swift plugin suites can be run locally on a Mac; of the plugins, only the notifications one's Swift tests also run in CI (`notifications-native.yml`).

The pre-push hook only scans the actual pushed refs for secrets, checks changed-file formatting, and blocks Monostyle readability drops against each pushed commit's merge-base with `origin/main`; for new branches it queries the actual push URL instead of local tracking refs. Pull requests run the grouped Wasm Clippy checks in `main-verification.yml`'s `linux-wasm-and-browser` job, covering browser and guest feature combinations; locally they are part of `lint:all` and `lint:push`. Optional server dependencies, such as the file router's SSR integration, stay behind native target guards even when a browser build enables every feature.

Local Linux builds inside `devenv shell` use Nix's C/C++ compilers and Rust host linker with the Nix libraries. `setup:ci` exports those compiler paths and the Wasm browser capabilities file for steps that leave the shell. Keeping only its `bin` directory on `PATH` loses these settings: a system linker can pair the runner's glibc with a newer Nix `libm`, and browser tests can fall back to the machine's Chrome instead of the pinned Chromium. GitHub Actions does not use that shell; it links with the runner's own compilers.

On macOS, `lint:all` and `lint:push` run `lint:swift`, using the same strict configuration as the Linux SwiftLint job.

The generated web dev journey gives the app server and final watcher announcement one shared 15-minute startup budget: phone guest bundles can still be compiling after the web server starts. Reload checks retain their own build deadlines and match the server rebuild's current status line, while SIGTERM shutdown must finish within 15 seconds. An abandoned test session stops its isolated process group so a failed startup leaves no compiler or app server behind.

Android hosts carry rustc's `native-static-libs` into the generated JNI link line. Parser regressions cover plain and coloured compiler notes, including the styled prefix and final library name; captured stderr retains the terminal's colours.

Field's standalone workspace lints its web feature and all test targets in the Wasm gate. Headless and interpreter fixtures, together with their development dependencies, are native-only.

Browser audio tests exercise the default context and explicit 44.1 kHz and 48 kHz contexts. Decoded metadata must match the context rate, and the half-second fixture must retain its length within one output frame after resampling. Chrome test profiles allow autoplay so the muted audio and speech fixtures reach their playback and cancellation checks. The audio engine has its own Wasm Clippy group with its browser feature enabled and guest mode off.

Linux coverage builds use `line-tables-only` debug information for the dev and test profiles, with incremental compilation disabled. This keeps source locations for diagnostics and LLVM coverage while reducing the disk footprint of instrumented binaries and nested fixture builds. Their cache keys include the debug profile so they cannot restore the previous full-debug artifacts.

Local coverage runs that execute the relay tests install NATS at the version provided by devenv and set `LEPTOSKIT_REQUIRE_NATS=1`. Relay and session-revocation tests must run against a real server; a missing binary fails the run instead of silently skipping them.

Local iOS checks separate widget verification, generated application journeys, and code push. Each one boots its own simulator.

A local coverage gate merges the Linux, browser, iOS, and Android reports; see [CONTRIBUTING.md](../../CONTRIBUTING.md#coverage). GitHub Actions does not run it.

Android Clippy checks use the NDK compiler through `setup/scripts/clippy.sh aarch64-linux-android`. The script keeps API 24 explicit in C/C++ and bindgen flags even when a compiler cache hides the NDK compiler's name. The pinned Clippy reports `missing_const_for_thread_local` on some initializers that already use `const`, through Android's fallback TLS expansion ([rust-clippy#13422](https://github.com/rust-lang/rust-clippy/issues/13422)). Each affected static has an Android-only `expect` for that lint, so a fixed compiler reports the expectation as unfulfilled and requires removing it. Keep the const initializer and all other warnings denied.

## Deployments with services

`services-deploy.yml` runs what `leptoskit generate deploy` and `lk infra` write for an app with [services](services.md), for real. Start it with `workflow_dispatch`. Pull requests do not.

The project is a copy of this checkout with `examples/analytics` at its root and a `leptoskit.toml` of its own (`setup/scripts/services_deploy_fixture.sh`). It adds the echo service from `setup/services_echo`, which reports the `Cookie` it receives, sets a cookie of its own, writes to a volume, calls the app's `/readyz`, and answers any other path with a marker. The image is built with the generated `Dockerfile`, changed in one line: crates.io has no CLI with this checkout's changes, so the build stage copies in the CLI built from it.

| Job                                    | What it runs and checks                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| -------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `image and Compose (SQLite, Postgres)` | Builds the image, checks its `app` user is uid and gid 10001, and runs the generated Compose project with `docker compose up --wait`, once with the service on SQLite and once on Postgres. `services_deploy_compose.sh` and `services_deploy_checks.sh` check, through the Caddy edge, everything listed below this table, and that only the edge publishes a port, a direct call inside the network sees the cookies the edge strips, and every process exits 0 on `SIGTERM`. On Postgres, they check the init script's role and database. |
| `Kubernetes (kind, ingress-nginx)`     | Validates `kubernetes.yaml` with kubeconform against the cluster's version, applies it to a kind cluster behind ingress-nginx with the Secrets the next steps describe, and waits for every rollout. `services_deploy_kubernetes.sh` checks the probes, the Secrets reaching each process, that every Service is `ClusterIP`, and the same end-to-end checks through the Ingress, with the echo service `first-party`, since generation refuses an isolated public service there.                                                            |
| `Kamal configuration`                  | Loads the `managed_kamal` and `managed_services` snapshots, the files `lk infra` releases with, into Kamal 2.10.1 with `kamal config`. Then it asks Kamal's own code for each role's `docker run` and kamal-proxy options (`services_deploy_kamal.sh`): network aliases, commands, volumes, the `NAME:SECRET` aliases resolved through `.kamal/secrets`, and path-prefix routing.                                                                                                                                                            |

The end-to-end checks, on both Compose and Kubernetes:

- the app's `/healthz` and `/readyz`;
- a server-rendered page whose count comes from the service, and a capture through the service's public prefix that the next render counts;
- the app-only operation refusing callers without the token;
- the service's live socket upgrading (`101`) for the public origin and refusing another (`403`);
- paths outside a public prefix, and near misses such as `/_leptoskit/services/echox/…`, reaching the app rather than the service;
- cookies stripped for an isolated service on Compose and passed to a first-party one on Kubernetes;
- the service's volume, its call to the app at `LEPTOSKIT_APP_URL`, and its data surviving a new container or pod.

Kamal itself never deploys here. `lk infra release` drives Kamal against hosts OpenTofu made: it connects to them as root over SSH, waits for cloud-init, boots a Cloudflare tunnel with a real token, and pulls from an authenticated registry. A local stand-in for all of that would test the stand-in more than the configuration, so the job checks the configuration with Kamal's own code instead.

## The platform probe

The [`platform_probe`](../../examples/platform_probe) binary exercises layout, renderer diffing, the wasm ABI runtime, and a code push delta update over HTTP. Its suite runs on the host, the iOS simulator, and an Android emulator:

```bash
devenv shell test:all                      # includes the desktop probe
ios_sim_run                                # the iOS simulator
android_emulator_run                       # an Android device or emulator
```

The probes verify these runtime contracts. The widget backends have verifiers of their own, which commit real widgets on each platform. Neither shows complete CSS support.

Expected output, on a simulator or emulator:

```
PASS yoga:flexbox
PASS yoga:grid
PASS native:diff-and-events
PASS wasm:abi-runtime
PASS codepush:delta-update
platform probe: all probes passed on ios
```

The `codepush:delta-update` probe ingests two releases into a real store, serves them through the real axum router, and updates a client over the wire with a binary delta that hash-verifies before staging, all on the simulator or emulator OS.

On macOS the desktop run is part of `devenv shell test:all`: the same five probes execute as a native arm64 process, so every layer below the widgets runs on the desktop OS, and the widget layer is the AppKit backend above it.

### iOS simulator by hand

```bash
rustup target add aarch64-apple-ios-sim
cargo build --release --package platform_probe --target aarch64-apple-ios-sim
xcrun simctl boot "iPhone 17 Pro"   # or any available device
xcrun simctl install booted target/platform_probe.app
xcrun simctl launch --console-pty booted dev.leptoskit.platform-probe
```

Link with Xcode's clang (the `xcrun --find clang` toolchain), not a nix-wrapped compiler. [`setup/scripts/ios_probe_run.sh`](../../setup/scripts/ios_probe_run.sh) and the CI workflow have the exact environment.

### Android emulator by hand

Cross-compile with an NDK toolchain clang as the linker:

```bash
rustup target add aarch64-linux-android
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=\
"$HOME/Library/Android/sdk/ndk/<version>/toolchains/llvm/prebuilt/<host>/bin/aarch64-linux-android24-clang"
cargo build --release --package platform_probe --target aarch64-linux-android
emulator -avd Pixel_7_Pro_API_36 &          # or boot from your IDE
adb push target/aarch64-linux-android/release/platform_probe /data/local/tmp/
adb shell chmod +x /data/local/tmp/platform_probe
adb shell /data/local/tmp/platform_probe
```

The probe binary needs no JNI, Gradle, or AndroidX: it is pure Rust linking against bionic. Real apps render through the Kotlin `WidgetHost` and build with Gradle and the NDK.

## Tailwind / Yoga grid parity

The shared layout fixtures live in `crates/leptoskit_native/examples/grid_parity_probe.rs`. Yoga frames are compared to Chrome `getBoundingClientRect` (parent-relative). On Linux the same trees mount on real GTK 4 widgets:

```sh
cargo run -p leptoskit_native --example grid_parity_probe --features web -- /tmp/grid-parity
dbus-run-session -- xvfb-run -a env GDK_BACKEND=x11 GSK_RENDERER=cairo \
  cargo run -p leptoskit_gtk --example grid_parity_gtk -- /tmp/grid-parity-gtk
```

`grid_parity_gtk` fails unless every widget allocation matches Yoga (exact rounded size; origin within 0.5 CSS px). Gallery screenshots on GTK (`gallery snapshot`) and Android (`gallery_verify` / `verify_mobile` on an emulator, including a Pixel Fold AVD) are the paint-side cross-check; Android `WidgetHost` already asserts Yoga owns outer control allocation in `verify_device`.

## The portable widget journey

The SDK's `widget_suite` example is the local widget journey. Pull requests do not run it:

```sh
cargo build -p leptoskit_testing --example widget_suite
leptoskit test run --binary target/debug/examples/widget_suite
cargo build -p leptoskit_testing --example widget_suite --target aarch64-apple-ios-sim
cargo build -p leptoskit_testing --example widget_suite --target aarch64-linux-android
```

The AppKit, GTK, and Win32 widget integration suites are not in the tree. On a Mac, the platform probe and `widget_suite` are how you exercise AppKit.

## Native fixtures

The SDK's `native_plugin_suite` example prepares an extended Android fixture with selected optional dependencies. It includes synthetic activity-result broker tests, orientation cancellation/close restoration and bounded light-sensor acquisition. Pedometer registration compiles without requesting real activity permission or history. Document import bounds and cancellation are tested with synthetic streams/files; these fixtures do not validate interactive native picker UI or access user documents.

The repository also includes a native async fixture. Start its loopback server in one terminal, then generate and build its app in another:

```sh
cargo run -p leptoskit_cli --example async_plugin_server
cargo build -p leptoskit_cli --bin leptoskit
cargo run -p leptoskit_cli --example async_plugin_suite -- \
  --cli target/debug/leptoskit --destination target/async-app --target macos
cd target/async-app
leptoskit native build macos
```

Its **Check files** action also checks HTTP binary data, denied origins, redirects, response limits, cancellation, and WebSocket text/binary messages and close. For an arm64 Android emulator, generate with `--target android --host 10.0.2.2` (use `android-x86_64` for x86-64 emulators) so its explicit host scopes point to the development machine. The fixture server binds only loopback; it is test tooling, not an app service.

## Generated notes journey

`crates/leptoskit_cli/tests/db.rs` builds the real `leptoskit new --db sqlite` and `--auth` apps, including the optimized `wasm32-unknown-unknown` guest with the `native` feature, and runs them through `leptoskit_wasm::WasmHost::headless`. The host registers the generated guest's `http` plugin, sends its binary requests through `leptoskit_plugin_http` to the real scaffolded server, and answers the secure-store protocol in memory, so no device, Keychain, or cloud service is touched. The test edits the scaffold's `SERVER` and `[native.plugin-options.http] origins` to one loopback fixture before compiling, so a guest that reached anywhere else would fail.

It drives the generated screens with surface presses and change events, not copied screen logic:

- the database app's loading, empty, failed, and loaded lists; draft validation; a held save that shows "Saving…" and then "Saved."; a failed save; the draft clearing; and Refresh picking up another client's note;
- the auth app's session resolution, emailed code read from `/_leptoskit/mail`, notes over the HTTP plugin, sign-out, a second account with no previous rows, and held list/save replies delivered after their reactive owner was disposed;
- a rate-limited address on the timer-less headless guest: the sixth code request keeps the server's message and a usable manual retry instead of a countdown that can never finish.

The generated app's own `cargo test` also runs the sign-in countdown's state tests: a host timer counts the whole wait down, a missing or rejected timer keeps the server's message without claiming time passed, a newer refusal or starting over stops an older countdown, and a disposed screen ignores both an in-flight take and a late refusal.

The tests are ignored by default because they compile nested apps:

```sh
cargo nextest run -p leptoskit_cli --test db --run-ignored ignored-only \
  -E 'test(the_database_scaffold_migrates_and_serves) | test(the_auth_scaffold_signs_people_in)'
```

`devenv shell test:projects` runs both with the other generated-app journeys, as `project-acceptance.yml` does in CI. `main-verification.yml` calls that workflow on every push to `main`, and on a pull request that changes the scaffold templates, these tests, or the query, RPC, auth, or HTTP plugin code (`[ci.jobs.generated-projects]` in `monochange.toml`). It is one job of about 20 minutes. The release pull request and a release run it too.

They are interpreter and HTTP integration tests. They do not prove the AppKit, UIKit, Android, GTK, or Win32 widget layers, and they do not use a simulator, emulator, or device.

## Code push journey

`cargo run -p leptoskit_cli --example mobile_codepush -- --platform ios|android --device <id> --sdk-path . --cli target/debug/leptoskit` runs the full journey against a booted simulator or emulator. It runs on every push to `main` in `main-verification.yml` (pull requests do not run it). It scaffolds an app, builds four signed guests from one source, and serves them from a local registry. Then it taps a counter that steps by one, downloads and activates a replacement that steps by ten, and relaunches offline. Then it activates a guest that traps on startup and checks that the working guest is still interactive, both straight away and after a relaunch. Finally it installs a second good update after that rollback, and checks that it survives an offline relaunch.

### Manual internal tracks

Use a disposable simulator or emulator with no previous `com.leptoskit.mobilecodepush` installation. The manual mode builds two debug apps with the same package ID and different native pins. It neither installs them nor runs UI tests. A fresh in-memory signer serves both signed v2 indexes on one loopback port. Only the terminal accepts controls. Keep stdin open and retain its output alongside the generated logs and each build's archived `codepush.json`.

```sh
export CARGO_BUILD_JOBS=4
devenv shell -- cargo build --locked -p leptoskit_cli --bin leptoskit
devenv shell -- cargo run --locked -p leptoskit_cli --example mobile_codepush -- \
  --manual-strict --platform ios --device "$SIMULATOR_UUID" --sdk-path . --cli target/debug/leptoskit
```

For Android substitute `--platform android --device emulator-5554` and add `--android-target android-x86_64` on an x86_64 emulator. Run the printed `adb reverse` command once. Use the printed artifact paths to install the first build, then replace it with the second when instructed. Use `xcrun simctl install "$SIMULATOR_UUID" "$APP"` or `adb -s emulator-5554 install -r "$APK"` for installation only.

In T3 Device, use `device_list` and `device_open` for the chosen device. Use the returned bound command for `open com.leptoskit.mobilecodepush`, taps, process termination and reopening. Check its help for command options. Use `device_screenshot` to inspect each result. A cold launch means a new process. Backgrounding alone does not rerun the check. Wait for the first frame and the one background check to finish before each transition. Record the request paths, signed revision, host logs, notice and counter before and after each cold launch. A registry request alone cannot prove activation.

1. Install native **1.0.0**. Guest **1.0.1** starts paused. Expect an index request only, no update buttons or notice, and increments of one. Type `mismatch` and cold launch. The fixture now answers the old index request with the genuine **2.2.0** index for native **2.0.0**. Expect rejection before payload download and the same working counter.
2. Enter `partial` then `resume` on separate lines. Cold launch and check that the truncated download never stages. Enter `invalid` and cold launch again for a full-length corrupt response. Both modes force a full download by returning 404 for deltas. Look for a failed check and a working **1.0.0** each time.
3. Enter `online` and cold launch. Expect the update-ready notice while **1.0.0** still increments by one. Dismiss it and tap again. Enter `offline` and cold launch. **1.0.1** now increments by ten despite the unavailable registry. Cold launch again to check persistence.
4. Enter `online` then `broken`. Cold launch once to stage **1.0.2** and again to try it. Check the startup failure in the host log, immediate recovery to **1.0.1**, and another cold launch without retrying the broken guest. Enter `rollback` and cold launch twice. The signed **1.0.3** restores the **1.0.0** counter and title under a higher version.
5. Replace the app with native **2.0.0**. Verify the new channel in the request log. **2.0.0** increments by one while **2.2.0** stages. Only the next process should increment by 100. Enter `quit` and, on Android, remove just this forwarding rule with `adb -s emulator-5554 reverse --remove tcp:PORT`.

`pause`, `resume` and `withdraw` sign new revisions of the latest native 1 guest. They leave the selected transport fault unchanged. A host learns policy changes during its next check, after cold-start selection. A pause cannot recall an already confirmed guest or prevent a trial authorized by cached policy before that check. Use the higher-version rollback for a confirmed release. Start a fresh run to repeat the sequence.

#### Protected work across cold starts

Add `--protected-work` to the `--manual-strict` command above and use a fresh installation. Only the **1.0.0** counter gains controls. It uses the local SDK’s typed rollout API. The simulation has no external effects, personal data or edits. The guest never starts work or acknowledges recovery automatically.

1. Open native **1.0.0** with **1.0.1** still paused. After the index check, tap **Begin protected work**. Wait for “Protected work admitted” and tap **Settle once**. Expect “Settled once. Hold remains.” Repeated taps must leave this unchanged. For a separate cancellation run, tap **Cancel work** while waiting or after admission. A late grant settles without starting work.
2. Enter `resume` in the fixture terminal. Cold launch and wait for the download. The SDK can stage **1.0.1** but the host must show no update notice. Tap **Check hold**. Expect “Update held. Recovery required.” and increments of one.
3. Cold launch again without confirming. Verify **1.0.0** still runs. Tap **Check hold** again, then **Confirm recovery** once. This explicitly acknowledges that the simulation has nothing left to reconcile. Expect “Recovered. Ready on next launch.” and the update notice. The running counter still increments by one.
4. Cold launch again. Expect **1.0.1**, increments of ten and no protected-work controls. Record the status, counter and notice at each step. The offline example test exercises the installer decisions. The device run also checks guest admission, token settlement and native UI.

## Release critical path, runner availability, and trusted cache reuse

Run `49197568368` (`publish.yml` for `v0.5.1` on `45e37b927d564d284fc8180c322a728c6410dde2`) exposed four concrete critical-path bottlenecks that slow full releases and starve GitHub-hosted runner slots:

| Bottleneck observed in `49197568368`                                                                                      | Empirical evidence                                                                                                                                                      | Mitigation                                                                                                                                                                                                                                |
| ------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Sequential `devtools-ui` behind `project-acceptance`                                                                      | `project-acceptance` ran Q=455s + D=1,028s; `devtools-ui` then queued 322s + ran 476s (**+13m18s** sequential critical path)                                            | `devtools-ui` builds read-only in parallel with acceptance after `validate`; `upload-devtools-ui` publishes to the draft release only after both acceptance gates                                                                         |
| Rebuilding 8 Cloud Docker images after `finalize-release`                                                                 | `cloud-images.yml` `49197483443` already built all 4×2 images on `main` (27m04s, 14 runners, 4 separate 15s merge jobs queuing up to 363s)                              | `cloud-images.yml` resolves release-commit OCI version labels on `main`, reuses verified immutable multi-arch builds by digest, and consolidates merging to 1 runner                                                                      |
| Broken `lookup-only: true` and 13.47 GiB (>10 GiB cap) cache eviction                                                     | `Swatinem/rust-cache` `lookup-only: true` skipped downloads while still uploading 2.48 GiB dead tag caches; PR #1471 wrote 2.95 GiB; total hit 13.47 GiB across 27 keys | Remove `Swatinem/rust-cache` from artifact-producing jobs in `publish.yml` (`devtools-ui`, `validate-crates`); share `shared-key: linux-rust-deps` (`b16e871d`) main-only across `unit-tests`, `project-acceptance`, and `sdk-acceptance` |
| Runner pool starvation across concurrent `main-verification` (24 jobs), `performance.yml` (6 jobs on release PR), and tag | `publish.yml` queued 306s (`validate`), 455s (`project-acceptance`), 842s (`validate-crates`), and 306s–1,323s across the 8 release binary targets                      | Bound `main-verification.yml` `linux-shards` (`max-parallel: 4`) and `windows-clippy` (`max-parallel: 2`); skip `performance.yml` on `monochange[bot]` release PRs                                                                        |

Cache trust and isolation rules:

- **Trusted `main`-only writers:** Every `Swatinem/rust-cache` and `actions/cache/save` step in `ci.yml`, `main-verification.yml`, `native-ui.yml`, `docs.yml`, `project-acceptance.yml`, `sdk-acceptance.yml`, and `performance.yml` restricts saves to `github.ref == 'refs/heads/main'` (and `inputs.publish != true` in `docs.yml`). Pull requests and tags restore `refs/heads/main` caches read-only and never write PR- or tag-scoped caches into the shared 10 GiB repository cache budget.
- **Shared Linux dependency key (`linux-rust-deps`):** `ci.yml` (`unit-tests`), `project-acceptance.yml` (`projects`), and `sdk-acceptance.yml` (`sdk`) share `shared-key: linux-rust-deps` (which `project-acceptance.yml` only restores, because it also runs beside `unit-tests` on `main`) with identical `CARGO_*`, `CC`, and `CXX` environment variables (`CARGO_TERM_COLOR=always`, `CARGO_NET_RETRY=10`, `CARGO_BUILD_JOBS=4`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, `CC=gcc`, `CXX=g++`). `project-acceptance.yml` scopes `CARGO_BUILD_JOBS=2` to its `exercise generated applications` step so nested builds retain their memory ceiling without changing the cache environment hash.
- **Cold release artifact builds:** `devtools-ui` (running in parallel with `project-acceptance`) and `validate-crates` in `publish.yml` run without `Swatinem/rust-cache` so shipped DevTools/admin artifacts and packaged crates build cold with zero cache-poisoning surface and zero dead tag-scoped cache uploads (`zizmor` passes with zero suppressions).

Run the offline cache and runner policy suite with `bash setup/scripts/tests/test_release_cache_and_runners.sh`.

## `leptoskit dev` reload

The device reload integration test is not in the tree, and pull requests do not run a device. Check a reload locally with `leptoskit dev`: edit a screen and confirm the running app logs `leptoskit dev: reloaded` after the new guest's native views render.
