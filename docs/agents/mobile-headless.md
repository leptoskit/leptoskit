# Mobile launch and capture decisions

Keep the display rendering so agents can inspect a live app without keeping a window open. [Detox](https://github.com/wix/Detox/blob/master/docs/config/devices.mdx) separates headless mode from GPU selection. The [Android emulator runner](https://github.com/ReactiveCircus/android-emulator-runner) pairs headless mode with software rendering and its own snapshot flags for CI. We keep each workflow's snapshot policy and leave attached devices alone.

## Android

Google positions apksim between JVM tests and the emulator. Android CLI 1.1.17205650 gates droidsim 0.1.0 behind `ANDROID_CLI_APKSIM=1 android --no-metrics apksim -- …`. The first launch fetches a pack (about 277 MB on Apple Silicon, 319.5 MB on Linux x86-64). It runs a single APK as a host process, Android 17 API 37 only. Keep the emulator for other API levels, camera, Google Play services, video, remote hosts and standalone test executables. Never install the CLI automatically.

In the Apple Silicon probe the JNI bridge loaded, the Wasm guest started and the first frame took about 1.6 seconds. The engine used about 314 MiB RSS and the CLI wrapper 100 MiB, compared with 3,638 MiB for the headless emulator. A blocking connection to host loopback worked where a timed connect returned ENXIO. Only debug clients on `ro.droidsim=1` omit the connection deadline, including the implicit one in a global hub deadline.

Linux reported `x86_64` and Apple Silicon `arm64-v8a`. Port 5561 registered `emulator-5560` with `device:droidsim`. Pin a separate `--instance` and verify `ro.droidsim.instance` and the process group before shutdown, then remove the ephemeral `~/.apksim/run/lk-*` sandbox. Install and launch with adb. Use apksim for focus, view trees, screenshots and gestures. adb input can succeed without delivering a tap and `wm size` can remain in portrait after rotation. Read `ctl INSTANCE display` for live bounds, and cache the resolved instance and display size across steps inside a run (seeding dimensions from `dump-views`'s top-level `display` object). On headless Linux hosts with a `POSIX` locale, `android-cli` decodes argv as ASCII; set `LC_CTYPE`/`LANG` to `C.UTF-8` and send non-ASCII lines via `ctl INSTANCE input text` with ASCII `\uXXXX` JSON escapes. Because `dump-views` emits raw Kotlin view classes, unclipped `ScrollView` children, `"desc"` content descriptions, and all windows, translate those in `apksim/views.rs` (focused window filtering, `ListView` row clickability, and scroll-viewport clipping) before snapshot rendering. When automatic runtime selection (`--android-runtime` omitted) fails to boot `apksim`, fall back to the default headless Android Emulator. The adbd shell accepts pushes but rejects `timeout` and executing a pushed program with exit 127. Run self-terminating test APKs directly under the test runner’s process group.

The [emulator command line](https://developer.android.com/studio/run/emulator-commandline) allows adb access with `-no-window`. Skip audio and the boot animation. [Automated Test Devices](https://developer.android.com/studio/test/managed-devices) disable hardware rendering, which rules them out for visual checks that depend on it.

In a local Apple Silicon scroll test, automatic GPU selection switched the headless emulator to SwiftShader. Host rendering brought CPU use back near the windowed baseline. The local headless profile selects the host GPU and requests 30 Hz for that launch. Use `LEPTOSKIT_EMULATOR_PROFILE=full` for the SDK defaults when judging frame pacing. Never edit the AVD or persist a refresh rate. [avdslim](https://github.com/kdbhalala/avdslim) illustrates the wider effects of tuning AVD configuration and guest services.

Use [adb screenrecord and pull](https://developer.android.com/tools/adb) only on request. Select the serial for every operation and delete the temporary device file even after failure.

## iOS

Boot with `simctl bootstatus` and leave the viewer closed by default. Headful launches try Simulator first, then [Device Hub](https://developer.apple.com/documentation/xcode/managing-your-simulated-and-physical-devices-in-device-hub) for Xcode 27. [Xcode 11 release notes](https://developer.apple.com/documentation/xcode-release-notes/xcode-11-release-notes) explain why disabling the framebuffer breaks screenshots and video.

Keep system services intact. The service lists in [simslim](https://github.com/MobAI-App/simslim) and [SimLock](https://incubator.callstack.com/simlock/docs/concepts/slim-simulators.html) show how persistent changes can affect push notifications, universal links and StoreKit. Start timing after `simctl io` reports readiness and let it finalize the movie on SIGINT.

## Repeat the comparison

1. Record host hardware, OS and SDK versions, device image, resolution, app build and snapshot state. Use the same app data, orientation and scripted scroll sequence for each run.
2. Start with the device shut down. Run `lk device boot ID --local --headful`, then repeat with the default and, for Android on Apple Silicon, the full profile. Use the same AVD or simulator UDID. Between runs, shut down the running ID from `lk device list` with `lk device shutdown ID --local`.
3. Measure boot to readiness. Sample the emulator or simulator process tree's CPU and resident memory once per second for 60 seconds idle and 60 seconds scrolling. Check the Android renderer with `adb -s SERIAL shell dumpsys SurfaceFlinger`. Repeat three times per mode and compare medians.
4. Separately capture a screenshot and a ten-second clip during the same flow. Check playback, duration, rendered content and device cleanup. Repeat the flow on a connected Android phone using its serial as a visual reference. Leave that phone running.
