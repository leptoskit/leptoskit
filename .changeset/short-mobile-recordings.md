---
"leptoskit_cli": major
"leptoskit_testing": major
---

# Record a mobile screen on demand

Run `lk device record clip.mp4 --device emulator-5554 --seconds 5` to capture a local Android phone or emulator. For an iOS simulator, use its UDID and a `.mov` path. Both work without a window. The `device_record` step saves the clip as an artifact in JSON and MCP control runs.

**Breaking Rust API change.** If you match these enums exhaustively, add an arm for `leptoskit_cli::device::DeviceCommand::Record { target, path, seconds }` or `leptoskit_testing::control::Step::DeviceRecord { seconds }` in the corresponding match.
