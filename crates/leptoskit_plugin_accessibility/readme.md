<h1 align="center">leptoskit_plugin_accessibility</h1>

<p align="center">
  <strong>leptoskit_plugin_accessibility</strong> is the leptoskit plugin for screen reader announcements and the accessibility settings a person chose for their device.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_plugin_accessibility"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_plugin_accessibility"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_plugin_accessibility"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_plugin_accessibility.svg"></a>
  <a href="https://docs.rs/leptoskit_plugin_accessibility"><img alt="docs.rs" src="https://docs.rs/leptoskit_plugin_accessibility/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

People set up their device once: a screen reader, less motion, bolder or larger text, more contrast. This plugin tells the app what they chose, so it can stop a carousel from moving by itself or pick a layout with room for large text.

It also has a screen reader say something that no element on the screen shows, such as "Added to your basket". Text that is on the screen needs no plugin: put it in `Status` or `Alert`, which screen readers follow by themselves. See [Accessibility](https://leptoskit.dev/docs/guide/15-accessibility.html) in the guide.

A setting the platform doesn't tell apps about is `None`, never a guess. Offer the choice in the app itself where it matters.

Add the crate to the native host and select `"accessibility"` in `native.plugins`. No permission prompt is needed.

| Platform           | Screen reader | Reduce motion | Bold text   | More contrast | Less transparency | Text size | Watch for changes | Announce                |
| ------------------ | ------------- | ------------- | ----------- | ------------- | ----------------- | --------- | ----------------- | ----------------------- |
| iOS                | Yes           | Yes           | Yes         | Yes           | Yes               | Yes       | Yes               | Yes                     |
| macOS              | Yes           | Yes           | `None`      | Yes           | Yes               | `None`    | Yes               | Yes                     |
| Android            | Yes           | Yes           | Android 12+ | Android 14+   | `None`            | Yes       | Yes               | Yes                     |
| HarmonyOS          | Yes           | `None`        | Yes         | `None`        | `None`            | Yes       | Yes               | Yes, never interrupting |
| Windows            | Yes           | Yes           | `None`      | Yes           | Yes               | Yes       | `Unavailable`     | Windows 10 1709+        |
| Linux              | Yes           | Yes           | `None`      | Yes           | `None`            | Yes       | `Unavailable`     | GTK 4.14+               |
| Terminal, on Linux | Yes           | Yes           | `None`      | Yes           | `None`            | Yes       | `Unavailable`     | `Unavailable`           |
| Terminal, on macOS | Yes           | Yes           | `None`      | Yes           | Yes               | `None`    | `Unavailable`     | `Unavailable`           |
| Browser (`web`)    | `None`        | Yes           | `None`      | Yes           | Some browsers     | Yes       | Yes               | Yes                     |

- **Screen reader.** VoiceOver, TalkBack, HarmonyOS's screen reader, Narrator, NVDA, JAWS, or Orca. Browsers don't tell a page, on purpose. Don't offer a "screen reader version" of the app because of this setting; make the one version work.
- **Text size.** `1.0` is the usual size. LeptosKit already draws text at the size the person chose, so read it only to choose another layout.
- **Urgency.** `Polite` waits until the screen reader has finished its sentence, and is right for nearly everything. `Assertive` interrupts it.
- **Linux.** The settings come from the desktop's [settings portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Settings.html). A desktop without one leaves them `None`.
- **Browser.** A page built without a native host uses the `web` module: `web::snapshot`, `web::watch`, and `web::announce`. A new font size shows with the next change of another setting.

An announcement succeeds when no screen reader is running, so there is no need to check first. One without words is refused with `InvalidArgument`, and one longer than 4,096 bytes with `TooLarge`.

Dropping `wait_for_change` or `watch` removes the platform's observers. Only one of them may be active for each native plugin; another gets `Busy`. So start `watch` once, where the app starts, and keep the settings in a signal that every screen reads. A `watch` started in a screen goes on after the person leaves it, and coming back starts a second one. The result is the latest settings: changes in between can be merged into one.

Settings are exactly 24 bytes: five little-endian `u32` flags in the order of the struct's fields (`0` unknown, `1` off, `2` on), then the text scale as `f32` bits, where zero is unknown. An announcement is a `u32` urgency (`0` polite, `1` assertive) and the text as length-prefixed UTF-8. Method `0` reads the settings, method `1` waits for settings that differ from the 24 bytes it is given, and method `2` announces.

API reference: [Apple `UIAccessibility`](https://developer.apple.com/documentation/uikit/uiaccessibility), [Apple `NSAccessibility`](https://developer.apple.com/documentation/appkit/nsaccessibility), [Android `AccessibilityManager`](https://developer.android.com/reference/android/view/accessibility/AccessibilityManager), [HarmonyOS `accessibility`](https://gitcode.com/openharmony/docs/blob/master/en/application-dev/reference/apis-accessibility-kit/js-apis-accessibility.md), [Windows `UiaRaiseNotificationEvent`](https://learn.microsoft.com/en-us/windows/win32/api/uiautomationcoreapi/nf-uiautomationcoreapi-uiaraisenotificationevent), [GTK `Accessible.announce`](https://docs.gtk.org/gtk4/method.Accessible.announce.html), and [`prefers-reduced-motion`](https://developer.mozilla.org/en-US/docs/Web/CSS/@media/prefers-reduced-motion).

## How it fits

<!-- {=p_accessibilitySummary} -->

Add `leptoskit_plugin_accessibility` as a direct dependency and select the `accessibility` plugin in `native.plugins`; the generated iOS, Android, macOS, Windows, Linux, terminal, and HarmonyOS apps discover it from Cargo metadata and register it. Guests enable the `guest` feature and reuse `guest::Accessibility` rather than resolving the plugin on every call. A setting the platform doesn't tell apps about is `None`, and an announcement succeeds whether or not a screen reader is running.

<!-- {/p_accessibilitySummary} -->

## Use it

```rust,ignore
use leptoskit_plugin_accessibility::Urgency;
use leptoskit_plugin_accessibility::guest::Accessibility;

let accessibility = Accessibility::new()?;

let settings = accessibility.snapshot().await?;
let autoplay = settings.reduce_motion != Some(true);

accessibility
    .announce("Added to your basket", Urgency::Polite)
    .await?;
```

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_plugin_accessibility)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
- [Plugin inventory](https://leptoskit.dev/docs/platforms/plugin-inventory.html)
