<h1 align="center">leptoskit_android</h1>

<p align="center">
  <strong>leptoskit_android</strong> is the Android Views backend: it applies the shared mutation stream to real Android views, with Yoga owning exact outer frames and Android owning each control's interior.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_android"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_android"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_android"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_android.svg"></a>
  <a href="https://docs.rs/leptoskit_android"><img alt="docs.rs" src="https://docs.rs/leptoskit_android/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

Android Views backend for `NativeSurface`. Compile `android/WidgetHost.kt` into an Android application and construct `AndroidBackend::new` from the host object on the UI thread. Set `android:supportsRtl="true"` on the manifest's application so Android honors the shared writing direction. `WidgetHost` accepts the view's `Context`. Keep the Rust surface alive for the Activity lifetime. Mount the root with `WidgetHost.mount(rootId, frameLayout)` so fixed dimensions and margins retain their Yoga allocation. Forward `onStart` and `onStop` to `WidgetHost.setForeground`, and drop the surface in `onDestroy`.

Every built-in shared primitive renders a real Android view. Yoga owns exact outer frames in logical dp; Android controls own their interior chrome. Text uses `TextPaint` and `StaticLayout` with matching drawing fonts. Images accept local paths, file URLs, and explicit `android.resource` URIs. Network loading is not implicit. The Kotlin host is independent of the native plugin ABI.

Native callbacks propose typed events to the single backend listener. Forward them to `NativeSurface::dispatch_event` and commit application state. The host restores the latest committed values after rejected actions and reentrant updates/removals. The backend and views stay on the UI thread; only the pure text measurer may cross threads.

A `Modal` shows in a `Dialog` and a `Popover` in a `PopupWindow`, so neither one's view sits in its parent's. The dialog is sized to what the modal holds and needs the host's `Context` to lead to an Activity. Back, Escape and a touch outside dispatch `NativeEvent::Dismiss` and leave a dialog up: the next tree closes it. Back closes a popup window itself, so the host reports `Dismiss` and shows the popup again if the tree still has it open. `overlayShown`, `overlayDialog` and `overlayPopup` on `WidgetHost` let tests check and drive this.

Run `cargo run -p leptoskit_android --example verify_device` with `ANDROID_SERIAL` naming a dedicated emulator. The Rust verifier builds and runs the real test Activity on macOS or Linux. It preserves an explicit `JAVA_HOME`, uses the SDK's NDK, and writes APK, assertion logs, and a screenshot under `LEPTOSKIT_ANDROID_ARTIFACTS`. `--coverage` instruments the library and also pulls its LLVM profile as `coverage.profraw`. The packaging, signing, and install steps live in the workspace's `setup/android_apk` crate, which the gallery's `verify_mobile` shares.

The verifier requires SDK API 35, build-tools 36.0.0, NDK 27.1.12297006, `kotlinc`, Java 17 or newer, `curl`, and `zip`. The Activity requires Android 9 (API 28). Both `arm64-v8a` and `x86_64` test ABIs are supported. The verifier pins Kotlin stdlib 2.1.21 by SHA-256 to match D8 metadata support, and aligns the native library and APK for 16 KiB pages. It checks actual Android controls, controlled rejection and replacement, native accessibility, logical viewport changes, RTL text, background state, scroll extents, and animation teardown. `widgets.png` captures the hardware-rendered Activity with PixelCopy.

## Generated host limits

<!-- {=generatedHostLimits} -->

Generated macOS, iOS, and Android apps use the Swift or Kotlin renderers in `leptoskit_bridge_ffi`. They support all built-in widget kinds, including layout, text, rich text, forms, inputs, pickers, controls, modals, popovers, scroll views, images, vectors, Rive, and media surfaces. Names, descriptions, roles, states, and live regions reach each platform's screen reader; a labelled `Vector` is an accessible image and `Rive` can be decorative. Generated Linux, Windows, and terminal apps use the full Rust backends and automatically register Rust runtime plugins (`Sync`, `Worker`, and `Async` flavours, including the desktop `updater` plugin when `[updater].enabled = true` on macOS, Windows, and Linux); app-owned `Service` plugins still require explicit registration in a custom host. Automatic code push update checks, staging, rollback, and old-version cleanup run across generated iOS, Android, macOS, Linux, and Windows hosts (supporting in-app hot refresh without restarting on desktop, plus `next-launch` and `force-restart` modes). Generated Linux, Windows, and terminal runners also support `[codepush.provenance]` verification, pinning the host provenance constants and enforcing `WasmHost::set_plugin_policy` from `[native].plugins` (with a host-owned verification bar provided by `leptoskit_gtk::verification` on Linux GTK 4).

<!-- {/generatedHostLimits} -->

## How it fits

<!-- {=androidSummary} -->

Compile `android/WidgetHost.kt` into an Android app and construct `AndroidBackend::new` on the UI thread. Every built-in primitive renders a real view; callbacks propose typed events that the app commits through `NativeSurface`.

<!-- {/androidSummary} -->

## Use it

```rust,ignore
use leptoskit_android::AndroidBackend;
use leptoskit_native::NativeSurface;

let backend = AndroidBackend::new(host);
let surface = NativeSurface::new(backend);
```

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_android)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
- [Android](https://leptoskit.dev/docs/platforms/android.html)
