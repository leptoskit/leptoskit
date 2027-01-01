# Accessible components

The [accessibility guide](15-accessibility.md) covers the declarative model: every element carries WAI-ARIA roles, states, relationships, and live regions, and every backend maps them onto its platform.

What that model leaves to each app is the widget behavior — the expanded state of a disclosure, the selection of a tab list, the label, help, and error wiring of a field. `leptoskit_aria` is that layer, in the spirit of react-aria and [leptos_aria](https://github.com/ifiokjr/leptos_aria): the component owns the semantics, the app owns the styling through the same Tailwind classes every leptoskit component takes.

```toml
[dependencies]
leptoskit_aria = "0.5.2"
```

Or enable `leptoskit`'s `aria` feature and import `leptoskit::aria::*`.

## The contract

Components are plain functions, or small values like `Field`, `Tabs`, `Dialog`, and `Menu`, built from current state plus callbacks. A screen owns its state — signals, atomics, or otherwise — and rebuilds the tree when it changes; each component renders the state it is given. The parts of one widget are separate elements, so layout stays the app's choice, and compound parts share a caller-chosen id prefix: the button and panel of a disclosure both derive their ids from the same `"faq"` prefix.

The renderer's validation enforces the wiring these components declare. A field whose input is labelled by an id no element carries, or a dialog without its title, is a tree that fails to commit. Wrong accessibility is a visible error, not a screen-reader-only surprise.

```rust,ignore
use leptoskit::component;
use leptoskit_aria::DisclosureButton;
use leptoskit_aria::DisclosurePanel;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;

#[component]
fn Faq(open: bool, toggle: impl Fn(bool) + Send + Sync + 'static) -> leptoskit_native::Element {
	View()
		.child(DisclosureButton(
			"faq",
			"Frequently asked questions",
			open,
			toggle,
		))
		.child(DisclosurePanel("faq", open).child(Text("Only visible once expanded")))
}
```

## The components

| Component                              | Contract                                                                    |
| -------------------------------------- | --------------------------------------------------------------------------- |
| `DisclosureButton` / `DisclosurePanel` | Expand and collapse a region, wired by `aria-expanded` and `aria-controls`. |
| `ToggleButton`                         | A pressed-state button, including the mixed state.                          |
| `Tabs`                                 | Tabs with selection, arrow keys, set position, and panel relationships.     |
| `RadioGroup`                           | A choice of one among cards or rows, as one Tab stop with arrow keys.       |
| `Field`                                | Label, help text, and error wiring for any input element.                   |
| `Dialog`                               | A dialog named by its title and described by its description.               |
| `Menu`                                 | A button that opens a list of actions, with arrow keys and focus return.    |
| `ComboBox`                             | A text field with a list of options to pick from, filtered as you type.     |

### Disclosure

The button names the action, carries `aria-expanded`, and references its panel with `aria-controls`; the panel is a region labelled by the button that stays mounted while collapsed, so the relationship always resolves and collapsed content is unreachable rather than absent. Pressing the button calls `on_toggle` with the proposed state; keeping it is the caller's, like every controlled control in leptoskit.

### ToggleButton

`aria-pressed` on a plain button, with the WAI-ARIA mixed-state convention: pressing an unpressed or mixed button proposes `true`, pressing a pressed one proposes `false`. For a two-state control that also works with switch announcements, `Switch` remains the native primitive.

### Tabs

A row of tabs should be one stop for the Tab key. Otherwise a keyboard user presses Tab once per tab to get past the row, on every page that has one. The convention is that Tab lands on the selected tab, and the arrow keys move between tabs.

One `Tabs` describes a tab set (its id prefix, how many tabs it has, and which one is selected) and builds every part:

```rust
#[component]
fn Settings() -> Element {
	let selected = remember(|| 0_usize);
	let tabs = Tabs::new("settings", 2, selected.get());

	View()
		.class("gap-4")
		.child(
			tabs.list(move |index| selected.set(index))
				.class("flex-row gap-2")
				.child(tabs.tab(0, "General"))
				.child(tabs.tab(1, "Notifications")),
		)
		.child(tabs.panel(0).child(Text("General settings")))
		.child(tabs.panel(1).child(Text("Notification choices")))
}
```

`tabs.list(on_select)` is the `tablist` container, `tabs.tab(index, label)` is each tab, and `tabs.panel(index)` is the panel it selects. `on_select` receives a tab's index when the tab is pressed or reached with a key. Because every part comes from the same value, exactly one tab is selected, every tab reports the same set size, and each tab's `aria-controls` names its own panel; an index outside the set panics. Panels stay mounted with the inactive ones collapsed, so switching keeps panel state.

Left and Right move to the previous and next tab and wrap at the ends. Home and End go to the first and last. Moving selects the tab and takes focus with it. Enter and Space activate the focused tab. For tabs stacked in a column, call `.orientation(Orientation::Vertical)` on the `Tabs`; Up and Down move instead, and the list reports `aria-orientation`.

- **Web and terminal:** as described. Only the selected tab is in the Tab order.
- **macOS, iOS, Android, Windows and Linux (GTK):** the keys work as described, on iOS and Android with a keyboard connected. Every tab is in the Tab order, not only the selected one.

### RadioGroup

The native `Radio` is a small circle next to a label. A plan picker or a persona chooser wants the whole card to be the option, and still wants a screen reader to say "Ada, radio button, 1 of 2, checked".

`RadioGroup` takes one label per option and the index of the checked one, or `None` while nobody has answered. Give each option any content with `.option(index, content)`:

```rust
#[component]
fn Persona() -> Element {
	let chosen = remember(|| None::<usize>);
	let group = RadioGroup::new("persona", ["Ada", "Grace"], chosen.get())
		.option(0, Card().child(Text("Ada")).child(Text("Writes the engine")))
		.option(1, Card()
			.child(Text("Grace"))
			.child(Text("Writes the compiler")))
		.on_change(move |index| chosen.set(Some(index)));

	View()
		.class("gap-2")
		.child(Text("Who are you today?").id("persona-label"))
		.child(
			Element::from(group)
				.class("flex-row gap-3")
				.aria_labelled_by(["persona-label"]),
		)
}
```

Each option is a pressable with the `radio` role, named by its label, with its checked state and its position in the group. An option given no content shows its label as text. `on_change` receives the index of the option that was pressed or reached with a key; a group that is rebuilt with its old state refuses the choice.

The group is one stop for the Tab key: Tab lands on the checked option, or on the first when none is checked. Any arrow key moves to the next or previous option and wraps at the ends, Home and End go to the first and last, and moving chooses the option and takes focus with it. Enter and Space choose the focused option.

- **Web and terminal:** as described.
- **macOS, iOS, Android, Windows and Linux (GTK):** the keys work as described, on iOS and Android with a keyboard connected. Every option is in the Tab order, not only the checked one.

The prelude already exports a `RadioGroup`: the name that ties native `Radio` controls together. Import this one by name, `use leptoskit::aria::RadioGroup;`, so the two do not collide.

Use the native `Radio` when a plain circle and label is what you want: it is the platform's own control on every backend.

### Field

One `Field` names an input and carries its help text and error. Place the label, help, and error elements around the input; `field.wire(input)` gives the input the field's id and connects them with `aria-labelledby` and `aria-describedby` — appended to any description the input already carries — and marks the value `aria-invalid` while an error is set. Build a fresh `Field` each render from current state so an error that appears rewires the input; announce the new error with an `Alert` when it should interrupt.

### Dialog

A confirmation should stop the person until they answer it: nothing behind it can be pressed, Tab stays inside it, and a screen reader announces its title when it opens. `Dialog` names the dialog, and `dialog.modal(open)` puts it above the screen:

```rust
#[component]
fn Draft() -> Element {
	let asking = remember(|| false);
	let dialog = Dialog::new("discard", "Discard draft?")
		.description("This cannot be undone.");

	View().child(Button("Discard").on_press(move || asking.set(true))).child(
		dialog
			.modal(asking.get())
			.on_dismiss(move || asking.set(false))
			.initial_focus("keep")
			.child(
				View()
					.class("gap-3 rounded-xl bg-white p-6")
					.child(dialog.title_element(2))
					.child(dialog.description_element())
					.child(
						Button("Keep writing")
							.id("keep")
							.on_press(move || asking.set(false)),
					)
					.child(Button("Discard").on_press(discard)),
			),
	)
}
```

One `Dialog` carries the id, the title, and an optional description. `dialog.title_element(level)` is the heading and `dialog.description_element()` is the description, and the dialog is labelled by the first and described by the second, so the references cannot drift. Validation rejects a dialog whose title element is missing. The dialog stays in the tree while closed, so its references always resolve.

`dialog.modal(open)` is a [`Modal`](shared/overlays.md#show-a-dialog-or-a-menu-above-the-screen), so everything on that page applies: `.on_dismiss(...)` hears Escape and a press outside, `.initial_focus(id)` names what takes focus, and focus goes back to where it was when the dialog closes. Put the safe answer first or name it with `initial_focus`, so Enter on a freshly opened dialog does not destroy anything.

- **Web:** a `<dialog>` opened with `showModal()`. The browser makes the page behind it inert, keeps Tab inside, gives focus back, and tells assistive technology that the dialog is modal.
- **Terminal:** drawn over the screen, with Tab kept inside and focus given back.
- **macOS:** a sheet on the window, which keeps clicks and the keyboard to itself and gives focus back. Escape asks to close.
- **iOS:** a form sheet, which VoiceOver stays inside. A swipe down, Escape on a hardware keyboard and the VoiceOver escape gesture ask to close.
- **Android:** a dialog in a window of its own, which TalkBack and the keyboard stay inside. The Back gesture, Escape and a touch outside ask to close.
- **Linux (GTK):** a modal window above the app's own, which Tab and the screen reader stay inside. Escape asks to close.
- **Windows:** a popup window above the app's own, which Tab stays inside while the window behind takes no input. Escape and Alt+F4 ask to close.

`dialog.container(open)` is the inline form: a dialog laid out in the page where you put it, shown or collapsed, with no top layer and no focus handling. Use it for an inline confirmation inside a card. It is not marked `aria-modal`, because nothing keeps focus inside it.

### Menu

An account menu is a button that opens a short list of actions. The keyboard convention is strict: opening puts focus on the first action, the arrow keys move through the list, Escape closes it, and focus returns to the button. Getting any of that wrong leaves a keyboard user stranded inside the list or dropped at the top of the page.

`Menu` takes the button, the actions, and whether it is open:

```rust
#[component]
fn Account() -> Element {
	let open = remember(|| false);
	let menu = Menu::new("account", open.get())
		.button(Button("Account"))
		.item("Profile", open_profile)
		.item("Sign out", sign_out)
		.placement(Placement::BelowEnd)
		.list_class("w-48 rounded-lg border border-slate-300 bg-white p-1")
		.item_class("rounded px-3 py-2 focus-visible:bg-sky-100")
		.on_toggle(move |next| open.set(next));

	View().class("items-end p-4").child(Element::from(menu))
}
```

`.button(...)` is any control: a `Button`, or a `Pressable` around an avatar. The menu gives it the id `account-button`, tells assistive technology that it opens a menu and whether the menu is open, and toggles on a press. Each `.item(label, on_select)` is one action. Follow an item with `.content(...)` to show an icon beside the words or a second line; the label still names it. `.placement(...)` picks the side of the button the list opens on, and it opens below the button unless told otherwise. `.list_class(...)` styles the box around the actions and `.item_class(...)` each action. On the web, `focus-visible:` colors the action the arrow keys are on; native apps show their own focus ring there. Give the list a background: on Android and Linux it has none of its own, and the page would show through.

Your screen owns whether the menu is open. `on_toggle` is called with `true` when the button is pressed while closed, and with `false` when an action is chosen, when the button is pressed while open, and when the person dismisses the menu. Store the value and the next build shows it.

Opening moves focus to the first action. Up and Down move between actions and wrap at the ends, and Home and End go to the first and last. Enter or Space runs the focused action. Choosing an action, Escape, Tab, or a press outside closes the menu, and focus goes back to the button. Moving through a menu never runs an action. The actions are out of the Tab order: Tab reaches the button, and the arrows reach the rest.

The list is a [`Popover`](shared/overlays.md#show-a-dialog-or-a-menu-above-the-screen) with the `menu` role, and each action is a pressable with the `menuitem` role.

- **Web and terminal:** as described.
- **macOS:** the list opens in an `NSPopover` at the button. The keys work as described, and a press outside closes the menu. Focus goes back to the button only while Keyboard Navigation is on in System Settings, because macOS buttons don't take it otherwise.
- **iOS:** the list opens in a popover at the button. A press on an action runs it, and a press outside closes the menu. With a keyboard connected, the keys work as described, and focus goes back to the button if it is a `Pressable`. A `Button` cannot hold it there.
- **Android:** the list opens in a popup window at the button. A press on an action runs it, and a touch outside or the Back gesture closes the menu. With a keyboard connected, the keys work as described.
- **Linux (GTK):** the list opens in a popover at the button, and the keys work as described.
- **Windows:** the list opens in a popup window at the button, and the keys work as described.

A menu is for actions. For a choice that stays chosen, such as a theme or a sort order, use a `RadioGroup`.

### ComboBox

A notification's audience is picked from long lists: categories, topics, attribute keys and their values. Scrolling a menu of three hundred topics is slow, and a plain text field accepts typos. A combobox is a text field that shows the options matching what has been typed, so the person types a few letters and picks.

`ComboBox` takes the field's id and a `ComboBoxState`, the part your screen owns: the text, whether the list is open, and the option the arrow keys are on.

```rust
#[component]
fn CategoryPicker() -> Element {
	let state = remember(ComboBoxState::default);
	let field = Field::new("category", "Category");
	let combobox = ComboBox::new("category", state.get())
		.field(field.clone())
		.option(ComboBoxOption::new("Billing").detail("1,204"))
		.option(ComboBoxOption::new("Bookings").detail("88"))
		.option(
			ComboBoxOption::new("Legacy")
				.detail("Can't be targeted")
				.disabled(true),
		)
		.list_class("bg-white border border-slate-300 rounded")
		.option_class("px-3 py-1")
		.active_class("bg-sky-100")
		.on_change(move |next| state.set(next))
		.on_pick(choose_category);

	View()
		.class("gap-1 p-4")
		.child(field.label_element())
		.child(Element::from(combobox))
}
```

The field is labelled by the `Field` of the same id, so place `field.label_element()` where the label goes. `.input(...)` takes the `TextInput` to use, for its classes and placeholder. Each `ComboBoxOption` is named by its label, which fills the field when it is picked. `.detail(...)` shows secondary text beside it, such as a count, and assistive technology reads it as the option's description. `.disabled(true)` shows an option that can't be picked: the arrow keys still reach it, so a keyboard or screen reader user learns it is there, and its detail can say why. `.content(...)` replaces the label and detail with richer content.

`on_change` is called with the next state after each keystroke, key or press. Store it and the next build shows it. `on_pick` is called with `ComboBoxPick::Option(index)`, the option's place in the list you gave, once the state shows the pick.

The keys follow the WAI-ARIA combobox pattern, and focus stays in the field the whole time:

- Typing opens the list and shows the options whose label contains the text, ignoring case.
- Down and Up move through the options and wrap. With the list closed, Down opens it on the first option and Up on the last. Alt+Down opens it with no option active, and Alt+Up closes it.
- Enter picks the active option. With none active, it picks the option whose label is the text.
- Escape closes the list, and a second Escape clears the field.
- Home, End, Left and Right move the caret in the text.
- Tab closes the list and moves on.
- Pressing an option picks it, and focus goes back to the field.

Options that come from a server are fetched as the person types. `on_input` hears the text, so start the fetch there, debounced with `use_debounce_fn`. Show the answer with `.filter(false)`, since the server has already matched it, and `.loading(true)` until it arrives: the list is marked busy and says "Loading…". A list with nothing to show says "No matches". `.empty_text(...)` and `.loading_text(...)` change either message for one combobox, and [`ComponentLabels`](19-localization.md#translate-the-built-in-components) for all of them.

By default the person must pick one of the options, and Enter on text that names none does nothing. `.allow_custom(true)` lets Enter pick the text itself, as `ComboBoxPick::Custom(text)`, for a value the list doesn't know yet. Text that names a disabled option is never picked.

The field has the `combobox` role and says whether the list is open (`aria-expanded`), which list it controls (`aria-controls`) and which option is active (`aria-activedescendant`). The list is a [`Popover`](shared/overlays.md#show-a-dialog-or-a-menu-above-the-screen) with the `listbox` role, and each option has the `option` role.

The list opens without taking focus, so a screen reader is told what is in it: "Suggestions: 3", "No matches" or "Loading…". Native screen readers don't know `aria-activedescendant`. On those platforms the combobox has them say each option the arrow keys move to, with its detail, and "Unavailable" after a disabled one.

- **Web:** as described. The list is a `popover` element in the browser's top layer, and the field keeps focus while it shows. A press anywhere outside the list, including in the field, closes it.
- **Terminal:** the keys work as described.
- **macOS:** the list opens in an `NSPopover` at the field, and focus stays in the field, so the keys work as described.
- **iOS:** the list opens in a popover at the field, above it when the on-screen keyboard leaves no room below, and focus stays in the field, so typing goes on. A press on an option picks it, and a press outside closes the list. The keys of a connected keyboard work as described.
- **Android:** the list opens in a popup window at the field, and focus stays in the field, so typing goes on. A press on an option picks it. A touch outside or the Back gesture closes the list. The keys of a connected keyboard work as described.
- **Linux (GTK):** the list opens in a popover at the field, and focus stays in the field. Typing, the keys and a press on an option all work as described.
- **Windows:** the list opens in a popup window at the field, and focus stays in the field. Typing, the keys and a press on an option work as described. A press elsewhere or going to another app closes the list.

## Testing

The components are ordinary element trees, so the testing guide applies directly:

- `Finder::aria_role(Role::Tab, "Notifications")` finds tabs by role and name, and `tester.tap` drives selection through the real event dispatch.
- `WidgetTester::semantics()` prints what assistive technology sees — each tab's selection and position in the set show up in the tree.
- Wiring failures are `Element::validate()` errors: a test that builds a dialog without its title asserts the invalid tree up front.

## What comes next

More widget families — list boxes with selection, accordion (a disclosure group with exclusive opening), tooltips, and announcements outside a live region — follow the same pattern. Each one is behavior and semantics over the same shared tree, not a new platform surface.
