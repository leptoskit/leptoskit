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

**Android tier 0.** `runtimes hello android` runs the host-JVM JNI smoke from `main-verification.yml` (the `kotlinc` / `java` step) with `JAVA_HOME` pointed at the pinned Temurin JDK. No emulator. Robolectric is not added. `kotlinc` is the host compiler the workflow already assumes; this example does not download an unpinned Kotlin. The compile needs the Cargo home, so this one step is not put in the bwrap profile, and the report says so. Gradle is pinned for a later Android build and is not invoked by the smoke.

## Wine's Debian chain

Wine is four trixie debs, not a `curl | sh` installer. `dpkg-deb -x` extracts them. Maintainer scripts are not run.

1. The distro package `debian-archive-keyring` (installed by apt, so Ubuntu's archive signs it) provides `/usr/share/keyrings/debian-archive-bookworm-automatic.gpg`. The runner requires fingerprint `B8B80B5B623EAB6AD8775C45B7C5D7D6350947F8`, the Debian 12 automatic key.
2. `https://ftp-master.debian.org/keys/archive-key-13.asc` is downloaded and must hash to `6f1d277429dd7ffedcc6f8688a7ad9a458859b1139ffa026d1eeaadcbffb0da7` (Debian's published digest for that file). The key `04B54C3CDCA79751B16BC6B5225629DF75B188BD` must carry a good signature from the bookworm key id `B7C5D7D6350947F8`.
3. `dists/trixie/InRelease` must have a good signature from the trixie automatic signing subkey `B8E5F13176D2A7A75220028078DBA3BC47EF2265`. A bad signature refuses the file. InRelease is also signed by the bookworm automatic key and by the trixie stable release key; a missing stable-key packet does not override the good trixie signature.
4. The signed InRelease entry for `main/binary-amd64/Packages.xz` must be `be3d7d96a040eda0505c1808cccc67f183bbc05dff0842c50f88e6c396557412`. The downloaded file is hashed while it is read and must match. If Debian publishes a new Packages index, install refuses instead of updating the pin.
5. Each deb's `SHA256` and `Size` in that Packages file must equal the manifest. The bytes are hashed again while they download.

Debian's `wineserver` wrapper already execs `/usr/lib/wine/wineserver64`. The sandbox mounts the extracted `usr/lib/wine` and `usr/share/wine` read-only on those `/usr` paths, so the hard-coded paths resolve without writing the host. `zlib1.dll` from `libz-mingw-w64` is copied into the prefix `system32`. The prefix lives in the work directory.

`wine64` then execs `wine64-preloader` and aborts if that file is missing (`ENOENT`, then `SIGABRT`). Debian marks `wine64-preloader` as `Suggests`, so it is not one of the four pinned debs. The runner downloads that one extra deb only after `Packages.xz` has been checked, and only at the sha256 and size in that signed index. Those values are not added to `runtimes.toml`.

## Android tier 1 (documentation only)

Not applied to `.github/workflows`. The Phase 1 note estimated, and did not measure on leptoskit's runners, that an AVD cache plus a snapshot drops a cold API 34 boot of about 50 seconds toward about 15 seconds. The workflows today set `api-level`, `arch`, and `disable-animations` and do not set emulator options or an AVD cache.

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

`runtimes stretch isim` runs `isim build` on a copy of `examples/counter`, offline. That example is a headless Rust binary. It has no generated Xcode project and no iOS host. The result is recorded as the finding. The app is not changed to make the build pass, and the Swift toolchain is not downloaded (that download is a separate pin).

`runtimes stretch wine` records whether `x86_64-w64-mingw32-gcc` exists. The Windows template (`WindowsMain.rs`, `WindowsBuild.rs`, `WindowsManifest.xml`) is generated into an app that links `leptoskit_windows`. It is not a standalone program, and this draft does not compile a substitute exe.

## Pins that stay off

| Runtime             | Why it is disabled                                                                                                                                                              |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| x86sim 0.9.0        | Real Apple Simulator runtime under Darling. Needs 16 GiB, an Apple ID and Xcode.xip once, and setuid or userns Darling. Release CI does not rebuild the committed Mach-O shims. |
| agent-sim 0.1.0     | Do not use its installers (`install.sh` is fail-open, `setup-vm.sh` downloads an AppImage with no checksum and uses sudo).                                                      |
| dockur/windows 6.06 | Real Windows VM. Needs Docker and `/dev/kvm`.                                                                                                                                   |
| macbox `5fbe5f5`    | Real macOS VM. No release, unconfined container, KVM, Vulkan, about 150 GB. The build uses `curl \| sh`.                                                                        |
