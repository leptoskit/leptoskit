# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_aria` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### A `ComboBox` says its suggestions

_Owner:_ Ifiok Jr. · _Introduced in:_ [fdf7e60](https://github.com/leptoskit/leptoskit/commit/fdf7e60d9c0f5d13c2ab42719a6479d96440c730)

The list of a `ComboBox` opens while focus stays in the field, so screen reader users did not learn that it was there. They now hear how many options it shows, "Suggestions: 3", or that nothing matches. On iOS, Android, macOS, Windows and Linux they also hear each option the arrow keys move to, which only browsers said, and whether it can be picked.

`ComponentLabels` holds these words as `suggestions`, `no_matches`, `loading` and `unavailable`, so an app translates them once. `empty_text` and `loading_text` still set them for a single `ComboBox`. The new `component_labels()` returns the words in force, for component libraries that have built-in words of their own.

#### Style a Menu and its items

_Owner:_ Ifiok Jr. · _Introduced in:_ [9cd1f0a](https://github.com/leptoskit/leptoskit/commit/9cd1f0ad76dc79479f110ea1355fe383a1a4c532)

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

### Fixes

#### `ComboBox` works on every native platform

_Owner:_ Ifiok Jr. · _Introduced in:_ [0a48ef3](https://github.com/leptoskit/leptoskit/commit/0a48ef3e77c3a9b5eb8b3e04413dfad5f22c3a58)

An option of a `ComboBox` could not be picked with a mouse or a finger in a native app, only with the keyboard. It can now.

The list also took the keyboard away from its field on Windows and Android. On Windows it closed as soon as it opened, and on Android the field could not be typed in while it showed. On Linux the field selected its text when the list opened, so the second letter typed replaced the first. Typing now goes on while the list is open, and the arrow keys, Enter and Escape work, on iOS and Android with a keyboard connected.

This holds for any `Popover` whose `initial_focus` names an element outside it: focus stays with that element. A press elsewhere still asks to close it, and so does going to another app on Windows and the Back gesture on Android.

On Linux, under X11 without a compositing window manager, a press in any `Popover` could go to what was behind it, so menus could not be clicked either. That is fixed too.

In generated iPhone and iPad apps, an open `Popover` closed by itself when accessibility software read the screen. It now closes only after a touch outside. A list under a field low on the screen opens above it when the on-screen keyboard leaves no room below.

When a menu closes, focus goes back to its button in generated Mac, iPhone and iPad apps too, and a field that gets focus back on the Mac keeps its caret rather than selecting its text.

#### Keyboard shortcuts and `on_key` on Mac, iPhone and Android

_Owner:_ Ifiok Jr. · _Introduced in:_ [7ef8119](https://github.com/leptoskit/leptoskit/commit/7ef81197d0219cca55a3ee3cf2d7a3189fe5742b)

Generated Mac, iPhone, iPad and Android apps now hear the keyboard. `on_key` gets each key press before the focused control acts on it, and `use_shortcut` runs wherever focus is, as on every other platform. The arrow keys work in `Tabs`, `RadioGroup` and `Menu`. iPhone, iPad and Android hear a connected keyboard, not the one on the screen.

A pressable on iPhone and iPad can now take the keys of a connected keyboard, and shows a ring while it has them. Space and Return press it.

`on_focus` and `on_blur` now also run when the app moves focus itself, such as with a `FocusRequest`.

`F1` to `F12` have the names browsers give them.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_aria` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Port reactive runtime and wire causal observability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1173](https://github.com/leptoskit/leptoskit/pull/1173)

Core UI, routing, hooks, plugin, and app crates now run on `leptoskit_reactive` instead of `reactive_graph`, `reactive_stores`, and `any_spawner`, removing `wasm-bindgen` imports completely from native Wasm guests (verified on `hooks_guest_probe`, `agent_ui_guest_probe`, `soundboard_example`, and `leptoskit` with `guest,devtools`).

Causal reactive graph snapshots and zero-PII flight-recorder breadcrumbs are now wired end to end:

- `leptoskit_log` panic reports include recent reactive flight-recorder breadcrumbs with exact `file:line:col` call sites and zero signal values.
- `leptoskit_apm` snapshots carry zero-PII `ReactiveEvidence` breadcrumbs.
- `leptoskit_devtools_protocol`, `leptoskit_plugin_devtools`, and `leptoskit_devtools` expose live reactive graph nodes, edges, causal execution triggers, dependency cycles, disposal records, use-after-dispose violations, and flight-recorder trails.
- `leptoskit mcp` adds `inspect_reactive_graph`, `why_rendered`, and `flight_recorder` tools and surfaces reactive cycles and use-after-dispose faults in `runtime_errors`.
- `leptoskit_reactive` adds `ArcField<T>`, `From<T>` / `From<&str>` conversions on `Signal<T>`, callable write syntax on `WriteSignal` / `ArcWriteSignal`, and a transitional `leptos-bridge` feature (enabled only for web/query builds, never for native guests).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### A combobox in leptoskit_aria

_Owner:_ Ifiok Jr. · _Introduced in:_ [364a09f](https://github.com/leptoskit/leptoskit/commit/364a09fb3e137bd5cdd21cd254416dbe3eadb921)

`ComboBox::new("category", state)` is a text field with a list of options to pick from, filtered as the person types: the WAI-ARIA combobox pattern with list autocomplete. The field has the `combobox` role with `aria-expanded`, `aria-controls` and `aria-activedescendant`, and is labelled by a `Field` of the same id. The list is a `listbox` in a `Popover` hanging from the field, and focus stays in the field while it is open.

```rust
let field = Field::new("category", "Category");
let combobox = ComboBox::new("category", state.get())
	.field(field.clone())
	.option(ComboBoxOption::new("Billing").detail("1,204"))
	.option(ComboBoxOption::new("Legacy").detail("Can't be targeted").disabled(true))
	.on_change(move |next| state.set(next))
	.on_pick(choose_category);
```

The screen owns a `ComboBoxState`: the text, whether the list is open, and the active option. Down and Up move through the options and wrap, Alt+Down opens the list, Enter picks, Escape closes the list and a second Escape clears the field, and Home and End stay in the text. Pressing an option picks it. A `ComboBoxOption` can carry a `detail`, such as a count, and be `disabled`: shown and reachable with the arrows, never picked. `on_input` hears the text so the app can fetch options for it; `.filter(false)` shows them as given and `.loading(true)` marks the list busy. The list says "No matches" when nothing is shown. `.allow_custom(true)` lets Enter pick text that names no option.

It works on the web, and its keys work in the terminal. On macOS, iOS, Android, Linux and Windows typing filters and a press picks, but the keys do nothing, because those backends deliver no key presses; no native screen reader is told which option is active; and on Android and Windows the list's own window takes focus from the field. It has not been run on a native platform yet.

#### Menus and modal dialogs in leptoskit_aria

_Owner:_ Ifiok Jr. · _Introduced in:_ [14db9ea](https://github.com/leptoskit/leptoskit/commit/14db9ea30962657d4f38f0d4629fdfa5d6d6df87) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`Menu::new("account", open).button(avatar).item("Sign out", sign_out).on_toggle(set_open)` is a button that opens a list of actions. Opening moves focus to the first action, Up and Down move through them and wrap, Home and End go to the ends, and Enter or Space runs one. Choosing an action, Escape, Tab, or a press outside closes the menu and gives focus back to the button. `.content(...)` gives an action richer content than its label, and `.placement(...)` picks the side it opens on.

`Dialog::modal(open)` is the dialog as a `Modal`: above the screen, named by its title, described by its description, with focus kept inside on the web and in the terminal. `Dialog::container(open)` stays for a dialog laid out in the page.

In the terminal, Tab that would carry focus out of an open popover asks the popover to close, focus requests and `initial_focus` reach controls with a negative `tab_index`, and only the focused `Pressable` is underlined (every one was).

macOS, iOS, Android, Linux and Windows show a menu and run its actions, but the arrow keys, Escape and a press outside do nothing there yet.

#### Arrow keys move through tabs and radio cards

_Owner:_ Ifiok Jr. · _Introduced in:_ [bc7c851](https://github.com/leptoskit/leptoskit/commit/bc7c8510366147ca4e256b1a1f3896717f4c50d4) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_aria::Tabs` is now one stop for the Tab key. Only the selected tab is in the Tab order; Left and Right (Up and Down after `.orientation(Orientation::Vertical)`), Home and End move to another tab, select it, and take focus with it.

**Breaking:** the selection callback moved from each tab to the list. Write `tabs.list(move |index| …)` and `tabs.tab(index, label)` where you wrote `tabs.list()` and `tabs.tab(index, label, move |index| …)`. `Tabs` no longer implements `PartialEq`.

`leptoskit_aria::RadioGroup` is new: a choice of one option among several where each option shows any content, such as a card. `RadioGroup::new(id, labels, selected).option(index, content).on_change(…)` becomes an element with `Element::from`. Options carry the `radio` role, their checked state and their position; the group is one Tab stop, and the arrow keys, Home and End move, choose and take focus along.

The arrow keys work on the web and in the terminal. macOS, iOS, Android, Windows and GTK do not deliver key presses to the app yet, so every tab and option stays reachable with Tab there, as before.

`leptoskit_testing::WidgetTester::press_key(finder, key)` presses a key on a widget and bubbles it to the nearest `on_key` handler.

### Fixes

#### Hear the ⌘ key in key handlers on the web

_Owner:_ Ifiok Jr. · _Introduced in:_ [25a25a8](https://github.com/leptoskit/leptoskit/commit/25a25a8f96aa4774c9f855eff3423c0061308c6f) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`on_key` on the web now hears keys pressed with ⌘ held. Until now it skipped every one of them, so a web app could not save on ⌘+Enter or open search on ⌘+K.

`KeyPress` gains a `meta` field for the command key, with `KeyPress::meta()` to build one in a test. `KeyPress::is_primary()` is true when the platform's shortcut modifier is held: ⌘ on a Mac, an iPhone or an iPad, and Ctrl everywhere else. In a browser it follows the device the browser runs on.

```rust
View().on_key(move |key| {
	if key.is_primary() && key.key == "Enter" {
		save();
		EventOutcome::Handled
	} else {
		EventOutcome::Unhandled
	}
})
```

A ⌘ key that no handler takes is still the browser's, so ⌘+R reloads and ⌘+L goes to the address bar as before.

Two things to check in existing code. `KeyPress` has a new public field, so a `KeyPress { .. }` literal needs `meta`. And `KeyPress::is` no longer matches while ⌘ is held, which only matters on the web, where those keys never arrived before. `Tabs`, `RadioGroup` and `Menu` leave ⌘ with an arrow key alone, since that is back and forward in a browser on a Mac.

A terminal is never told about ⌘, so `meta` is always false there. The native widget backends do not deliver key presses to `on_key` yet.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_aria: accessible primitives

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_aria` provides headless accessible components for the shared element tree: disclosure, toggle buttons, tabs, labeled fields, and dialogs with roles and state wired for web and native.

It owns behavior, not pixels: app code styles the pieces with Tailwind and gets consistent focus, keyboard, and ARIA semantics on every backend. `leptoskit_form` builds its fields on top of it.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
