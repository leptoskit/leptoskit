---
"leptoskit_cli": major
"leptoskit_testing": major
"leptoskit_codepush": patch
"leptoskit_devtools": patch
---

# Run local Android apps with apksim

With Google’s Android CLI on an Apple Silicon Mac or x86-64 Linux, `lk dev --platform android` and `lk device boot` can start one APK without a VM. Screenshots, input, snapshots, hot reload and DevTools use the running instance. Use `--android-runtime emulator` for a full Android virtual device.

You can switch projects without shutting down apksim. Starting a different app stops the previous one. Debug Android builds for arm64 on Apple Silicon Macs use mio’s pipe waker so DevTools can finish a hot reload.

`lk test run` runs self-terminating test APKs in apksim. Standalone test programs still need a device or emulator with a shell.

**Breaking Rust API change.** Add `android_runtime: None` to `cli::Command::Dev`, `dev::Options`, `testing::RunArgs`, `device::DeviceCommand::Boot` and `control::Step::StartEmulator`. Wrap an existing boot ID in `Some`, or use `None` for local Android. Handle `inventory::DeviceKind::AndroidApksim` in exhaustive matches.
