<h1 align="center">leptoskit_gtk</h1>

<p align="center">
  <strong>leptoskit_gtk</strong> renders the shared element tree as real GTK4 Linux widgets, consuming the same Yoga mutation stream as every other backend.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_gtk"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_gtk"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_gtk"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_gtk.svg"></a>
  <a href="https://docs.rs/leptoskit_gtk"><img alt="docs.rs" src="https://docs.rs/leptoskit_gtk/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

Real GTK4 Linux widgets consuming leptoskit's shared native mutation stream.

Initialize GTK on the application thread, construct `GtkBackend`, and use it in `NativeSurface`. `open_window` hosts a committed root; `run_application` runs the GTK event loop until the windows close. Controls emit typed events through `set_event_listener`. `set_key_listener` offers each key press to the application before a control acts on it: pass it to `NativeSurface::dispatch_event` as `NativeEvent::Key` and return the outcome, and `on_key` and `use_shortcut` work. Application state owns values, including rejected input proposals. Updates preserve native widget identity and editor focus; replacing the root rebinds the existing window.

Retain the surface in `Rc<RefCell<_>>` for an interactive application. Install an event listener holding a `Weak` surface reference, dispatch the event, and reconcile the next `Element` tree. `set_resize_listener` receives logical pixel dimensions from the event loop after native allocation; its callback can safely call `NativeSurface::set_viewport`. Hosts embedding GLib may drive its main context instead of `run_application`.

For a guest that has not committed its first tree yet, `create_window` shows an empty native host. The next committed root attaches to that host automatically. Mount and appearance changes suppress programmatic input notifications, so host setup can safely retain its normal surface borrow.

Every node has a zero-minimum outer GTK frame with exact Yoga geometry. Native interiors preserve their font and toolkit chrome sizes; deliberately tiny outer boxes clip the interior instead of scaling text or expanding the layout.

The backend renders containers, labels and text runs, images, vector drawings, scroll documents, buttons and rich pressables, editable and secure fields, switches, checkboxes, grouped radios, sliders, progress bars, and activity indicators as GTK widgets. Pango provides native text shaping and measurement, including declared writing direction. `GtkTextMeasurer` copies the font-metric hinting GTK applies on the host display; after a window moves to a display with a different scale, call `NativeSurface::refresh_text_measurer`. Images load local file paths and file URLs. Vector drawings paint their paths with cairo after mapping the view box onto the frame, so stroke widths stay in layout units; they paint past the frame unless the element clips. A labelled drawing is an accessible image; an unlabelled one is decorative. The host's explicit color scheme updates GTK's display-wide native theme preference.

A `Modal` shows in a modal, undecorated `gtk::Window` above the window its parent is in, and a `Popover` in a `gtk::Popover` hung from the tree's root frame at the place layout gave it, so neither one's frame sits in its parent's. Escape, the window manager's close and a press outside a popover dispatch `NativeEvent::Dismiss` and leave the overlay up: the next tree closes it. `overlay_shown`, `overlay_window` and `overlay_popover` let tests check this. An overlay needs a window, so one that is open before `open_window` shows with it. A host that puts `view(root)` in a window of its own gets overlays on the first commit after that window is mapped.

GTK sliders use a normalized numeric accessibility range of `0..1`, matching GTK4's native accessibility setters; their accessible value text and spoken description expose the shared numeric value and bounds. The description also reaches older GTK4 AT-SPI implementations that omit value text from their numeric interface. Typed events always use the shared `f64` range and canonical step grid. Radios publish group position relations and a spoken position description because GTK4.8 does not export those relations as AT-SPI attributes. Pressable descendants remain decorative in the accessibility tree.

Requires GTK 4.6 or newer; verified on GTK 4.8.3. On Debian/Ubuntu, install `libgtk-4-dev`, `pkg-config`, `xvfb`, `xauth`, `dbus-x11`, `at-spi2-core`, `fonts-dejavu-core`, and `xdotool`. Run the native harness with the command under "Use it" below.

The harness opens actual GTK windows, sends pointer and keyboard input, queries and sets AT-SPI values, and compares allocations, text metrics, focus, scrolling, and rendered pixels. Generated fixture images and snapshots go under `target/native-widgets/gtk/<process-id>/`; set `LEPTOSKIT_GTK_ARTIFACTS` to change the parent directory. Each run includes a readable `catalog.png` plus geometry, clipping, paint, rounded-control, and writing-direction artifacts.

## Generated host limits

<!-- {=generatedHostLimits} -->

Generated macOS, iOS, and Android apps use the Swift or Kotlin renderers in `leptoskit_bridge_ffi`. They support all built-in widget kinds, including layout, text, rich text, forms, inputs, pickers, controls, modals, popovers, scroll views, images, vectors, Rive, and media surfaces. Names, descriptions, roles, states, and live regions reach each platform's screen reader; a labelled `Vector` is an accessible image and `Rive` can be decorative. Generated Linux, Windows, and terminal apps use the full Rust backends and automatically register Rust runtime plugins (`Sync`, `Worker`, and `Async` flavours, including the desktop `updater` plugin when `[updater].enabled = true` on macOS, Windows, and Linux); app-owned `Service` plugins still require explicit registration in a custom host. Automatic code push update checks, staging, rollback, and old-version cleanup run across generated iOS, Android, macOS, Linux, and Windows hosts (supporting in-app hot refresh without restarting on desktop, plus `next-launch` and `force-restart` modes). Generated Linux, Windows, and terminal runners also support `[codepush.provenance]` verification, pinning the host provenance constants and enforcing `WasmHost::set_plugin_policy` from `[native].plugins` (with a host-owned verification bar provided by `leptoskit_gtk::verification` on Linux GTK 4).

<!-- {/generatedHostLimits} -->

## How it fits

<!-- {=gtkSummary} -->

Initialize GTK on the application thread, construct `GtkBackend`, and hand it to `NativeSurface`. `open_window` hosts a committed root and `run_application` drives the loop; GTK objects stay on their creating thread.

<!-- {/gtkSummary} -->

## Use it

```sh
cargo check -p leptoskit_gtk
```

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_gtk)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
- [Linux](https://leptoskit.dev/docs/platforms/windows-linux.html)
