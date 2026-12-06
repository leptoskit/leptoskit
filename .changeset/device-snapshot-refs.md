---
"leptoskit_testing": minor
"leptoskit_cli": minor
---

# Compact device snapshots with refs and four device steps

`leptoskit device` and `leptoskit mcp` can now read the screen as a compact accessibility tree with short refs (`@e1`, `@e2`, …) and act on those refs without opening an Appium session on Android.

- Add the `snapshot` step (CLI `leptoskit device snapshot` with `--interactive`, `--depth`, `--unchanged-since`, `--driver`, and `--json`; MCP `snapshot` tool), reading Android screens directly via `adb exec-out uiautomator dump /dev/tty` and iOS/macOS screens through the driver session.
- Add `Locator::Ref` (`{"by":"ref","value":"e3"}` or pinned `"e3@<hash>"`, CLI `--locator-ref`) so `tap` and `enter_text` target elements from the last snapshot (`adb` ref tables persist under `<target.artifacts>/refs/`; driver snapshot refs live in memory for a single `device run`).
- Add `wait` (up to 60,000 ms), `open_url` (CLI `device open-url`), `set_appearance` (CLI `device appearance`), and `clear_app_data` (CLI `device clear-app-data`), all routed through configured remotes with proper Android device-shell quoting.
- Scale inline MCP `screenshot` PNGs to at most `max_edge` pixels on the longest edge (default 1568, `0` for original resolution, never upscaling) while keeping the saved artifact at full resolution and reporting original size, returned size, and per-axis coordinate scale factors (`scale_x`, `scale_y`).
- **Behavior change (`start_app` on Android):** every Android `adb shell` invocation now quotes each element of `start_app` `arguments` as a single literal device-shell argument. Control documents that previously packed multiple words into one element (such as `["--es greeting hello"]`) must now pass each token as its own element (`["--es", "greeting", "hello"]`).
