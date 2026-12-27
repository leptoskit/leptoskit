# Use controls and scrolling

Set text input values and accessible names with the shared builders; see the [accessibility guide](../15-accessibility.md) for the full ARIA vocabulary:

```rust
let form = View()
	.class("gap-3 p-4")
	.child(
		TextInput()
			.value("Ada")
			.placeholder("Your name")
			.aria_label("Name")
			.class("border border-slate-300 rounded-md p-2"),
	)
	.child(Button("Save").enabled(true).on_press(|| println!("save")));
```

Register text changes with `.on_change(handler)`. The handler receives the proposed `&str`. `PasswordInput()` has the same single-line API with masked display.

## Help password managers fill a form

A password manager can only fill or save a password when it knows which field holds the account name and which holds the password. Say so with `autocomplete`, using the same words as HTML: `username` or `email` for the account, `current-password` to sign in, and `new-password` when the person picks a password, so the manager can suggest a strong one and save it.

```rust
View()
	.class("gap-3")
	.child(
		TextInput()
			.value(email)
			.autocomplete("username")
			.aria_label("Email")
			.on_change(set_email),
	)
	.child(
		PasswordInput()
			.value(password)
			.autocomplete("current-password")
			.aria_label("Password")
			.on_change(set_password),
	)
```

The web gets an `<input type="password" autocomplete="current-password">`. macOS and iOS set the field's content type, Android its autofill hint, and HarmonyOS its input type, which each system's password manager reads. Windows and Linux mask the field, but have no hint to pass on. Everywhere, a `PasswordInput` turns off autocorrection and suggestions.

## Typed text-input hints

A text field can ask its platform for the keyboard, capitalization, correction, and return key that fit what it holds, instead of hand-written JavaScript:

```rust
View()
    .class("gap-3")
    .child(
        TextInput()
            .keyboard(Keyboard::Email)
            .capitalize(Capitalize::None)
            .autocorrect(false)
            .max_length(64)
            .submit_label(SubmitLabel::Send)
            .aria_label("Email"),
    )
    .child(
        TextInput()
            .keyboard(Keyboard::Number)
            .read_only(true)
            .aria_label("Account number"),
    )
```

`Keyboard` offers `Text`, `Email`, `Number`, `Decimal`, `Phone`, `Url`, and `Search`. `Capitalize` offers `None`, `Words`, `Sentences`, and `Characters`. `SubmitLabel` offers `Done`, `Go`, `Next`, `Search`, and `Send`. `read_only` refuses edits but keeps the field selectable and copyable, and is announced as `aria-readonly`.

A `NumberInput` without a `keyboard` gets digits, a decimal separator, and a minus sign on phones, as `<input type="number">` does. Ask for `Number` when it only takes whole numbers from zero.

What each platform honours:

- The web gets a matching `type` (`email`, `tel`, `url`, `search`), or an `inputmode` (`numeric`, `decimal`) where HTML has no type, plus `readonly`, `maxlength`, `autocapitalize`, `autocorrect`, `spellcheck`, and `enterkeyhint`.
- iOS sets `keyboardType`, `autocapitalizationType`, `autocorrectionType`, `spellCheckingType`, and `returnKeyType`; a read-only field refuses edits through its delegate.
- Android sets `inputType` variations and flags, `imeOptions`, `InputFilter.LengthFilter`, and clears the key listener for a read-only field.
- GTK sets `input_purpose`, `set_editable`, `set_max_length`, and `InputHints` (capitalization and `NO_SPELLCHECK`).
- macOS keeps the field editable or not, truncates in the delegate on `max_length`, and turns the field editor's correction and spell checking off when `autocorrect` is false.
- Windows sends `EM_SETREADONLY` and `EM_LIMITTEXT`. Other hints are no-ops there.

Text the application sets is never rewritten by capitalization or correction; they shape what the person types.

### Whose text is it

A field with a `value` shows that value. After each change it goes back to the value you render next, so an edit you refuse disappears. This is what the examples above do.

A field without a `value` belongs to the person typing in it. It keeps what they type while the rest of the screen redraws, and `.on_change` still tells you about each edit. Leave the value out when you only need the text once, such as when a form is sent:

```rust
TextInput()
	.aria_label("Search")
	.on_change(move |next| query.set(next.to_owned()))
```

To empty such a field, give it a `value("")` for one render. Taking a value away empties the field too.

This works the same way in `TextInput`, `PasswordInput`, `TextArea`, and `NumberInput`, on every platform.

## Ask for a date or a time

`Keyboard::Date`, `Keyboard::Time`, and `Keyboard::DateTime` make a `TextInput` a date or time field. Its value is the ISO 8601 text a browser's own picker produces, on every platform:

| Keyboard   | Value              | Example            | Web element                     |
| ---------- | ------------------ | ------------------ | ------------------------------- |
| `Date`     | `YYYY-MM-DD`       | `2026-12-24`       | `<input type="date">`           |
| `Time`     | `HH:MM`, 24-hour   | `18:30`            | `<input type="time">`           |
| `DateTime` | `YYYY-MM-DDTHH:MM` | `2026-12-24T18:30` | `<input type="datetime-local">` |

`min` and `max` bound it, in the same format, and `Keyboard::check` checks a value against the format, the calendar, and the bounds:

```rust
let send_at = RwSignal::new(String::new());
let earliest = "2026-12-02T09:00";

TextInput()
	.keyboard(Keyboard::DateTime)
	.min(earliest)
	.value(send_at.get())
	.aria_label("Send at")
	.on_change(move |next| send_at.set(next.to_owned()))
```

Before you save, check the value the same way the field does:

```rust
match Keyboard::DateTime.check(&send_at.get(), Some(earliest), None) {
	Ok(()) => {}
	Err(DateTimeError::Empty) => { /* not set yet */ }
	Err(DateTimeError::Malformed) => { /* "Write it as 2026-12-24T18:30" */
	}
	Err(DateTimeError::BeforeMin | DateTimeError::AfterMax) => {
		/* out of range */
	}
}
```

A field without a placeholder takes its format as one, such as `YYYY-MM-DDTHH:MM`; a `placeholder` of your own replaces it. A bound in another shape, or on any other keyboard, is ignored, as a browser ignores it, and bounds never wrap past midnight.

**There is no time zone in the value.** A `DateTime` is the time on the wall. Pick the zone separately, for example with a [`ComboBox`](../16-accessible-components.md#combobox) over IANA names such as `Europe/London`, and turn the two into an instant where your time-zone data lives, usually on the server (for example with [`jiff`](https://docs.rs/jiff)). leptoskit adds no time-zone database to your Wasm.

What each platform shows:

- The web shows the browser's own picker, with `min` and `max`. The picker keeps a person inside the bounds, but a browser still reports a typed value outside them, and reports an empty value while a person has filled in only part of the picker. Check the value with `Keyboard::check` anyway.
- Every other platform has no picker yet, and shows a text field with the format as its placeholder. iOS offers its numbers-and-punctuation keyboard. The terminal takes only digits and the format's separators (`-`, `:`, `T`), up to the format's length. Android, macOS, Windows, and Linux take any text. None of them enforce `min` or `max`.

## Take several lines of text

A `TextInput` holds one line: Enter submits it, and long text scrolls sideways. For a note, a comment, or a message, use `TextArea`. Enter adds a line, long lines wrap, and the field scrolls its own content once the text is taller than the field.

```rust
View()
	.class("gap-3 p-4")
	.child(
		TextArea()
			.value(draft)
			.placeholder("Write a note")
			.aria_label("Note")
			.max_length(2000)
			.class("w-full h-32")
			.on_change(set_draft),
	)
	.child(Button("Save").on_press(save))
```

It is controlled the same way as `TextInput`: `.on_change` receives the proposed text, lines separated by `\n` on every platform, and the field shows the `value` you render next. `placeholder`, `read_only`, `max_length`, `capitalize`, `autocorrect`, and `autocomplete` work as they do on a `TextInput`. Because Enter adds a line, a `TextArea` never raises a `Submit` event; give the form a button, or handle a key chord with `.on_key` where the platform delivers key presses.

Give it a height, such as `h-32`. Without one it is as tall as its text, so it starts one line tall and grows as lines are added.

What each platform draws:

- The web renders a `<textarea>`.
- macOS draws an `NSTextView` inside an `NSScrollView`, and iOS a `UITextView`. Neither has a placeholder of its own, so leptoskit draws one over the empty text. On macOS, focus is reported when the person starts editing, not when they click into the field.
- Android draws a multi-line `EditText` whose text starts at the top.
- Linux draws a `gtk::TextView` inside a `gtk::ScrolledWindow`. GTK's text view has no placeholder, so none is shown; name the field with a label.
- Windows draws a multi-line `EDIT` control with a vertical scroll bar. It shows no placeholder either, and honours only `read_only` and `max_length` of the hints.
- The terminal draws a wrapping editor: Up and Down move between lines, Home and End move within one, and the view follows the caret.
- HarmonyOS and the watch surfaces don't draw `TextArea`: HarmonyOS stops with an error and a watch surface refuses the tree.

`keyboard` picks the on-screen keyboard on iOS and Android only, and `submit_label` is ignored, since the return key adds a line. A single-line field can't claim to be multi-line: `aria_multiline(true)` on a `TextInput` or `PasswordInput` fails validation and points you here.

Use typed handlers for boolean and numeric controls. Keep the accepted value in your application state, then rebuild the screen after a change:

```rust
use leptoskit::components::helpers::Card;
use leptoskit::components::helpers::ListTile;
use leptoskit::prelude::*;

#[component]
pub fn Preferences(
	checked: bool,
	update: impl Fn(bool) + Send + Sync + 'static,
) -> Element {
	Card()
		.class("gap-4")
		.child(Text("Preferences").class("text-xl font-semibold"))
		.child(ListTile(
			None,
			Text("Notifications"),
			Some(Switch(checked).aria_label("Notifications").on_toggle(update)),
		))
}
```

`on_toggle` receives a proposed boolean. `on_value_change` receives a proposed slider value. Both renderers restore the committed value if the application rejects the proposal. Related radios share a validated `RadioGroup` and application-owned selection.

`on_focus` runs when focus comes to a control and `on_blur` when it leaves, whether the person moves it or your app does. A container hears of the controls inside it. Check what was typed in a field with `on_blur`, once the person is done with it, rather than after each letter.

Use `Pressable("Accessible name")` for custom decorative button content. Register its action with `on_press`, then add text, images, and layout containers as children. Nested controls, scrolling descendants, and descendant event handlers are invalid. `Pressable` currently provides activation rather than React Native's full press lifecycle.

Use `ScrollView()` for a scroll container. `View().class("overflow-scroll")` also becomes a native scroll widget during resolution. Scroll views scroll on both axes. To react to scrolling, register a handler with `.on(NativeEventSlot::Scroll, handler)`: the web, the generated macOS, iOS, Android, Windows, and Linux apps, and every native backend crate report scroll offsets (HarmonyOS does not yet).

## Scroll an element into view

Some actions change something the person can't see. A form fails and the error summary is above the fold. A code arrives and the button that uses it is below the keyboard. A row in a long list is the one the screen is talking about. The screen knows which element it means, but not where layout put it, so a numeric `scroll_offset` is the wrong tool.

Create a `Reveal`, give it to the element with `reveal_on`, and call `request()` from any handler:

```rust
#[component]
fn Settings() -> Element {
	let to_notice = Reveal::new();

	ScrollView()
		.class("h-full")
		.child(Text("Saved.").reveal_on(to_notice, ScrollAlign::Nearest))
		.child(SettingsForm::builder().build())
		.child(Button("Save").on_press(move || {
			save();
			to_notice.request();
		}))
}
```

Each call to `request()` scrolls once, after the screen next updates. The person can then scroll anywhere, and later updates leave the view where they put it. The handle is `Copy`, so any number of handlers can capture it. Give one handle to one element.

`ScrollAlign` says where the element ends up along the direction the view scrolls. `Nearest` scrolls the least distance that shows it and does nothing when it is already in view. `Start`, `Center` and `End` place it deliberately. Across the view, the least movement is always used.

To carry the person there as well, pair it with a [focus request](../15-accessibility.md#move-focus-once) on the same element.

- **Web:** the browser's `scrollIntoView` scrolls every scrolling ancestor that needs to move, including the page. The scroll is smooth unless the person asked their system to reduce motion, and then it jumps.
- **macOS, iOS and Android apps:** the nearest `ScrollView` around the element scrolls, with the platform's own scroll animation.
- **Linux (GTK), Windows, the terminal, and the AppKit backend crate:** the nearest `ScrollView` scrolls, and the content arrives at once, without an animation.
- **HarmonyOS:** nothing scrolls yet.

In the apps only the nearest `ScrollView` moves. An element in a scroll view that is itself scrolled out of sight in an outer one stays out of sight, where the web would scroll both. An element outside any `ScrollView` has nothing to scroll, so the request does nothing.

Use `ListView()` or `GridView(columns)` for eager collections that fill the remainder of a bounded column. Every item is built and laid out. For long lists, `VirtualList` builds only the items on screen; see [virtualized lists](../17-virtualized-lists.md).

Add `overflow-hidden` when children must clip to a rounded container on both renderers:

```rust
let photo = View().class("size-24 rounded-lg overflow-hidden").child(
	Image("avatar.jpg")
		.class("size-24")
		.aria_label("Ada's avatar"),
);
```

Native platforms load images from local files only: a path or a `file://` URL, plus `resource://` names with the iOS backend and `android.resource://` URIs on Android. In the browser, the source is a URL. Give each platform a source it can load.

For supported utility families and their limits, use the [CSS coverage reference](../../reference/css-coverage.md). For a complete shared-screen example, see [code reuse across platforms](../../platforms/code-reuse.md).
