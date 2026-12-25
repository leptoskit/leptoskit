---
"leptoskit_aria": minor
---

# Style a Menu and its items

A `Menu` had no way to give its list a background, a border or a width. On Android and Linux, where a popover shows only what the app gives it, the actions lay on top of the page's own text.

`.list_class(...)` styles the box around the actions and `.item_class(...)` each action, as `ComboBox` has for its list and options.

```rust
Menu::new("account", open.get())
	.button(Button("Account"))
	.item("Profile", open_profile)
	.item("Sign out", sign_out)
	.list_class("w-48 rounded-lg border border-slate-300 bg-white p-1")
	.item_class("rounded px-3 py-2 focus-visible:bg-sky-100")
```
