<h1 align="center">leptoskit_windows</h1>

<p align="center">
  <strong>leptoskit_windows</strong> renders shared leptoskit elements as Win32 windows and native controls, with every element owning a child window and interactive elements using real Windows controls.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_windows"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_windows"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_windows"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_windows.svg"></a>
  <a href="https://docs.rs/leptoskit_windows"><img alt="docs.rs" src="https://docs.rs/leptoskit_windows/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

Renders shared leptoskit elements as Win32 windows and native controls. The backend owns its HWNDs on one UI thread and consumes the existing Yoga mutation stream; it does not embed a browser or create a second layout tree.

The executable must include the provided `app.manifest` to enable version 6 common controls and layered child windows on Windows 10 and later. The crate embeds this manifest in its own MSVC integration tests and examples. An application must embed it in its executable too. The MSVC linker arguments are `/MANIFEST:EMBED` and `/MANIFESTINPUT:<absolute path to app.manifest>`.

`examples/probe.rs` contains a retained application host. Create `WindowsWindow` first, set the backend DPI to `window.dpi()`, and then construct `NativeSurface`. The resize listener receives logical width, logical height, and monitor DPI. When the DPI changes, call `backend_mut().set_dpi(dpi)` followed by `surface.refresh_text_measurer()` before updating the viewport. GDI font metrics are immutable within each measurement cache generation. The host handles native pixel allocation and the system's suggested DPI rectangle. `set_key_listener` offers each key press to the application before a control acts on it: pass it to `NativeSurface::dispatch_event` as `NativeEvent::Key` and return the outcome, and `on_key` and `use_shortcut` work.

Every element has a Yoga-sized frame inside a composition window. The composition window encloses visible overflow and applies subtree opacity once, including overlapping children. Explicit clipping, rounded corners, and scroll viewports constrain the native child hierarchy. A transparent, unclipped container draws nothing of its own, so overlapping siblings beneath it stay visible and receive input. A translucent background on a childless, borderless container, such as a modal scrim, blends over whatever lies beneath. Classic child windows cannot blend their own content per pixel, so a translucent background behind text, controls, or children is flattened over the nearest ancestor background. Logical ownership and event ancestry remain the shared element tree.

Editors use standard `EDIT` controls. Buttons, switches, checkboxes, radios, and Pressables use standard `BUTTON` controls. Sliders use a standard trackbar whose pointer coordinates map into the shared `f64` domain. Its UI Automation RangeValue provider exposes the actual bounds, value, and step. Progress bars use common controls, and activity indicators use a UI-thread timer. All programmatic commits suppress input callbacks, and native proposals restore application-owned values after callbacks.

For editors that need strict app-owned text and directed UTF-16 selections without native mutation, `WindowsBackend::attach_text_view` attaches an opt-in controlled `TextView` to a live `TextArea` control. It keeps the underlying `EDIT` control read-only, preserves exact UTF-16 code units and line endings, delivers revision-bound `TextEditIntent` values with deferred bounded clipboard/IME `BulkText` payloads, revokes stale intents on rebind/selection/focus changes, and supports deterministic listener teardown via `TextView::detach` and `TextView::callbacks_retired`. `WindowsWindow` also supports `set_close_listener` / `clear_close_listener` / `request_close` for `WM_CLOSE` veto and `callbacks_retired` after `WM_NCDESTROY`.

A `Modal` and a `Popover` each show in a popup window owned by the top-level window their parent is in, so their windows are never children of their parent's. A modal's popup is as large as what the modal holds and disables its owner while it is up. `WM_CLOSE`, the dialog manager's cancel command (Escape) and, for a popover, losing activation dispatch `NativeEvent::Dismiss` and leave the popup up: the next tree closes it. A popover whose `initial_focus` is outside it is shown without activation, and `WindowsWindow`'s message loops tell it of a press elsewhere. `overlay_shown` and `overlay_window` let tests check this. `WindowsWindow`'s message loops hand Tab and Escape to the popup a message belongs to; an overlay that is open before the host is shown appears from `WindowsWindow::show`.

Images load ordinary local paths and file URLs through Windows path decoding. PNG, JPEG, GIF, WebP, BMP, and ICO files are supported. Rendering preserves image alpha. Missing or invalid sources produce an `image_error` diagnostic without exposing the source path. The backend does not fetch remote URLs.

Run the native checks on Windows with an interactive desktop.

The probe writes `widgets.png` with only its own client area and `report.json` with the renderer and DPI. Screenshot capture requires the probe window to be visible and unobscured. The tests exercise actual control classes and allocation, accepted and rejected input, queued keyboard handling, MSAA and UI Automation, secure editing, overflow hit testing, grouped opacity pixels, alpha image pixels, both-axis scrolling, DPI, animation shutdown, and host teardown.

Native execution is required to validate this backend. A cross-target Cargo check is supplemental evidence. On a machine without Windows, the renderer verdict remains **NOT VERIFIED** until the Windows tests and screenshot inspection succeed.

## Generated host limits

<!-- {=generatedHostLimits} -->

Generated macOS, iOS, and Android apps use the Swift or Kotlin renderers in `leptoskit_bridge_ffi`. They support all built-in widget kinds, including layout, text, rich text, forms, inputs, pickers, controls, modals, popovers, scroll views, images, vectors, Rive, and media surfaces. Names, descriptions, roles, states, and live regions reach each platform's screen reader; a labelled `Vector` is an accessible image and `Rive` can be decorative. Generated Linux, Windows, and terminal apps use the full Rust backends and automatically register Rust runtime plugins (`Sync`, `Worker`, and `Async` flavours, including the desktop `updater` plugin when `[updater].enabled = true` on macOS, Windows, and Linux); app-owned `Service` plugins still require explicit registration in a custom host. Automatic code push update checks, staging, rollback, and old-version cleanup run across generated iOS, Android, macOS, Linux, and Windows hosts (supporting in-app hot refresh without restarting on desktop, plus `next-launch` and `force-restart` modes). Generated Linux, Windows, and terminal runners also support `[codepush.provenance]` verification, pinning the host provenance constants and enforcing `WasmHost::set_plugin_policy` from `[native].plugins` (with a host-owned verification bar provided by `leptoskit_gtk::verification` on Linux GTK 4).

<!-- {/generatedHostLimits} -->

## How it fits

<!-- {=windowsSummary} -->

The backend owns its HWNDs on one UI thread and consumes the existing Yoga mutation stream; it never embeds a browser or creates a second layout tree. The executable includes the provided manifest for version 6 common controls and layered-window support.

<!-- {/windowsSummary} -->

## Use it

```powershell
cargo test -p leptoskit_windows --test widgets -- --test-threads=1
cargo run -p leptoskit_windows --example probe -- native-artifacts/windows
```

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_windows)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
- [Windows](https://leptoskit.dev/docs/platforms/windows-linux.html)
