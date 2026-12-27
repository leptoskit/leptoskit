---
"leptoskit_cli": minor
"leptoskit_config": minor
"leptoskit_plugin_home_widgets": minor
---

# Home-screen and desktop widgets, described in Rust

Put your app's status and its main buttons on an iPhone's home screen or Lock Screen, a Mac's desktop, or an Android home screen. Describe the widget with `leptoskit_plugin_home_widgets::layout`, declare it in `leptoskit.toml`, and call `HomeWidgets::publish` whenever something it shows changes:

```toml
[[native.widgets]]
kind = "status"
name = "Status"
sizes = ["small", "medium"]
```

The build generates the WidgetKit extension or App Widget that draws it, and releases sign it along with the app. `HomeWidgets::next_press` tells a running app which button someone pressed. A Swift host that keeps running without a window can use `LeptosKitWidgetHost` instead.

iOS needs an App Group, set as `app-group` under `[native.ios]`. Build with `--without-widgets` for the Mac App Store, or for iOS with a manual provisioning profile. The new [widgets guide](https://leptoskit.dev/docs/guide/44-widgets.html) covers the rest.
