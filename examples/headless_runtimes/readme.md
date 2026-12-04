# Headless runtimes

A draft of the Playwright-style flow for headless end-to-end tests: a pin manifest, a cache, a checksum, a sandbox, and a report. The runtimes themselves are not in this repository. Ifiok does not want them vendored or maintained here. Nothing in this directory is a release, and it does not change CI.

`reimplemented-platform` is not the Apple runtime and not the Microsoft runtime. isim is a reimplementation of UIKit. Wine is a reimplementation of Win32. A passing hello on either one is not evidence that the same app passed on Apple's or Microsoft's runtime.

This is a script, not a `leptoskit_cli` example. `cargo run -p leptoskit_cli --example …` links `crates/leptoskit_cli/src/lib.rs` and compiles the whole CLI. The command shape a later `lk test e2e runtime` can grow into is:

```sh
examples/headless_runtimes/runtimes list
examples/headless_runtimes/runtimes doctor
examples/headless_runtimes/runtimes install isim
examples/headless_runtimes/runtimes run isim
examples/headless_runtimes/runtimes verify
```

Cache root: `${LK_RUNTIME_CACHE:-~/.cache/leptoskit/runtimes}/<name>-<version>/`. Downloads land in `downloads/<sha256>.part` and move only after the streamed sha256 and the byte count match the manifest. A mismatch deletes the partial file and refuses. The runner never executes `install.sh` and never pipes a download into a shell. `--offline` uses only the cache.

## Commands

`runtimes list` prints the manifest.

`runtimes doctor [--platform ios|windows|android]` probes architecture, glibc, RAM, free disk, whether this user can open `/dev/kvm`, unprivileged user namespaces, bubblewrap, and Docker. A runtime with a missing prerequisite is `not covered`. `ram>=16GB` means 16 GiB of `MemTotal`, and a 16 GiB machine with under 8 GiB available is also not covered for that requirement. `apple-id-once` stays unmet: this example does not sign in to Apple and does not download Xcode.xip. `--strict` exits non-zero when a selected runtime is not covered.

`runtimes install <name>` fetches an enabled pin. Disabled pins (`x86sim`, `agent-sim`, `dockur-windows`, `macbox`) are refused. `runtimes verify` re-hashes the cached archives against the manifest, which is how a one-byte change is caught.

`runtimes run <name>` with no `--app` runs that runtime's hello. `runtimes run <name> --app <path> --script <file>` runs the script in the sandbox. Default network is off (`--network on` shares the network namespace). When `bwrap` exists, isim runs in `bwrap --unshare-all`: `/` read-only, the cache read-only at `/opt/runtime`, only the work directory writable, `/home` and `/root` empty, and no network. `HOME` is the work directory, not the user's home, because the isim launcher reads `$HOME` under `set -u`. The user's home is not mounted. `runtimes sandbox-check` checks that.

Wine's static `wine64-preloader` aborts with `free(): invalid pointer` under that bubblewrap profile on this host. The Wine hello therefore uses `unshare --user --mount --net` instead: `/home` and `/root` are empty tmpfs, the network namespace is dropped, and the pinned `usr/share/wine` is bind-mounted over `/usr/share/wine`. The report field stays `sandboxed: none` because that run is not bubblewrap, and `sandbox_reason` says so. When `bwrap` is missing, isim runs directly and the report says `sandboxed: none` as well.

`runtimes sandbox-check` checks that a file in the real home is unreadable, a write under `/usr` fails, and an HTTP request fails, while a file in the cache is readable.

Reports are text on stdout and JSON under `examples/headless_runtimes/out/` (gitignored). Fields: `runtime`, `version`, `sha256_verified`, `sandboxed` (`bwrap` or `none`), `network`, `tier`, `cold_ms`, `warm_ms`, `peak_rss_mib`, `assertions`, `covered`, and `reason` when not covered. Tiers are `tree`, `reimplemented-platform`, `emulated-real-apple-runtime`, `real-os-vm`, `jvm-only`, and `real-emulator`.

## Hello apps

All of these are headless and offline.

**iOS / isim.** Uses `apps/HelloCounter.app` from the pinned tarball. The script taps `Tap me` three times, writes the view dump, takes a screenshot, and quits. The dump must contain a `UILabel` whose text is `3`. Each repeat gets a fresh `ISIM_DATA`, with `ISIM_ANIMATIONS=0` and `ISIM_SKIP_LAUNCH_SCREEN=1`. Three screenshots are compared by sha256. The status bar draws the clock, so identical hashes hold within one minute. `cold_ms` is the first launch and `warm_ms` is the second. Both still create a new device directory so the counter starts at 0.

**Windows / Wine.** `wine64 cmd /c echo hello-from-wine` must print that string (first launch is cold, second is warm on the same prefix). Then, under Xvfb, Notepad is started, `xdotool` types, and `ffmpeg` grabs a non-empty PNG.

**Android tier 0.** `runtimes hello android` runs the host-JVM JNI smoke from `main-verification.yml` (the `kotlinc` / `java` step). `JAVA_HOME` is the pinned Temurin JDK. `kotlinc` is the pinned Kotlin 2.4.21 compiler (`runtimes install kotlin`); Ubuntu's kotlinc 1.3 cannot parse `NativePlugin.kt`. No emulator. Robolectric is not added. The compile needs the Cargo home, so this one step is not put in the bwrap profile, and the report says so. The script sets `CXX` and `CC` to `g++` and `gcc`. On this image `c++` is clang and cannot see the libstdc++ headers, so the ignored test's C++ build fails until `CXX` is `g++`. Gradle is pinned for a later Android build and is not invoked by the smoke.

## Wine's Debian chain

Wine is four trixie debs, not a `curl | sh` installer. `dpkg-deb -x` extracts them. Maintainer scripts are not run.

1. The distro package `debian-archive-keyring` (installed by apt, so Ubuntu's archive signs it) provides `/usr/share/keyrings/debian-archive-bookworm-automatic.gpg`. The runner requires fingerprint `B8B80B5B623EAB6AD8775C45B7C5D7D6350947F8`, the Debian 12 automatic key.
2. `https://ftp-master.debian.org/keys/archive-key-13.asc` is downloaded and must hash to `6f1d277429dd7ffedcc6f8688a7ad9a458859b1139ffa026d1eeaadcbffb0da7` (Debian's published digest for that file). The key `04B54C3CDCA79751B16BC6B5225629DF75B188BD` must carry a good signature from the bookworm key id `B7C5D7D6350947F8`.
3. `dists/trixie/InRelease` must have a good signature from the trixie automatic signing subkey `B8E5F13176D2A7A75220028078DBA3BC47EF2265`. A bad signature refuses the file. InRelease is also signed by the bookworm automatic key and by the trixie stable release key; a missing stable-key packet does not override the good trixie signature.
4. The signed InRelease entry for `main/binary-amd64/Packages.xz` must be `be3d7d96a040eda0505c1808cccc67f183bbc05dff0842c50f88e6c396557412`. The downloaded file is hashed while it is read and must match. If Debian publishes a new Packages index, install refuses instead of updating the pin.
5. Each deb's `SHA256` and `Size` in that Packages file must equal the manifest. The bytes are hashed again while they download.

Debian's `wineserver` wrapper already execs `/usr/lib/wine/wineserver64`. The sandbox mounts the extracted `usr/lib/wine` and `usr/share/wine` read-only on those `/usr` paths, so the hard-coded paths resolve without writing the host. `zlib1.dll` from `libz-mingw-w64` is copied into the prefix `system32`. The prefix lives in the work directory.

`wine64` then execs `wine64-preloader` and aborts if that file is missing (`ENOENT`, then `SIGABRT`). Debian marks `wine64-preloader` as `Suggests`, so it is not one of the four pinned debs. The runner downloads that one extra deb only after `Packages.xz` has been checked, and only at the sha256 and size in that signed index. Those values are not added to `runtimes.toml`.

## Android tier 1

Not applied to `.github/workflows`. The Phase 1 note estimated, and did not measure on leptoskit's runners, that an AVD cache plus a snapshot drops a cold API 34 boot of about 50 seconds toward about 15 seconds. That estimate is not the measurement in the results table. The workflows today set `api-level`, `arch`, and `disable-animations` and do not set emulator options or an AVD cache.

```yaml
# Illustration only. Do not treat the 15 second figure as a measurement
# of leptoskit's own jobs.
- uses: actions/cache@v4
  with:
    path: |
      ~/.android/avd
      ~/.android/cache
    key: avd-35-${{ runner.os }}-x86_64
- uses: reactivecircus/android-emulator-runner@a421e43855164a8197daf9d8d40fe71c6996bb0d # v2
  with:
    api-level: 35
    arch: x86_64
    disable-animations: true
    force-avd-creation: false
    emulator-options: -no-window -gpu swiftshader_indirect -noaudio -no-boot-anim -camera-back none -no-snapshot-save
    script: bash setup/scripts/android_emulator_journey.sh
```

The same options would apply to the emulator step in `main-verification.yml`. Tier 0 remains the host JVM. A real emulator stays tier `real-emulator` and still needs KVM for a usable boot.

## Stretch

`runtimes stretch isim` runs `isim build` on a copy of `examples/counter`, offline. That example is a headless Rust binary. It has no generated Xcode project and no iOS host. The result is recorded as the finding. The app is not changed to make the build pass. Swift 6.2.4 is a separate pin (`runtimes install swift`). `isim build` does not download it.

`runtimes stretch wine` compiles `scripts/win32-hello.c` with the pinned llvm-mingw gcc when that runtime is installed, otherwise with `x86_64-w64-mingw32-gcc` on `PATH`, and runs the exe under the pinned Wine. The print must be `hello-from-win32`. The generated Windows host (`WindowsMain.rs`, `WindowsBuild.rs`, `WindowsManifest.xml`) links `leptoskit_windows` and is not a standalone program. This hello is not that host.

## Results measured on this host (3 Dec 2026)

The host was x86_64, glibc 2.39, 15.6 GiB RAM. `/dev/kvm` existed but the user could not open it until its mode was `0666` (the same change `main-verification.yml` makes with a udev rule). Docker was not installed. These numbers are from this machine. They are not CI times.

`reimplemented-platform` is not Apple's runtime and not Microsoft's runtime.

| What ran                                                                                 | Cold                                     | Warm                                                                        | Peak RSS                     | Result                                                                                                                                                         |
| ---------------------------------------------------------------------------------------- | ---------------------------------------- | --------------------------------------------------------------------------- | ---------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| isim HelloCounter (previous run, bwrap, network off)                                     | 1969 ms                                  | 1718 ms                                                                     | 51.5 MiB                     | label text `3`                                                                                                                                                 |
| isim + `libleptoskit_app.a` from `huddle_ios` (`lk_bridge_create`)                       | 170 ms                                   | 164 ms                                                                      | 222.6 MiB                    | label `leptoskit bridge created`                                                                                                                               |
| Wine `echo hello-from-wine` (previous run, unshare)                                      | 2270 ms                                  | 414 ms                                                                      | 83.2 MiB                     | printed the string                                                                                                                                             |
| llvm-mingw `hello.exe` under that Wine                                                   | 3570 ms                                  | 364 ms                                                                      | 6.9 MiB                      | printed `hello-from-win32`                                                                                                                                     |
| Temurin 21 + Kotlin 2.4.21 JNI smoke                                                     | java 55 ms (kotlinc 3683 ms, g++ 384 ms) | java 51 ms                                                                  | not sampled                  | the smoke printed `passed`. The ignored `jni_async_lifecycle` test also passed (4.78 s) after a 3 m 54 s `--features async-host` build with `CXX=/usr/bin/g++` |
| Android emulator 37.4.2, API 35 `default` x86_64, `-no-window -gpu swiftshader_indirect` | 26039 ms to `sys.boot_completed`         | 3522 ms to `sys.boot_completed` (snapshot load 1120 ms in the emulator log) | cold 3016 MiB, warm 2535 MiB | `adb shell uiautomator dump` returned a hierarchy. No leptoskit APK was installed                                                                              |

The mingw peak is the runner's sample of that process tree. It is much smaller than the earlier Wine echo sample; treat 6.9 MiB as that sample, not as a claim that Wine's working set is 7 MiB.

### iOS: a real leptoskit staticlib, not a rendered guest

`cargo build -p huddle_ios --target x86_64-apple-ios` produced `target/x86_64-apple-ios/debug/libleptoskit_app.a` when `SDKROOT` was isim's SDK, `IPHONEOS_DEPLOYMENT_TARGET=17.0`, and `CC`/`CFLAGS` for `x86_64-apple-ios` pointed clang at that SDK. Without `SDKROOT`, `ring`'s build script stops with `failed to find tool "xcrun"`.

Ubuntu's LLVM 20 `ld64.lld` cannot read the objects (`Unknown attribute kind (103)`). The link used the Rust nightly's `ld64.lld` (LLVM 23.1.4) via `CLANG` on `PATH`. `isim cc -framework CoreFoundation` reports `framework not found` even though `CoreFoundation.framework` is in the SDK, so that flag was omitted.

isim's `libSystem.tbd` does not export the Darwin calls this staticlib references (`mkdirat`, `faccessat`, `posix_spawnp`, `realpath$DARWIN_EXTSN`, `copyfile_state_alloc`, and the rest of that set, 47 symbols). Empty C stubs for those symbols let the link succeed. `lk_bridge_create` then returned a bridge, and the label was `leptoskit bridge created`. The stubs were not called on that path. A guest that creates directories or spawns a process would hit them.

`leptoskit_app_create_with_context` is not in the staticlib. The CLI writes that constructor into the generated app crate (`crates/leptoskit_cli/src/native/project.rs`). `cargo build -p huddle_ios` does not emit it. `isim build examples/counter` still fails with `no -project or -workspace given`, because that example has no Xcode project and no iOS host.

The smallest change that would run a guest UI, without editing the app to hide the failure:

1. Generate the iOS host with the CLI so the constructor and the Swift shell exist.
2. Keep `SDKROOT` on the isim SDK, or add an `xcrun` that prints that path.
3. Link with the Rust toolchain's `ld64.lld`, not Ubuntu's LLVM 20 linker.
4. Add the missing syscalls to isim's `libSystem.tbd` instead of empty stubs.
5. Make `isim cc -framework CoreFoundation` find the framework that is already in the SDK.

A separate Swift 6.2.4 UILabel linked to a three-line Rust staticlib did run (`text=Count: 3`). That was a shape test. It is not the huddle app. `isim swiftc` needed `-parse-as-library -tools-directory /usr/lib/llvm-20/bin -use-ld=lld`.

### Android tier 1, and what was not booted

The emulator packages were checked against Google's repository XML (SHA-1 and size), then sha256 was recorded in `runtimes.toml`. The AVD was `system-images;android-35;default;x86_64`, the same image id `main-verification.yml` installs. The workflow's emulator step sets `api-level: 35`, `arch: x86_64`, and `disable-animations: true`. It does not pass `-no-window`, `-gpu swiftshader_indirect`, or snapshot flags. This boot did: `-no-window -gpu swiftshader_indirect -no-audio -no-boot-anim -accel on -memory 2048 -no-metrics`. The emulator raised the guest RAM to 2560 MiB. Quickboot file snapshots stay off unless `ANDROID_EMU_FORCE_QUICKBOOT_FILE_BACKED=1`; with that set, the `default_boot` snapshot was 889 MiB on disk.

`adb shell uiautomator dump` wrote a hierarchy (`com.android.settings` on the first boot, `com.android.launcher3` after the snapshot). No installed package name contained `uiautomator`, so this was the shell dump command, not an UiAutomator2 instrumentation APK.

No APK built by leptoskit was installed. Producing one needs the NDK and `leptoskit build` for an Android target. That CLI build was not run.

Redroid and dockur/windows were not started: Docker is not installed. Cuttlefish and Undroid were not installed. x86sim was not downloaded: the pin asks for at least 16 GiB RAM and an Apple ID plus Xcode.xip, and this machine has 15.6 GiB. agent-sim wraps x86sim and was not run. macbox was not run.

## Rich screens

The pictures are the gallery's own screens, drawn by each host's widgets. `gallery pair <screen> <label> <before> <after>` paints the screen, activates the control named `label`, and paints again. Dashboard's `7 days` button changes the chart from 12 months (`$735,210`) to a week (`$23,840`). Settings' `Airplane Mode` switch flips from off to on. Settings also has the search field, an avatar, and the coloured icon tiles.

Linux GTK 4, under Xvfb, `GDK_BACKEND=x11`. The dashboard pair took 6112 ms and the settings pair 4479 ms, each including a fresh X server.

![Dashboard before, 12 months selected](screenshots/gtk-dashboard-before.png)

![Dashboard after tapping 7 days](screenshots/gtk-dashboard-after.png)

![Settings before, Airplane Mode off](screenshots/gtk-settings-before.png)

![Settings after, Airplane Mode on](screenshots/gtk-settings-after.png)

Android is the same gallery, packaged as `gallery.apk` (NDK r27b, build-tools 36.0.0, API 35) and installed on the headless emulator. The instrumentation journey reported `VERIFIED`. The emulator was already snapshotted, so this boot reached `sys.boot_completed` in about 4 seconds. The shots below are `adb exec-out screencap` of a 320×640 display. On that width the dashboard's `$92,418` wraps inside its card. Settings does not.

![Android settings before](screenshots/android-settings-before.png)

![Android settings after toggling Airplane Mode](screenshots/android-settings-after.png)

![Android dashboard before](screenshots/android-dashboard-before.png)

![Android dashboard after tapping 7 days](screenshots/android-dashboard-after.png)

### Still not a picture

**isim.** `gallery-ios` for `x86_64-apple-ios` links and the process starts. Text measurement then panics in `leptoskit_uikit`'s Core Text path (`valid Core Text attributed string`). isim does not implement `CFAttributedStringCreate`. The missing names were added to the cached `libSystem.tbd`, `libc`/`libm`/`libiconv` point at that stub, and `CoreFoundation.framework/CoreFoundation` is a small dylib with install name `/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation`, which is what gets the binary to load. A null attributed-string stub is not a string Core Text can measure. The screen never appears.

**Wine.** `gallery.exe` for `x86_64-pc-windows-gnu` links with Ubuntu's MinGW GCC (the pinned llvm-mingw lld has no `libgcc`; GNU ld rejects a cdylib of this library with `export ordinal too large`, so the executable is the rlib link). Pinned Wine 10 loads that exe and then aborts: `user32.dll.CreateDialogParamW` is unimplemented. No window is captured.

## Pins that stay off

| Runtime                 | Why it is disabled                                                                                                                                                                                                                                     |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| x86sim 0.9.0            | Real Apple Simulator runtime under Darling. Needs 16 GiB, an Apple ID and Xcode.xip once, and setuid or userns Darling. Release CI does not rebuild the committed Mach-O shims. This host has 15.6 GiB and no Apple sign-in, so it was not downloaded. |
| agent-sim 0.1.0         | Do not use its installers (`install.sh` is fail-open, `setup-vm.sh` downloads an AppImage with no checksum and uses sudo). It wraps x86sim and was not run.                                                                                            |
| android-emulator 37.4.2 | The hello path does not start it. The zips are pinned. A boot on a host where `/dev/kvm` opened is in the results table. CI workflows are unchanged.                                                                                                   |
| dockur/windows 6.06     | Real Windows VM. Needs Docker and `/dev/kvm`. Docker is not installed here, so it was not started.                                                                                                                                                     |
| macbox `5fbe5f5`        | Real macOS VM. No release, unconfined container, KVM, Vulkan, about 150 GB. The build uses `curl \| sh`.                                                                                                                                               |
