---
"leptoskit_cli": patch
"leptoskit_gtk": minor
"leptoskit_windows": minor
---

# Say why a Windows or Linux app stopped

When a new Windows or Linux app can't go on, a message shows the reason after its window closes, and screen readers read it. Until now the window closed without a word, and the reason went only to the terminal.

An app made before this keeps its own `main`, so change the last lines of `windows/src/main.rs` and `linux/src/main.rs`:

```rust
fn main() -> runtime::AppResult<()> {
	application::run().inspect_err(|error| {
		leptoskit::windows::show_stopped("My App", &error.to_string());
	})
}
```

On Linux it is `leptoskit::gtk::show_stopped`.
