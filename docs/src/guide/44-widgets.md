# Home-screen and desktop widgets

Someone tracking a run wants to see the distance without opening your app, and to pause it with one tap. A widget puts that on the home screen of a phone or the desktop of a Mac. Normally that means a WidgetKit extension in Swift, an App Widget in Kotlin, and storage both can share. With leptoskit you describe the widget once in Rust, and the build generates the rest.

Widgets work on macOS 14 and later, iOS 17 and later, and Android. There is no widget backend for Windows, Linux, the browser, or the terminal.

## Declare the widget

Add the plugin to your app crate, and to each native host package you keep yourself:

```toml
[dependencies]
leptoskit_plugin_home_widgets = { version = "0.6.0", features = ["guest"] }
```

Then say in `leptoskit.toml` which widgets people can add:

```toml
[native]
package_id = "com.example.tracker"
plugins = ["home-widgets"]

[native.ios]
app-group = "group.com.example.tracker"

[[native.widgets]]
kind = "run"
name = "Current run"
description = "Distance and time, with a pause button"
sizes = ["small", "medium", "lock-rectangular"]
```

- `kind` is the name your code publishes the widget under. A widget someone has placed is tied to it, so renaming it removes theirs.
- `name` and `description` are what people read when they choose a widget.
- `sizes` can be `small`, `medium`, `large`, `extra-large`, `lock-inline`, `lock-circular`, and `lock-rectangular`. A platform leaves out the ones it doesn't have: the three Lock Screen sizes exist only on iPhone and iPad, and `extra-large` only on iPad and Mac.
- iOS needs an App Group, the storage an app shares with its extension. macOS and Android need nothing here.

An app with several [application targets](34-application-targets.md) can declare widgets for one of them under `[[targets.<name>.native.widgets]]`.

## Publish what it shows

A widget isn't a small window. Your app usually isn't running when the system draws it, so publish a new picture whenever something in it changes:

```rust,ignore
use leptoskit_plugin_home_widgets::Kind;
use leptoskit_plugin_home_widgets::guest::HomeWidgets;
use leptoskit_plugin_home_widgets::layout::Button;
use leptoskit_plugin_home_widgets::layout::Column;
use leptoskit_plugin_home_widgets::layout::Icon;
use leptoskit_plugin_home_widgets::layout::Layouts;
use leptoskit_plugin_home_widgets::layout::Size;
use leptoskit_plugin_home_widgets::layout::Spacer;
use leptoskit_plugin_home_widgets::layout::Text;
use leptoskit_plugin_home_widgets::layout::TextStyle;
use leptoskit_plugin_home_widgets::layout::Widget;

async fn show(distance: &str) -> Result<(), leptoskit_bridge::Error> {
	let small = Column()
		.gap(4)
		.child(Text("Morning run").style(TextStyle::Caption))
		.child(Text(distance).style(TextStyle::Display))
		.child(Spacer())
		.child(Button("pause", "Pause").icon(Icon::Pause));
	let widget = Widget::new(
		Kind::new("run")?,
		Layouts::new().size(Size::Small, small),
	)
	.link("tracker://run");

	HomeWidgets::new()?.publish(&widget).await
}
```

A layout is made of `Column`, `Row`, `Text`, `Symbol`, `Progress`, `Button`, and `Spacer`. The system's own views draw it, with the system's font and the person's text size. Give each size its own layout. `medium`, `large`, and `extra-large` fall back to the next smaller one you gave; a Lock Screen size needs its own.

`fill` shares out the room that is left. In a row, everything that fills gets an equal width. In a column, a filling text grows taller, and a filling button takes the whole width. Give a button colours with `paint`. When its surface is close to the widget's background, add a line around it with `edge`, so people can see where to press. Buttons are taller on a phone than on a Mac (48 dp on Android, 44 points on iPhone and 32 on a Mac), so a medium widget has room for one row of them there.

- **Colours** come in pairs: `Paint::new(0x1C1C1E, 0xFFFFFF)` is the colour on a light surface, then on a dark one. Text without a paint uses the system's colour.
- **Changes you already know about**, such as an event that ends at six, go in the same widget with `change(epoch_seconds, layouts)`. The system switches to them with your app closed, sometimes a few minutes late.
- **Private text** marked with `.private()` is hidden while an iPhone or iPad is locked. Android shows it.

Publishing the same picture twice does nothing, so you can publish after every update. The system does limit how often it redraws a widget. Show "Running since 9:10", not a clock that counts seconds.

In a test, `widget.now().get(Size::Small)` is the layout for a size, and it prints as an outline you can compare: `text "4.2 km"`, `button pause "Pause"`. `widget.encode()` fails on anything a host would refuse, such as a text over 256 bytes.

## Answer a button

Wait for presses in one task that runs as long as your app does:

```rust,ignore
let widgets = HomeWidgets::new()?;

while let Ok(press) = widgets.next_press().await {
	if press.kind().as_str() == "run" && press.id() == "pause" && press.age_seconds() < 60 {
		pause_run().await;
	}
}
```

A press reaches your app while it runs. If it isn't running, or iOS has suspended it, the press waits until the app is next opened, and `age_seconds` says how old it is. Ignore one that no longer makes sense.

That suits a Mac app that stays in the menu bar. On a phone, where your app is closed most of the time, give the button a link instead. Pressing it opens the app there:

```rust,ignore
Button("pause", "Pause").link("tracker://run/pause")
```

Any app can open your links, so a link should show the screen where someone pauses, not pause by itself.

`Button("open", "Open Tracker").opens_app()` opens the app without a link. Use it in a widget that says your app is closed, where a press that waits for the app would seem to do nothing.

## Publish from the host

An app that works in the background can have its Swift host, or native Rust code behind it, decide what the widget shows. Encode the same `Widget` with `widget.encode()`, and hand the bytes to the host:

```swift
import LeptosKitHomeWidgets

let widgets = LeptosKitWidgetHost()
try widgets?.publish(content)

while let press = try await widgets?.nextPress() {
    handle(press.kind, press.button)
}
```

On iOS, pass the App Group: `LeptosKitWidgetHost(appGroup: "group.com.example.tracker")`. Use this or the plugin in your screens, not both, because each press is delivered once.

## Ship it

- **macOS:** building an app with widgets needs Xcode. The widget appears in the gallery after the app has been opened once. A Developer ID release signs the widgets along with the app. The app and its widgets share a folder through a sandbox exception meant for apps outside the Mac App Store. For the store, build with `--without-widgets`; `LeptosKitWidgetHost()` is then nil, and `publish` returns `Unavailable`.
- **iOS:** turn on the App Group for your app's identifier in your Apple developer account. Use automatic signing: a manual profile covers only the app, and the widgets need their own. `--without-widgets` leaves them out there too.
- **Android:** the widgets are part of the app, with nothing more to set up.

## Draw your own

A widget that needs a chart or a map still takes native code. The plugin's `set` and `set_timeline` store text that your own WidgetKit extension, `AppWidgetProvider`, or Jetpack Glance receiver can read. See [iOS](../platforms/ios.md#home-screen-lock-screen-standby-and-control-center-widgets) and [Android](../platforms/android.md#app-widgets-jetpack-glance-and-quick-settings-tiles).
