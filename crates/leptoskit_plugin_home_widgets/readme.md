<h1 align="center">leptoskit_plugin_home_widgets</h1>

<p align="center">
  <strong>leptoskit_plugin_home_widgets</strong> is the leptoskit plugin for home-screen and desktop widget snapshots on iOS WidgetKit, Android App Widgets, and macOS WidgetKit.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_plugin_home_widgets"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_plugin_home_widgets"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_plugin_home_widgets"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_plugin_home_widgets.svg"></a>
  <a href="https://docs.rs/leptoskit_plugin_home_widgets"><img alt="docs.rs" src="https://docs.rs/leptoskit_plugin_home_widgets/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

Put an app's status and its main buttons on the home screen, the Lock Screen, or a Mac's desktop. Describe a widget with `layout`, declare it under `[[native.widgets]]` in `leptoskit.toml`, and publish it whenever something it shows changes. The build generates the extension that draws it with the system's own views.

| Platform        | What draws the widget           | Scope                                                                           |
| --------------- | ------------------------------- | ------------------------------------------------------------------------------- |
| iOS / macOS     | A generated WidgetKit extension | Layouts, button presses, stored snapshots; installed state is always `Unknown`  |
| Android         | A generated `AppWidgetProvider` | The above, plus best-effort installed queries against the app's own App Widgets |
| Browser         | Unavailable                     | No home-screen widget backend                                                   |
| Windows / Linux | Unavailable                     | No widget backend yet                                                           |

iOS needs an App Group, set as `app-group` under `[native.ios]`, for the storage the app shares with its extension. On macOS the two share a folder instead, which only works outside the Mac App Store.

An app can also draw its own widgets: `set` and `set_timeline` store text for an app-owned WidgetKit extension, `AppWidgetProvider`, or Jetpack Glance receiver to read. Configuration intents, Control Center controls, and Quick Settings tiles still need that native code.

## Binary protocol

All integers are little-endian `u32`. Strings are `u32` byte lengths followed by strict UTF-8. Every decoder rejects trailing bytes, truncated fields, invalid UTF-8 and values outside their domain before calling a platform API.

| ID | Method     | Request                                | Response         |
| -- | ---------- | -------------------------------------- | ---------------- |
| 0  | Capability | Empty                                  | Capability flags |
| 1  | Set        | Kind, family, title, body, URL strings | Empty            |
| 2  | Get        | Kind string                            | Snapshot         |
| 3  | Clear      | Kind string                            | Empty            |
| 4  | Reload     | Empty (all) or kind string             | Empty            |
| 5  | Installed  | Kind string                            | Installed `u32`  |
| 13 | Publish    | A `layout::Widget`, at most 64 KiB     | Empty            |
| 14 | Next press | Empty                                  | `layout::Press`  |

Capability bits: supported=1, can_reload=2, can_query_installed=4, shared_store=8. Family is System=0, Small=1, Medium=2, Large=3 or ExtraLarge=4. Installed is Unknown=0, None=1 or Some=2. Kinds are 1–64 ASCII letters, digits, `.`, `_` or `-`. Titles have at most 256 UTF-8 bytes, bodies 1024, URLs 2048. Titles must contain non-whitespace text. Control characters are rejected except line feeds and tabs in bodies. Empty URLs mean no deep link; non-empty URLs must include a scheme separator.

## How it fits

<!-- {=p_home_widgetsSummary} -->

Add `leptoskit_plugin_home_widgets` as a direct dependency and select the `home-widgets` plugin in `native.plugins`; supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and terminal hosts automatically register it where it has a Rust implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require explicit registration in a custom host. Guests enable the `guest` feature and reuse `guest::HomeWidgets` rather than resolving the plugin on every call. An app describes a widget once in Rust and declares it under `[[native.widgets]]`; the macOS, iOS, and Android builds generate the `WidgetKit` extension or App Widget that draws it and passes on its button presses.

<!-- {/p_home_widgetsSummary} -->

## Use it

```toml
[native]
plugins = ["home-widgets"]

[[native.widgets]]
kind = "status"
name = "Inbox"
```

```rust,ignore
use leptoskit_plugin_home_widgets::Kind;
use leptoskit_plugin_home_widgets::guest::HomeWidgets;
use leptoskit_plugin_home_widgets::layout::Button;
use leptoskit_plugin_home_widgets::layout::Column;
use leptoskit_plugin_home_widgets::layout::Layouts;
use leptoskit_plugin_home_widgets::layout::Size;
use leptoskit_plugin_home_widgets::layout::Text;
use leptoskit_plugin_home_widgets::layout::Widget;

let widgets = HomeWidgets::new()?;
let small = Column()
	.child(Text("3 unread"))
	.child(Button("read", "Mark read"));
let widget = Widget::new(Kind::new("status")?, Layouts::new().size(Size::Small, small));
widgets.publish(&widget).await?;

while let Ok(press) = widgets.next_press().await {
	// `press.id()` is "read".
}
```

[Home-screen and desktop widgets](https://leptoskit.dev/docs/guide/44-widgets.html) covers colours, sizes, dated changes, and what each platform needs.

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_plugin_home_widgets)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
- [Plugin inventory](https://leptoskit.dev/docs/platforms/plugin-inventory.html)
