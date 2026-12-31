---
"leptoskit_cli": minor
"leptoskit_testing": minor
---

# Record a mobile screen on demand

Run `lk device record clip.mp4 --device emulator-5554 --seconds 5` to capture a local Android phone or emulator. For an iOS simulator, use its UDID and a `.mov` path. Both work without a window. The `device_record` step saves the clip as an artifact in JSON and MCP control runs.
