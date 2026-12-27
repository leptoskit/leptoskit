---
"leptoskit_cli": minor
"leptoskit_gtk": minor
"leptoskit_native": minor
"leptoskit_tui": minor
"leptoskit_wasm": patch
"leptoskit_windows": minor
---

# Keyboard shortcuts and `on_key` on Linux and Windows

Linux and Windows apps now hear the keyboard. `on_key` gets each key press before the focused control acts on it, and `use_shortcut` runs wherever focus is, as on the web. The arrow keys work in `Tabs`, `RadioGroup` and `Menu`, and the arrow keys, Enter and Escape work in a `ComboBox` on Linux.

Shortcuts also run in terminal apps, where `Shortcut::primary` means Ctrl on every computer, and `F1` to `F12` reach `on_key` there.

A new app has this from the start. An app made with an earlier version keeps its own `linux/src/main.rs` and `windows/src/main.rs`: compare them with a newly generated app and add the `set_key_listener` call. An app that hosts `GtkBackend` or `WindowsBackend` itself does the same:

```rust
backend.set_key_listener(move |node, key| {
	surface.dispatch_event(node, &NativeEvent::Key(key.clone()))
});
```

On Linux, a menu that was opened a second time closed again at once. It now stays open.

A recorded trace no longer shows the letters a person typed when it is set to hide text.
