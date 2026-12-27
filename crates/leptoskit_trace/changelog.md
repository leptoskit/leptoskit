# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_trace` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Follow the text size people set on their device

_Owner:_ Ifiok Jr. · _Introduced in:_ [44c8743](https://github.com/leptoskit/leptoskit/commit/44c8743db6b05324be368d66dcb13a9b677cbd58)

Text in an iOS, Windows, or Linux app now grows with the text size the person chose in their device's settings, as it already did in a generated Android app. The app measures the larger text and lays the screen out again, also when the setting changes while it runs.

A new iOS, Windows, or Linux app does this by itself, and so does an existing iOS app after its next build. In an existing Windows or Linux app, add a line to your host program before it calls `start`:

```rust
// linux/src/main.rs
if let Some(settings) = gtk::Settings::default() {
	host.set_text_scale(leptoskit::gtk::text_scale(&settings));
}

// windows/src/main.rs
app.set_text_scale(WindowsWindow::text_scale());
```

To follow a change while the app runs, call it again from `connect_gtk_xft_dpi_notify` on Linux, or when `WindowsWindow::take_settings_change` returns true on Windows.

`NativeSurface`, `WasmHost`, and `DirectHost` have `set_text_scale`, and `leptoskit_gtk::text_scale`, `WindowsWindow::text_scale`, `AndroidBackend::text_scale`, and `leptoskit_uikit::text_scale` read the setting. `UIKitHost` follows it by itself. `WidgetTester::set_text_scale(2.0)` shows a test what someone with text twice as large sees.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_trace` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Deterministic trace recording and replay for Wasm guests

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1374](https://github.com/leptoskit/leptoskit/pull/1374)

Add the core record-and-replay foundation for native Wasm guests:

- **`leptoskit_trace`**: new platform-free crate defining the portable `.lktrace` trace format (header, sequence-numbered input tape with millisecond offsets, commit and plugin-request observations, and session outcome), compressed JSON codec (`LKTRACE1` magic + format version + gzip via `flate2`), replay outcome and tree snapshot types (`Reproduced`, `Diverged`, `NotReproduced`), and shape-preserving / fixed-length secure text redaction (`Redaction` policy defaulting to recording everything).
- **`leptoskit_native` (`guest` feature)**: installs a panic hook that writes the panic message and source location into a fixed static buffer without heap allocation and exports it through the optional `leptoskit_panic_info() -> i64` ABI function. No new host import is required, so older hosts continue to load newer guests.
- **`leptoskit_wasm`**: adds opt-in recording (`WasmHost::start_recording` / `take_trace`, off by default at one branch and zero allocations) capturing every host-to-guest boundary input and observation up to an 8 MiB default cap, reads `leptoskit_panic_info` after traps, and adds `leptoskit_wasm::replay` for exact headless replay with guest SHA-256 verification, observation divergence detection, and `--until <step>` element tree inspection.

### Fixes

#### Inspect and replay traces from `lk debug` and `lk mcp`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1395](https://github.com/leptoskit/leptoskit/pull/1395)

Add offline trace inspection and deterministic replay to `leptoskit debug` and `leptoskit mcp`:

- **`trace_store`** (`.leptoskit/traces/<id>.lktrace` and content-addressed `.leptoskit/traces/guests/<sha256>.wasm`): lists traces newest first, loads by id or file path, saves traces with optional guest binaries, and verifies guest SHA-256 digests against the store or `--guest <path>`.
- **`lk debug` subcommands**: `lk debug traces [--json]`, `lk debug trace show <trace> [--json] [--inputs N]` (outcome, header metadata, observation counts, and plain-word input descriptions with resolved node targets when the guest is cached), and `lk debug replay <trace> [--until <step>] [--guest <path>] [--depth N] [--json]`.
- **`lk mcp` trace tools**: `trace_list`, `trace_show`, `trace_replay`, and `trace_inspect` with bounded context outputs.
- **Additive replay helpers**: `TreeNode` in `leptoskit_trace` carries optional `label`, `source`, and `component` metadata populated by `leptoskit_wasm::replay`, alongside `replay_with_snapshots` and `EventKind::from_code` / `EventKind::name`.
- **Docs and skill**: adds the trace replay guide and the "Debug a crash from a trace" workflow in `skills/leptoskit/SKILL.md`.
