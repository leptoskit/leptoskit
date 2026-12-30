# Accessibility

Accessibility in leptoskit is ARIA.

The props are the WAI-ARIA names, the web renderer emits them as real attributes and semantic elements, and every native backend maps the same properties onto its platform: VoiceOver on iOS and macOS, TalkBack on Android, UI Automation on Windows, and AT-SPI through GTK. React Native converged on the same `aria-*` vocabulary, and GTK's accessible API mirrors it almost one to one, so one shared model covers every platform without a web-only escape hatch.

<Callout kind="note" title="Generated apps">

The apps that `leptoskit new` generates pass names, descriptions, roles, states, and live regions on to each platform's screen reader. A platform that has no word for a role or state says the nearest thing it has, or leaves it out: the [platform table](../platforms/readme.md#what-each-platform-doesnt-do-yet) lists the differences.

</Callout>

## The props

Every element carries the same builder methods:

| Builder                                   | Web attribute                    | What it does                                                                                           |
| ----------------------------------------- | -------------------------------- | ------------------------------------------------------------------------------------------------------ |
| `aria_label`                              | `aria-label`                     | The accessible name, announced first. Overrides visible text.                                          |
| `aria_labelled_by(["id"])`                | `aria-labelledby`                | Names the element after other elements, by `id`.                                                       |
| `aria_description`                        | `aria-description`               | A description beyond the name.                                                                         |
| `aria_described_by(["id"])`               | `aria-describedby`               | Describes the element with other elements; the usual home of help text and errors.                     |
| `role(Role::Heading)`                     | `role`                           | Overrides the widget kind's implicit role.                                                             |
| `aria_level(n)`                           | `aria-level`                     | Heading, list, or tree depth, from one.                                                                |
| `aria_hidden(true)`                       | `aria-hidden`                    | Hides the subtree from assistive technology while it stays visible.                                    |
| `aria_checked(Tristate::Mixed)`           | `aria-checked`                   | Check state of a custom checkbox, option, or switch.                                                   |
| `aria_pressed(true)`                      | `aria-pressed`                   | Toggle-button state.                                                                                   |
| `aria_selected` / `aria_expanded`         | same                             | Selection and expansion state.                                                                         |
| `aria_current(Current::Page)`             | `aria-current`                   | Marks the current page, step, or item. It reads as the selected one on iOS, macOS, Android, and Linux. |
| `aria_value_now/min/max`                  | `aria-valuenow` and friends      | Range values for custom range widgets.                                                                 |
| `aria_value_text("50 percent")`           | `aria-valuetext`                 | A human-readable range value.                                                                          |
| `aria_live(Live::Polite)`                 | `aria-live`                      | Makes the element a live region whose text changes are announced.                                      |
| `aria_atomic` / `aria_busy`               | same                             | Whether the whole region is announced; whether it is mid-change.                                       |
| `aria_modal`                              | `aria-modal`                     | A dialog that blocks the rest of the page.                                                             |
| `aria_required` / `aria_invalid`          | same                             | Field requirements and validity.                                                                       |
| `aria_read_only` / `aria_multiline`       | same                             | Field editing traits.                                                                                  |
| `aria_has_popup(HasPopup::Menu)`          | `aria-haspopup`                  | What a control opens.                                                                                  |
| `aria_controls(["id"])`                   | `aria-controls`                  | Links a control to what it controls.                                                                   |
| `aria_pos_in_set(n)` / `aria_set_size(n)` | `aria-posinset` / `aria-setsize` | Position in a set; radios fill these automatically.                                                    |
| `aria_orientation`                        | `aria-orientation`               | A widget's axis.                                                                                       |
| `aria_role_description("slide")`          | `aria-roledescription`           | A human-readable role label.                                                                           |
| `tab_index(0)`                            | `tabindex`                       | Joins or leaves sequential keyboard focus.                                                             |
| `id("name")`                              | `id`                             | A stable identifier, for relationships and the DOM.                                                    |
| `aria_attr("aria-rowindex", "3")`         | verbatim                         | Any other `aria-*` attribute, emitted on the web, ignored natively.                                    |

`accessibility_label` remains as an alias of `aria_label`.

## Roles become semantic elements

The first rule of ARIA is to prefer native HTML, and the web renderer does: structural roles upgrade the element instead of adding a redundant `role` attribute.

```rust,ignore
Text("Profile").role(Role::Heading).aria_level(2) // <h2>Profile</h2>
Heading(2, "Profile") // the same, as a component
View().role(Role::List) // <ul>
View().role(Role::Navigation) // <nav>
View().role(Role::Banner) // <header>
View().role(Role::Main) // <main>
View().role(Role::Separator) // <hr> without children
Divider() // a separator with orientation
```

Every `NativeKind` implies a role — a `Button` is a `button`, a `TextInput` a `textbox`, a `Switch` a `switch` — and an explicit `role` overrides it. A container that declares a control role joins the tab order and activates from Enter and Space, because no native element does it for it:

```rust,ignore
View()
	.role(Role::Button)
	.aria_label("Archive order")
	.on_press(archive)
```

### A page's name and its landmarks

Two things tell someone who doesn't see the page where they are and let them skip what repeats:

- One `Role::Main` around the screen, and `Role::Navigation` around the links that are the same everywhere. Screen readers list them and jump from one to the next. The router's tab bar is a navigation landmark already, and a tab bar in a native app.
- A title for each screen, which [`leptoskit_router::set_title`](10-file-routes.md#the-tabs-title) sets.

Give each screen one level 1 heading as well: in a native app, that is what a screen reader is [led to](10-file-routes.md#say-which-screen-it-is) when someone comes to the screen.

A project from `leptoskit new` has all of these: the main landmark is in `src/routes/_layout.rs`, the titles are in `src/lib.rs`, where you add your own screens, and every screen starts with a heading.

On native platforms, the same declarations map onto VoiceOver traits, TalkBack class names, NSAccessibility roles, UIA control types, and GTK accessible roles. Unmapped roles read as a group with the ARIA name as the role description.

## Naming and validation

Some contracts are checked before any tree commits, like radio groups and pressable labels:

- Text inputs need an accessible name: a label, a labelling reference, or at least a placeholder. A placeholder alone is the documented fallback name on every platform, but it disappears when typing — prefer a real label.
- Ids are unique within a tree, and relationship references point at ids that exist.
- A presentational role (`none`/`presentation`) cannot carry a name.
- `aria_level` starts at one, and passthrough `aria_attr` names must be lowercase `aria-*` attributes without a typed builder.

## Relationships and merging

`aria_labelled_by` and `aria_described_by` reference element ids. On the web the renderer keeps the id references and browsers compute the name live. Native accessibility APIs have no id references, so the renderer resolves them: referenced text is folded into the label before backends see it, and radio options learn their position in the group automatically.

### Labels that focus their field

On a web page, people expect a click on a field's label to put the caret in the field, and a click on "Remember me" to tick its checkbox. That needs no handler and no script. Give the field an `id`, give the `Text` beside it an `id`, and name the field after the text:

```rust
View()
	.class("gap-2")
	.child(Text("Email").id("email-label"))
	.child(
		TextInput()
			.id("email")
			.aria_labelled_by(["email-label"])
			.on_change(set_email),
	)
	.child(
		View()
			.class("flex-row gap-2")
			.child(
				Checkbox(remember)
					.id("remember")
					.aria_labelled_by(["remember-label"])
					.on_toggle(set_remember),
			)
			.child(Text("Remember me").id("remember-label")),
	)
```

The [`Field`](16-accessible-components.md#field) helper and `leptoskit::form` already build this shape, so their labels work the same way.

- **Web:** the text renders as `<label for="email">`, so the browser focuses a text field and toggles a `Checkbox`, `Switch` or `Radio` when its label is clicked. It applies to `TextInput`, `PasswordInput`, `TextArea`, `Checkbox`, `Switch`, `Radio` and `Slider`.
- **Android:** the label's view is marked with `labelFor`, so TalkBack knows which field it names. A tap on the label does not move focus.
- **macOS, iOS, Windows, Linux and the terminal:** nothing changes. Clicking a label is not a convention there, and the field already carries the label's text as its name.

The text becomes a label only when the relationship is unambiguous: the field has an `id`, it is named by exactly one element, that element is a plain `Text` with no `role`, and no other field is named after the same text. A label and its field inside the same `For` or `Show` are matched; a label outside a `For` or `Show` whose field is inside it stays a plain text.

### Move focus once

Some actions should carry the person to the next thing to do. After "Send code", the caret belongs in the code field. After a menu closes, focus belongs back on the button that opened it. After a form fails, a screen reader should land on the error summary. Without that, a keyboard or screen-reader user has to hunt for where the screen changed.

Create a `FocusRequest`, give it to the widget with `focus_on`, and call `request()` from any handler:

```rust
#[component]
fn SignIn() -> Element {
	let to_code = FocusRequest::new();

	View()
		.class("gap-2")
		.child(Button("Send code").on_press(move || {
			send_code();
			to_code.request();
		}))
		.child(TextInput().aria_label("Code").focus_on(to_code))
}
```

Each call to `request()` moves focus once, after the screen next updates. The person can then tab or click away, and later updates leave focus where they put it. That is the difference from `focused(true)`, which pulls focus back after every update and suits a widget that should always hold it, such as a chat prompt.

The handle is `Copy`, so any number of handlers can capture it. Give one handle to one widget; when two requests arrive in the same update, the newest wins. A widget that leaves the screen and comes back does not take focus again until `request()` is called again.

- **Web:** the element is focused with `focus()`. A `Text`, a heading or a container takes focus too: it gets `tabindex="-1"`, so it can be focused from code without joining the Tab order.
- **Terminal:** focus moves to any widget in the focus ring, and `on_focus` hears it as it would from Tab. The terminal's cursor goes along, so a screen reader that follows it reads the widget. It shows only in a text field. Text takes no focus, but the cursor waits on it until the next key.
- **Linux (GTK):** the widget grabs focus if GTK lets it take focus. A screen reader says a text instead.
- **macOS:** text fields and text areas become first responder. Buttons, pressables, switches, checkboxes and sliders take focus only while Keyboard Navigation is turned on in System Settings, which is how macOS treats them everywhere. VoiceOver says a text instead, and containers are left alone.
- **Windows:** buttons, toggles, sliders and text fields take focus. A screen reader says a text instead, and containers are left alone.
- **iOS:** a text field or text area takes the keyboard. Any other widget takes the VoiceOver cursor. While a hardware keyboard is connected, a pressable takes its keys as well, and shows a ring.
- **Android:** a text field takes input focus. Other widgets take focus when the device is driven by a keyboard or remote, and take the TalkBack cursor either way. The on-screen keyboard is not raised for you.

`on_focus` hears of a move your app asked for too, once the update that moved it is applied. The exception is a Rust app that hosts `leptoskit_appkit`, `leptoskit_uikit` or `leptoskit_android` itself.

### Keyboard shortcuts for the whole app

`on_key` hears keys pressed inside an element, which suits a field or a list. A shortcut such as ⌘K to search should work wherever focus is, even when nothing has focus, so it belongs to the app. Call `use_shortcut` in a component:

```rust
#[component]
fn Notes() -> Element {
	let search = FocusRequest::new();
	let drawer = RwSignal::new(false);

	use_shortcut(Shortcut::primary("k"), move || search.request());
	use_shortcut(Shortcut::key("w").unless_typing(), move || {
		drawer.update(|open| *open = !*open)
	});
	use_shortcut(Shortcut::key("w").shift().unless_typing(), move || {
		drawer.set(false)
	});

	TextInput().aria_label("Search").focus_on(search)
}
```

`Shortcut::primary` holds the platform's command key: ⌘ on Apple devices and Ctrl everywhere else, the same rule as `KeyPress::is_primary`. Add `.shift()` or `.alt()` for more modifiers. A letter matches in either case, so `Shortcut::key("w").shift()` is Shift+W. `unless_typing()` leaves the key alone while the person types in a text field, so a plain letter stays a letter there.

A shortcut lasts as long as the component that made it, and the latest `run` replaces the last one when the screen builds again. When two shortcuts match the same key, the one made last runs, so a screen's own shortcut wins over the app's. A key an element's `on_key` handles never reaches a shortcut, so a dialog that takes Enter or Escape keeps it. While a `Modal` is open, no shortcut runs. A shortcut that runs takes the key from the browser, so ⌘K does not also open the browser's search.

- **Web:** shortcuts listen on the window.
- **macOS, Windows, Linux and the terminal:** shortcuts listen on the app's windows. On macOS a shortcut comes before the same key in the menu bar. A terminal is never told about ⌘, so `Shortcut::primary` means Ctrl there, also on a Mac.
- **iOS and Android:** shortcuts listen to a connected keyboard. The on-screen keyboard only types.

A plain container with a `role` or an `aria_label` becomes one accessibility element, merging its content the way React Native's `accessible` does — VoiceOver and TalkBack read the card below as a single item:

```rust,ignore
View().aria_label("Order card").child(Text("Order #42"))
```

## Live regions

Live regions announce their changing text: politely once the reader is idle, assertively by interrupting.

```rust,ignore
Status("3 items in your cart") // role=status: polite, atomic
Alert("Connection lost") // role=alert: assertive
```

A `Status` speaks when its text changes, and not when it first appears, so a screen doesn't read out its status line as it opens. To announce something new, keep the region on the screen and change its text. An `Alert` also speaks as soon as it appears.

The web emits the attributes and the browser announces changes. Android uses its native live region. iOS, macOS, Windows, and Linux announce when the resolved region text changes, at high priority for assertive regions. Linux needs GTK 4.14 or newer for this; on an older GTK, a screen reader still reads the region's text when it gets there.

### Say something no element shows

Some changes have no text on the screen: a swiped-away row, a copied link, a timer about to run out. Have a screen reader say it with the [`accessibility` plugin](../platforms/plugins.md#use-a-plugin):

```rust,ignore
use leptoskit_plugin_accessibility::Urgency;
use leptoskit_plugin_accessibility::guest::Accessibility;

let accessibility = Accessibility::new()?;
accessibility.announce("Link copied", Urgency::Polite).await?;
```

`Polite` waits until the screen reader has finished its sentence. `Assertive` interrupts it, so keep that for what can't wait. In a browser build, call `leptoskit_plugin_accessibility::web::announce` instead. Both succeed when no screen reader is running, so there is no need to check first.

Prefer a live region for anything that is also on the screen. It reaches people who read, people who listen, and people who come back a minute later.

### Words only screen readers get

What the eye takes from a picture, a colour or a place on the screen, a screen reader needs in words. The class `sr-only` keeps an element out of sight and out of the layout, and leaves it to screen readers, on every platform:

```rust,ignore
Row()
	.child(Text("1,204").class("text-red-600"))
	.child(Text("over the limit").class("sr-only"))
```

`not-sr-only` shows it again, as in `sr-only md:not-sr-only` for a word that a phone has no room for. Use `hidden` for what nobody should get, and `aria_label` when a control only needs a name.

## What the person chose

People tell their device once that they want less motion, bolder text, or more contrast. LeptosKit follows two of these choices by itself: animations written as classes stop for people who ask for [less motion](32-motion.md), and text grows with the [text size](#larger-text) they chose. For your own code, the same plugin reads them. Start `watch` once, beside the state your app creates when it starts, and read the signal wherever you need it:

```rust,ignore
let settings = RwSignal::new(leptoskit_plugin_accessibility::Settings::default());

if let Ok(accessibility) = Accessibility::new() {
	leptoskit::guest::spawn(async move {
		let _ = accessibility.watch(|current| settings.set(*current)).await;
	});
}
```

| Field                 | What the person asked for                    | What an app can do                                            |
| --------------------- | -------------------------------------------- | ------------------------------------------------------------- |
| `reduce_motion`       | Less movement                                | Don't start videos and carousels by themselves                |
| `increase_contrast`   | Text that stands out more from what's behind | Use darker borders and no pale grey text                      |
| `reduce_transparency` | Solid backgrounds                            | Drop blurs and see-through bars                               |
| `bold_text`           | Heavier text                                 | Use a heavier weight in canvases and images you draw yourself |
| `text_scale`          | Larger text; `1.0` is the usual size         | Put columns under each other instead of side by side          |
| `screen_reader`       | A screen reader is running                   | Keep messages up until they are dismissed                     |

Every field is `None` where the platform doesn't tell apps, so compare with `Some(true)`. Browsers never say that a screen reader is running. The plugin's [readme](https://docs.rs/leptoskit_plugin_accessibility) lists which platform tells what.

`watch` calls back with the settings at once and again after every change, until you drop it. Don't start it in a screen: a spawned `watch` goes on after the person leaves the screen, and only one can run at a time, so coming back would start a second one that ends with `Busy`. Linux, Windows, and terminal apps report the settings once, because the plugin can't wait for changes there yet.

## Images

`Image` is decorative until named: the web renders `alt=""` and native backends leave it out of the accessibility tree. Name informative images with `aria_label`, and hide purely decorative subtrees with `aria_hidden(true)`.

## Larger text

People choose a larger text size for their whole device, and native apps follow it. Every font size and fixed line height grows, and the screen is laid out again. You write the sizes you would have written anyway.

| Platform  | The setting                                                                                 |
| --------- | ------------------------------------------------------------------------------------------- |
| iOS       | Text Size, and Larger Text under Accessibility. A change shows at once.                     |
| Android   | Font size. Android starts the screen again when it changes.                                 |
| Windows   | Text size under Accessibility. A change shows at once.                                      |
| Linux     | Large Text and the text scaling factor in GNOME, and the font DPI elsewhere, shown at once. |
| macOS     | It has no such setting for apps.                                                            |
| Web       | The font size in the browser's settings, and its zoom. Both show at once.                   |
| Terminal  | The terminal's own font size.                                                               |
| HarmonyOS | Not followed yet.                                                                           |

Body text, up to 17 units, grows by the whole factor. A larger title grows by as many units as body text does, so it doesn't fill the screen. A generated Android app uses Android's own curve, which does much the same.

Bold Text on iOS and Android makes every label heavier and a little wider, and layout makes room for it.

Leave room for it. At the largest sizes text is two or three times as tall:

- Give a box that holds text a smallest height, not a fixed one: `min-h-10` rather than `h-10`.
- Let a row of labels wrap with `flex-wrap`, and let long text use several lines.
- Put a screen that fills the window in a `ScrollView`.

`WidgetTester::set_text_scale(2.0)` lays a screen out as someone with twice the usual size sees it. If you wrote the native program around a `NativeSurface` or a `WasmHost` yourself, pass the setting on with `set_text_scale`: `leptoskit_gtk::text_scale`, `WindowsWindow::text_scale` and `AndroidBackend::text_scale` read it. `UIKitHost` does this by itself.

## Testing

- `Finder::aria_role(Role::Button, "Continue")` finds elements by effective role and accessible name, like Testing Library's `getByRole` — the role a widget kind implies counts.
- `WidgetTester::semantics()` prints the semantics tree a screen reader would expose — roles, names, states, values, live politeness — for assertions and snapshots, like Flutter's semantics tree dump.
- Server-rendered HTML tests assert the real attributes; the browser suite exercises keyboard activation; the AppKit suite asserts NSAccessibility state; and the native testing harness drives real devices through their accessibility drivers.

## Limits and what comes next

Widget behaviors — disclosure, toggle buttons, tabs, field wiring, dialogs — now ship as headless components in `leptoskit_aria`; see the [accessible components guide](16-accessible-components.md). Focus scopes, traps, and restoration — the prerequisite for containing dialog focus — are still pending, as are custom accessibility actions (React Native's `accessibilityActions`, Flutter's `customSemanticsActions`). Keyboard shortcuts don't reach macOS, iOS and Android apps yet either.
