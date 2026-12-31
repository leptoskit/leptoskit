---
"leptoskit_cli": major
"leptoskit_testing": minor
---

# Start mobile devices in the background

`leptoskit dev` and `leptoskit device boot` now start Android emulators and iOS simulators without opening a window. Screenshots still work. Pass `--headful` to see a new device, or set `target.headless` to `false` in a control document. On SSH the window opens on the remote host.

`dev` prints the device ID and the command to shut it down. Running devices stay as they are. Android tests also skip the boot animation when they start an emulator.

On Apple Silicon Macs, new local headless Android emulators use the host GPU at 30 Hz. Set `LEPTOSKIT_EMULATOR_PROFILE=full` to keep the usual renderer and refresh rate without opening a window.

**Breaking Rust API change.** When constructing `leptoskit_cli`'s `dev::Options`, `cli::Command::Dev` or `device::DeviceCommand::Boot`, add `headful: false` for the new default. Use `headful: true` to keep the previous visible `dev` launches. In exhaustive patterns, bind `headful` or use `..` to ignore it.
