# Links, dialogs, and menus

Some things leave the screen the person is on, and some sit above it. A link opens another site or saves a file without losing their place; a dialog or a menu takes the focus while it's open and gives it back when it closes.

## Link to another site or a file

A link to your admin, your status page or an exported file leaves the screen the person is on. Two things usually go wrong: the link replaces the page they were working in, or a "download" opens the file in the tab instead of saving it. A `Pressable` with an `href` handles both.

```rust
use leptoskit::prelude::*;

let links = View()
	.class("gap-3")
	.child(
		Pressable("Open the admin")
			.href("https://admin.example.com/")
			.target(LinkTarget::NewTab)
			.child(Text("Open the admin ↗")),
	)
	.child(
		Pressable("Export this person")
			.href("/people/7/export")
			.download("person-7.json")
			.child(Text("Export")),
	);
```

- `.target(LinkTarget::NewTab)` opens the link in a new tab and leaves the page as it is.
- `.download("person-7.json")` saves what the link points at as a file with that name, instead of opening it. The name is one file name, not a path: a name with a `/` or a `\` in it is ignored, and the link opens as usual.

A link with an `.on_press` handler is yours: the handler runs and nothing is opened, so a link inside the app can change the route without loading a page. Leave the handler off a link that should simply go somewhere.

How each platform treats them:

- **Browser:** a link is an `<a href>`. A new-tab link is `target="_blank" rel="noopener noreferrer"`, so the page it opens can't reach back into yours and isn't told where the person came from, and screen readers add "Opens in a new tab" after the link's name. A download link is `<a href download="…">`. Browsers only use your file name for a file from your own site; for another site they use the name that server sends, so keep sending `Content-Disposition: attachment` from your server too.
- **macOS, Windows and Linux (GTK), and the terminal:** with the `links` feature on, pressing a link to another site, a `mailto:` address or a `tel:` or `sms:` number opens it in the person's browser, mail or phone app. `target` changes nothing, since the link always opens outside your app. A download link opens the same way, and the browser saves the file.
- **iOS and Android:** the same, in the generated apps, once `links` is on and `linking` is in `native.plugins`. Without the plugin a press does nothing.
- A link to a place inside your app (`/notes/42`) is never opened for you on a native platform. Use a [route link](../10-file-routes.md), which navigates.

Turn the feature on in `Cargo.toml`, and for a phone app add the plugin to `leptoskit.toml`:

```toml
# Cargo.toml
leptoskit = { version = "0.5.2", features = ["links"] }
leptoskit_plugin_linking = "0.5.2"
```

```toml
# leptoskit.toml
[native]
plugins = ["linking"]
```

A file behind a sign-in can't be fetched by the person's browser from a native app, because the browser doesn't have your app's session. There, fetch it with the [HTTP plugin](../../platforms/plugin-inventory.md) from an `.on_press` handler, then hand the bytes to the dialog plugin's `save_file` on a desktop or to the share sheet on a phone.

## Show a dialog or a menu above the screen

A confirmation, a "new item" form and an account menu all sit above the rest of the screen. They close on Escape or a press outside, focus goes into them when they open, and it goes back where it was when they close. A `View` styled with `absolute` gives you none of that, and whatever comes later in the tree is drawn over it.

Use `Modal` for something the person must answer before going on, and `Popover` for something that hangs from a control and leaves the rest of the screen usable.

```rust
View()
	.class("gap-3 p-4")
	.child(
		Button("Delete note")
			.id("delete")
			.on_press(move || set_confirming(true)),
	)
	.child(
		Modal(confirming)
			.aria_label("Delete the note?")
			.initial_focus("keep")
			.on_dismiss(move || set_confirming(false))
			.child(
				View()
					.class("w-80 gap-3 rounded-xl bg-white p-4")
					.child(Text("Delete the note? This cannot be undone."))
					.child(Button("Delete").on_press(delete))
					.child(
						Button("Keep it")
							.id("keep")
							.on_press(move || set_confirming(false)),
					),
			),
	)
```

Both stay in the tree while closed and show nothing. Your state says whether one is open. A dismissal is a request: `.on_dismiss` runs when the person presses Escape or presses outside, and the overlay closes when you render it with `open` false. Leave the state alone to refuse, for example while a form inside is saving. Without an `.on_dismiss` handler, only something inside the overlay can close it.

A `Modal` covers the whole screen, and what it holds sits in the middle. The `Modal` itself is the backdrop: give it a class such as `bg-black/50` to dim the screen, and style the panel inside it. `initial_focus` names the element that takes focus when it opens, by `id`. Without one, the first control inside does, so in a confirmation name the safe choice. Give a `Modal` an accessible name with `.aria_label(...)` or `.aria_labelled_by([...])`; it has the `dialog` role already.

A `Popover` names the element it hangs from by `id`, and `placement` picks the side:

```rust
View()
	.class("items-end p-4")
	.child(
		Button("Account")
			.id("me")
			.on_press(move || set_menu_open(!menu_open)),
	)
	.child(
		Popover("me", menu_open)
			.placement(Placement::BelowEnd)
			.on_dismiss(move || set_menu_open(false))
			.child(
				View()
					.class("w-48 rounded-lg bg-white p-2")
					.child(Button("Profile").on_press(open_profile))
					.child(Button("Sign out").on_press(sign_out)),
			),
	)
```

The placements are `BelowStart` (the default), `Below`, `BelowEnd`, `AboveStart`, `Above` and `AboveEnd`. Start and end follow the reading direction. A popover with no room on its side opens on the other side, and one that would leave the screen is moved back inside it. A press on the anchor of an open popover is left to the anchor's own handler, so a button that toggles its menu closes it once. A popover is as large as what it holds, and it has no role of its own: give its content the role that fits, such as `menu`. Give it a background too, because on Android and Linux the page shows through one without.

A list of suggestions opens under a field that goes on being typed in. Name the field with `initial_focus`: a popover whose `initial_focus` is outside it leaves focus there.

For a confirmation with a title and a description, or a menu of actions with arrow keys, [`Dialog` and `Menu`](../16-accessible-components.md#dialog) build on these and do the wiring for you.

What each platform does:

- **Web.** A `Modal` is a `<dialog>` opened with `showModal()`. The browser puts it above the page, makes the page behind it inert, keeps Tab inside it, and gives focus back when it closes. A server writes a modal that starts open as `<dialog open>`, so it is on screen before any script runs. A `Popover` is an element with `popover="auto"`, placed from its anchor's rectangle and kept beside it while the page scrolls. A popover that starts open appears once the page hydrates.
- **Terminal.** Overlays are drawn last, over everything. Tab stays inside an open modal, Escape asks the overlay on top to close, a click on a modal's backdrop or outside a popover asks too, and closing gives focus back. Tab moves between the controls in a popover, and asks it to close when it would carry focus out.
- **macOS.** A `Modal` is a sheet on the app's window, which dims the window, keeps clicks and the keyboard to itself, and gives focus back when it closes. The sheet is as large as what the modal holds, and the modal's own background is not drawn, because the sheet does the dimming. Escape asks to close; a press outside does not, since a sheet has no outside to press. A `Popover` is an `NSPopover` with an arrow pointing at its anchor. Escape and a press outside ask to close. `placement` picks above or below, and the popover is always centred on its anchor. `initial_focus` works for fields; macOS gives buttons keyboard focus only while Keyboard Navigation is on in System Settings. When a popover closes, focus goes back to where it was, or to the anchor when nothing had it.
- **iOS.** A `Modal` is a form sheet: on an iPad a card as large as what the modal holds, and on an iPhone a sheet across the width of the screen with what the modal holds centred at its top. The modal's own background is not drawn, because the sheet dims the screen behind it. A swipe down on the sheet asks to close, as do the Escape key on a hardware keyboard and the VoiceOver escape gesture. A `Popover` is a system popover with an arrow pointing at its anchor, on an iPhone as well as an iPad. A press outside asks to close. `placement` picks above or below, and the popover is always centred on its anchor. It opens on the other side when only that one has room, as above a field that the on-screen keyboard has come up to. `initial_focus` raises the keyboard for a field and moves the VoiceOver cursor for anything else. With a hardware keyboard connected, focus goes back to where it was when the overlay closes, or to the anchor if that is a `Pressable`; a `Button` cannot hold it.
- **Android.** A `Modal` is a dialog in a window of its own, as large as what the modal holds and centred on the screen. The modal's own background is not drawn, because the dialog dims the screen behind it. The Back gesture, Escape on a hardware keyboard and a touch outside the dialog ask to close. A `Popover` is a popup window placed where `placement` says, beside its anchor, and it takes touches and focus while it is open. A touch outside it asks to close and goes no further. When `initial_focus` names a field outside it, the popover takes neither, the touch also reaches what is under it, and the Back gesture asks to close. Otherwise the Back gesture closes a popover at once and then tells your app: a popover your app keeps open comes back with the next change to the screen. `initial_focus` moves focus, and the TalkBack cursor with it, to the named element.
- **Linux.** A `Modal` is a modal window above your app's window, with no title bar, as large as what the modal holds. The window manager places it, usually centred on your window, and keeps presses and keys away from the window behind. The modal's own background is not drawn, and GTK does not dim the window behind. Escape asks to close, and so does the window manager's own close. A `Popover` is a GTK popover placed where `placement` says, beside its anchor, with none of the theme's own border or arrow. Escape and a press outside ask to close, and the press still reaches what was pressed. A press on the anchor does not ask: the control that opened the popover decides. Focus moves to `initial_focus`, or else to the first control inside, and goes back to where it was when a popover closes.
- **Windows.** A `Modal` is a popup window owned by your app's window, with no title bar, as large as what the modal holds and placed where the modal centres it. The window behind takes no presses or keys until it closes, and Windows does not dim it. The modal's own background shows only where what it holds leaves a gap, such as round corners. Escape and Alt+F4 ask to close, and Tab stays inside. A `Popover` is a popup window placed where `placement` says, beside its anchor. Escape asks to close, and so does anything that takes the keyboard away from it: a press elsewhere in your window, or a switch to another app. A press on the anchor does not ask, so the control that opened the popover decides. The same presses ask when `initial_focus` leaves the keyboard in a field outside. Focus moves to `initial_focus`, or else to the first control inside, and goes back to where it was when the overlay closes.
- **Watch surfaces** refuse a tree that holds a `Modal` or a `Popover`.
