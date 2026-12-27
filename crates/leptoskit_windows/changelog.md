# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_windows` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Keyboard shortcuts and `on_key` on Linux and Windows

_Owner:_ Ifiok Jr. · _Introduced in:_ [3df0480](https://github.com/leptoskit/leptoskit/commit/3df04808306e9380da0eb9b95dadd79c989e7c5b)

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

#### Native apps say which screen you came to

_Owner:_ Ifiok Jr. · _Introduced in:_ [af589bc](https://github.com/leptoskit/leptoskit/commit/af589bca6db995bac589061598c984455f3c578f)

Going to another screen, or back, said nothing to someone who doesn't see it. Now the new screen's level 1 heading is where a screen reader goes. On iOS and Android, VoiceOver and TalkBack move to it. On macOS, Windows and Linux the screen reader says it, and in a terminal the cursor waits on it. A press on a tab leaves the screen reader on the tab, as in a phone's own tab bars.

`Element::focus_on` does the same for any `Text` on a computer, where it did nothing before. A router of your own can provide `leptoskit_native::Arrival` as context for the same effect.

#### Tooltips, hover styles and right-clicks in desktop windows

_Owner:_ Ifiok Jr. · _Introduced in:_ [1bb864d](https://github.com/leptoskit/leptoskit/commit/1bb864dc8b1e56934de97935b358021ef623ca2c)

- `Element::tooltip("Rename")` shows the platform's own tooltip: `title` in a browser, and the system tooltip in macOS, Windows, and Linux windows.
- `hover:` classes now apply in macOS, Windows, and Linux windows, as they do on the web. The window restyles the element itself, so moving the pointer never runs the app. `NativeSurface::hover` and `NativeSurface::hovered` do the same for a custom host.
- `Element::on_hover` and `Element::on_context_menu` report from macOS, Windows, and Linux windows, which ignored them before. On Windows the menu key reports as well, and on a Mac so does a Control-click.
- `DirectHost` now applies `active:` and `hover:` classes too, and `WidgetTester` has `hover` and `leave`.
- Only elements that use one of these are tracked (`RareProps::tracks_hover`, `tracks_context_menu`, and `tooltip`), and phones and watches are never sent them.

#### Mirror controls, grids, and sideways scrolling

_Owner:_ Ifiok Jr. · _Introduced in:_ [f788362](https://github.com/leptoskit/leptoskit/commit/f788362c5fc3e41cfba380dfadc617628db8c82c)

In a right-to-left language, sliders and progress bars fill from the right on every platform, the web's `Switch` turns on towards the left, and the left arrow key raises a slider. Grids place their columns from the right on native platforms, as they do in a browser.

A sideways `ScrollView` starts at its right end and reaches everything in it. Its `scroll_offset` and its scroll events count from there too, so a sideways `VirtualList`, `DynamicVirtualList`, or `VirtualGrid` works in either direction without changes.

Generated Android apps declare `android:supportsRtl="true"`, without which Android ignores an app's direction. Set it to `false` in your own manifest to opt out. HarmonyOS apps align and shape right-to-left text.

The terminal now scrolls to a `ScrollView`'s `scroll_offset` and to a revealed element, and so do apps built on the `leptoskit_android` backend.

#### Say why a Windows or Linux app stopped

_Owner:_ Ifiok Jr. · _Introduced in:_ [3e76107](https://github.com/leptoskit/leptoskit/commit/3e761077bfdd9f74dee66cbeb87bb2413f840c8b)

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

#### Follow the text size people set on their device

_Owner:_ Ifiok Jr. · _Introduced in:_ [44c8743](https://github.com/leptoskit/leptoskit/commit/44c8743db6b05324be368d66dcb13a9b677cbd58)

Text in an iOS, Windows, or Linux app now grows with the text size the person chose in their device's settings, as it already did in a generated Android app. The app measures the larger text and lays the screen out again, also when the setting changes while it runs.

A new iOS, Windows, or Linux app does this by itself, and so does an existing iOS app after its next build. In an existing Windows or Linux app, add a line to your host program before it calls `start`:

```rust
// linux/src/main.rs
if let Some(settings) = gtk::Settings::default() {
	host.set_text_scale(leptoskit::gtk::text_scale(&settings));
}

// windows/src/main.rs
app.set_text_scale(WindowsWindow::text_scale());
```

To follow a change while the app runs, call it again from `connect_gtk_xft_dpi_notify` on Linux, or when `WindowsWindow::take_settings_change` returns true on Windows.

`NativeSurface`, `WasmHost`, and `DirectHost` have `set_text_scale`, and `leptoskit_gtk::text_scale`, `WindowsWindow::text_scale`, `AndroidBackend::text_scale`, and `leptoskit_uikit::text_scale` read the setting. `UIKitHost` follows it by itself. `WidgetTester::set_text_scale(2.0)` shows a test what someone with text twice as large sees.

#### Tell Narrator about roles and states

_Owner:_ Ifiok Jr. · _Introduced in:_ [c88e54d](https://github.com/leptoskit/leptoskit/commit/c88e54d4f8bf2fa678c7c2cc4554a15af8d538ef)

Narrator, NVDA, and JAWS now hear headings and their levels, tabs, menu items, dialogs, and whether something is pressed, selected, expanded, required, or invalid. They can press, expand, collapse, and select through UI Automation, and they hear when a state changes.

Elements with `aria_hidden`, and what a named link or picture holds, no longer reach a screen reader. Views that only arrange others are no longer stops of their own.

Tab and Narrator now go through a screen from the first element to the last. They went the other way, from the bottom up.

- **Scroll a page with the keyboard on Windows.** On Windows a `ScrollView` could only be scrolled with a mouse or a touch pad, so a long text without a control in it could not be read to its end with the keyboard. Page Up, Page Down, Home, End and the up and down arrows now scroll the page around the control with focus, or the first page in the window when there is none around it. Keys that a control uses stay with it: a field keeps Home, End and the arrows, a slider and a drop-down list keep them all, and the application's own key listener still comes first. _Owner:_ Ifiok Jr. · _Introduced in:_ [b3d1599](https://github.com/leptoskit/leptoskit/commit/b3d15990079f0063b8f9d26c975030705f6b52a0)
- **Windows apps show Select and ColorPicker.** A `Select` and a `ColorPicker` were blank on Windows. A `Select` is now a drop-down list of Windows: it shows its placeholder until the app has a value, names its groups, passes over options that are off, and tells the app only what a person chooses. It stays open while the app draws. A `ColorPicker` opens the colour dialog of Windows and reports `#rrggbb`. A screen reader says the name of either and what it shows. _Owner:_ Ifiok Jr. · _Introduced in:_ [69dd357](https://github.com/leptoskit/leptoskit/commit/69dd3570f1026858237a0cf8699a0f6095586b45)

### Fixes

#### The caret stays at the text being typed

_Owner:_ Ifiok Jr. · _Introduced in:_ [6569644](https://github.com/leptoskit/leptoskit/commit/6569644c11042f78fac39fca7f985189e3bd9169) · _Last updated in:_ [4818358](https://github.com/leptoskit/leptoskit/commit/48183589ff19d01ea792573aec792ce2b438f368)

When your app replaces the text of a field someone is typing in, the caret now stays before the same text as it was. A field that groups the digits of a number keeps the caret at the digit just typed, and picking a suggestion puts it behind the suggestion. On Linux, Windows and in the terminal, and in a Rust app that hosts `leptoskit_android` itself, the caret kept its old distance from the start: typing 12345 into a field that shows 12,345 gave 12,354. On the web it jumped to the end, also when the person was correcting a letter in the middle. Generated iOS and Android apps already did this.

A backend of your own can use the same rule: `leptoskit_native::caret_in_new_text`.

#### `ComboBox` works on every native platform

_Owner:_ Ifiok Jr. · _Introduced in:_ [0a48ef3](https://github.com/leptoskit/leptoskit/commit/0a48ef3e77c3a9b5eb8b3e04413dfad5f22c3a58)

An option of a `ComboBox` could not be picked with a mouse or a finger in a native app, only with the keyboard. It can now.

The list also took the keyboard away from its field on Windows and Android. On Windows it closed as soon as it opened, and on Android the field could not be typed in while it showed. On Linux the field selected its text when the list opened, so the second letter typed replaced the first. Typing now goes on while the list is open, and the arrow keys, Enter and Escape work, on iOS and Android with a keyboard connected.

This holds for any `Popover` whose `initial_focus` names an element outside it: focus stays with that element. A press elsewhere still asks to close it, and so does going to another app on Windows and the Back gesture on Android.

On Linux, under X11 without a compositing window manager, a press in any `Popover` could go to what was behind it, so menus could not be clicked either. That is fixed too.

In generated iPhone and iPad apps, an open `Popover` closed by itself when accessibility software read the screen. It now closes only after a touch outside. A list under a field low on the screen opens above it when the on-screen keyboard leaves no room below.

When a menu closes, focus goes back to its button in generated Mac, iPhone and iPad apps too, and a field that gets focus back on the Mac keeps its caret rather than selecting its text.

#### Keep typed text in fields without a value

_Owner:_ Ifiok Jr. · _Introduced in:_ [5004cec](https://github.com/leptoskit/leptoskit/commit/5004cec9aaf6ca6a67c57167e1bd0648abc49f79)

A text field that you give no `value` now keeps what the person types on every platform. Before, it lost each letter on the web, in the terminal, and on Linux and Windows as soon as the app redrew the screen, for example to show how many letters were typed. Generated iOS, Android, and macOS apps lost the text when anything else about the field changed.

A field with a `value` works as before: it goes back to the value you render. When you take the value away, the field empties once and then belongs to the person typing in it.

`NumberInput` now takes typed numbers in the terminal, where only the Up and Down keys worked, and it shows its value and reports changes on Windows, where it did neither. `NativeKind::is_text_field` tells a backend which kinds a person types into.

On HarmonyOS, submitting a field without a `value` now sends the text in it instead of nothing.

Backends can ask `NativeProps::field_text` and `NativeProps::field_text_after` what to write into a field.

- **`on_focus` hears focus the app moves on Linux and Windows.** Your app moves focus itself when it asks for it with a `FocusRequest`, and when it closes a `Popover` and focus goes back to the control that opened it. On Windows neither reached `on_focus` and `on_blur`, and on Linux the second didn't. Both do now, as on the web and in the terminal. _Owner:_ Ifiok Jr. · _Introduced in:_ [3187941](https://github.com/leptoskit/leptoskit/commit/3187941e1bd991ac1a88e5d7d6cbb4f561c19d85)

#### Half-ticked checkboxes on every platform

_Owner:_ Ifiok Jr. · _Introduced in:_ [70c6bd8](https://github.com/leptoskit/leptoskit/commit/70c6bd8a03da315e669f8554cd0fb0089a6f2ea1)

`Checkbox(false).indeterminate(true)` stands for several other boxes of which some are ticked. Only the web and Linux showed it. Now every platform does, and its screen reader says that the box is mixed. A press proposes the opposite of the box's own value, as on the web.

VoiceOver on iOS also says it in the user's language for a control you drew yourself with `aria_checked` or `aria_pressed`, where it read the English word "mixed".

TalkBack has no word of its own for such a box and called it "not checked". It now says "Partially checked", or what the app puts in the new `partially_checked` of `ComponentLabels`.

#### Keep text inside its padding on Linux and Windows

_Owner:_ Ifiok Jr. · _Introduced in:_ [b20f483](https://github.com/leptoskit/leptoskit/commit/b20f483e51189902dfaa100ada302e4dc2f1e6ce)

- **Padding on text:** padding and borders set directly on a `Text`, `TextInput`, `PasswordInput`, `NumberInput` or `TextArea` now move the text in from the edges, as they do on iOS, Android and macOS. Before, the box grew but the text stayed at its edge. A `TextArea`'s scroll bar stays at the edge.
- **Placeholders:** an empty `TextArea` shows its placeholder, faded from the field's own text colour and wrapped like the text. Before, it looked blank.
- **Windows fields taller than their text:** the line sits in the middle, and a click on the space around it puts the caret in the field.

#### One rule for what screen readers announce

_Owner:_ Ifiok Jr. · _Introduced in:_ [a50752a](https://github.com/leptoskit/leptoskit/commit/a50752ad5444edebd5f3925b7f2c27e38d57eb82)

A polite live region, such as `Status`, no longer reads itself out on iOS and macOS just because its screen opens. It speaks when its text changes, as it already did on Linux and the web. To announce something new, keep the region on the screen and change its text.

An `Alert` is announced as soon as it appears. In apps that use `leptoskit_appkit` or `leptoskit_windows`, which includes generated Windows apps, it was silent until its text changed.

#### Scroll an open popover with its anchor

_Owner:_ Ifiok Jr. · _Introduced in:_ [0a11dd7](https://github.com/leptoskit/leptoskit/commit/0a11dd734d56619f435e17b2e7d5cf726495c274)

On Linux, on Windows and in the terminal an open `Popover` or `Tooltip` stayed where it was when the page behind it scrolled, so a menu ended up beside something else. It now moves with the element it hangs from, as it already did on macOS, iOS and Android.

A backend whose platform doesn't move popovers itself says so with `NativeBackend::popovers_stay_put`, and a host that owns a `NativeSurface` calls `NativeSurface::follow_scroll` after a scroll. Apps don't need to change anything.

- **Give the keyboard back when a dialog closes.** On Windows, a dialog, a sheet, a menu or a popover that closed left the keyboard with the window and not with the button that had opened it. Space and Enter did nothing until Tab started again from the top of the page, and a screen reader said the window's name. Focus now goes back to where it was, also when the app takes the dialog out of the page. _Owner:_ Ifiok Jr. · _Introduced in:_ [59efa95](https://github.com/leptoskit/leptoskit/commit/59efa95fe1d99654e28b19671d03af2342b512d1)
- **Leave the keyboard with the button behind a hint on Windows.** On Windows a `Tooltip` took the keyboard from the button it hangs from. Nothing in a hint can be focused, so Tab and every other key went nowhere until the person clicked somewhere. A hint, and any other `Popover` with no control in it, now leaves the keyboard where it is. A screen reader says the hint's words when it opens, and Escape asks it to close. _Owner:_ Ifiok Jr. · _Introduced in:_ [2407420](https://github.com/leptoskit/leptoskit/commit/240742076764e06403e60a5dc61ff5e873eb76cf)
- **Count tabs and list items on Windows.** NVDA and Narrator now say "2 of 6" for a tab, a list item, an option, a radio button, or a menu item on Windows, as they do in a browser. LeptosKit counts the items of the list around it. Values the app sets with `aria_pos_in_set` and `aria_set_size` still win. _Owner:_ Ifiok Jr. · _Introduced in:_ [d9999d3](https://github.com/leptoskit/leptoskit/commit/d9999d36642231db0b97c56a8d41ec3e003efcdc)
- **Keep the keyboard when a control goes away on Windows.** When the control with focus left the page, such as a "Next" button that brings another step, Windows sent every later key to a hidden window. The app didn't hear the keyboard again until a click. The keys now stay with the window, and Tab goes to its first control. _Owner:_ Ifiok Jr. · _Introduced in:_ [91a32ab](https://github.com/leptoskit/leptoskit/commit/91a32abbb69d32a9e10be5686eae1d95ebb27810)
- **Name list items by their text on Windows.** NVDA and Narrator stopped at each item of a list and said only "list item, 3 of 6". The words came one stop later. An item without a label of its own now goes by the text in it: "Apples, list item, 3 of 6". When that is all the item holds, the text is no longer a stop of its own. An item with a button or another control inside stays as it was, so that nothing in it is said twice. _Owner:_ Ifiok Jr. · _Introduced in:_ [672256f](https://github.com/leptoskit/leptoskit/commit/672256f54e4a0971d799afc8d6e42a5a1fa711c3)

#### Tell NVDA what a button is on Windows

_Owner:_ Ifiok Jr. · _Introduced in:_ [409ea4f](https://github.com/leptoskit/leptoskit/commit/409ea4f2722cfdf0094f6a185a29e849e18de8f2)

NVDA said "button" for every link, tab, toggle, and disclosure on Windows, and never whether one was selected, pressed, or expanded. It reads any window called `BUTTON` through an old interface that knows none of this. Our buttons now have a window class of their own, so NVDA asks LeptosKit.

NVDA also reads the `aria_description` of fields, check boxes, and sliders, and the `aria_value_text` of a slider. A `Status` region is no longer called a "status bar".

- **A pressable keeps showing what it holds on Windows.** A `Pressable` with rounded corners could open as an empty box, and any other lost its text when it drew itself again, for example under the pointer. The button now leaves out the part of itself that its content covers. _Owner:_ Ifiok Jr. · _Introduced in:_ [950debd](https://github.com/leptoskit/leptoskit/commit/950debd0138ea5f97419977a386bd0198735f824)

#### Windows pages leave room for their scroll bar

_Owner:_ Ifiok Jr. · _Introduced in:_ [3625eec](https://github.com/leptoskit/leptoskit/commit/3625eec1e9b953294139d4a3aa4062ca62509f3d)

A page that scrolls was laid out as wide as its window, so the scroll bar covered its right edge and a second bar came up below it to reach what was covered. As in a browser, the content now takes the width beside the bar.

A backend of your own whose bars take room from the content says how much with `NativeBackend::scroll_bar_width`.

- **Scroll a page to the control with focus on Windows.** Tab could move the keyboard to a control further down a `ScrollView`, and the page stayed where it was, so the person couldn't see what they were about to press. The page now scrolls as little as it takes to show the control, as it does in a browser, and so does every `ScrollView` around it. This also holds for focus the application moves with `focus_request`. A mouse press scrolls nothing. _Owner:_ Ifiok Jr. · _Introduced in:_ [5d08e69](https://github.com/leptoskit/leptoskit/commit/5d08e69e7f894d06673e96741ad4499ac6b0df54)
- **Read a table without empty stops on Windows.** A screen reader that goes through a table on Windows stopped at every row and said "data item" without a word, and read each cell twice: once as the cell and once as the text in it. A row that says nothing itself is now passed over, and a text that is all of its cell is no longer a stop of its own. A row with a label or `aria_selected` stays one. _Owner:_ Ifiok Jr. · _Introduced in:_ [170df53](https://github.com/leptoskit/leptoskit/commit/170df53a46b46864f3bdfa1555e57009e55812ae)
- **Tell Windows screen readers about tables.** An element with the role `table`, `grid` or `treegrid` now answers UI Automation's questions about a table: how many rows and columns it has, which cell is where, and which header stands over a cell. Narrator and NVDA use the answers to move through a table by row and column and to say the header when the column changes. `aria-rowindex`, `aria-colindex`, `aria-rowcount` and `aria-colcount` count for a table that has only some of its rows. A cell without a label is named by the text inside it. _Owner:_ Ifiok Jr. · _Introduced in:_ [8553222](https://github.com/leptoskit/leptoskit/commit/855322230bf67d9d21cbf5731068441c4215b94d)
- **Leave a text area with Tab on Windows.** Tab and Shift+Tab stopped in a `TextArea` on Windows: the keyboard could enter it and not leave it again. Escape took the text area off the page. Both now do what they do in every other field: Tab goes on to the next control, and Escape closes the dialog or popover around the field, if there is one. _Owner:_ Ifiok Jr. · _Introduced in:_ [8807f1a](https://github.com/leptoskit/leptoskit/commit/8807f1a2df3cc70a9693399a9dd6d855656dee87)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_windows` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Fixes

- **Binary props expansion and native platform parity.** Extended the `LKB1` binary render transaction with typed fields for `direction`, `italic`, `line_height`, `font_family`, `checked`, `running`, `border_widths`, and `spans`, eliminating JSON fallback on hot widgets and cutting wire size by >3x. Updated macOS, iOS, and Android renderers with full WAI-ARIA roles/states/live announcements, RTL layout and text alignment, system-font italic, per-edge borders, rich `TextSpan` rendering, controlled text input rollback, OS reduced-motion support, and native `Select`/`ColorPicker` controls, and wired OS dark-mode propagation in Linux, Windows, and TUI hosts. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1367](https://github.com/leptoskit/leptoskit/pull/1367)

#### Add native Form, HiddenInput, and named form controls

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1254](https://github.com/leptoskit/leptoskit/pull/1254) · _Closed issues:_ [#763](https://github.com/leptoskit/leptoskit/issues/763)

Adds first-class cross-platform form primitives and HTML form attributes so forms round-trip cleanly through web SSR/CSR (including progressive enhancement without JavaScript) and coordinate submission natively:

- `Form()` (`NativeKind::Form`) renders `<form>` on web with safe `action`, `method` (`FormMethod`), `enctype` (`FormEnctype`), `novalidate`, and `on_submit` (preventing default only when handled). On native surfaces, pressing a descendant `Button::submit()` dispatches `NativeEvent::Submit` to the enclosing `Form`.
- `HiddenInput(name, value)` (`NativeKind::HiddenInput`) renders `<input type="hidden">` on web and stays non-visual on native hosts.
- `Button::submit()` / `Button::button_type(ButtonType::{Button, Submit, Reset})` and `name`/`value` support on `Button`.
- `.name(...)`, `.required(...)`, `.pattern(...)`, `.value(...)` (for `Checkbox`, `Radio`, `Switch`, `HiddenInput`, `Button`, including checkbox groups like `repositories[]`), and `.indeterminate(...)` on `Checkbox` (`aria-checked="mixed"` + live DOM `.indeterminate`).
- Upgrades `leptoskit_form` (`input`, `submit_button`, and new `form_element`) to emit named, required inputs, `<button type="submit">`, and `<form>`.

#### Add NumberInput, FileInput, ColorPicker, and date pickers

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1304](https://github.com/leptoskit/leptoskit/pull/1304)

Adds first-class cross-platform HTML input controls and builder helpers:

- New primitives: `NumberInput()` (`NativeKind::NumberInput`), `FileInput()` (`NativeKind::FileInput`), and `ColorPicker()` (`NativeKind::ColorPicker`), plus `.step(...)` and `.accept(...)` builders.
- Ergonomic date/time builders: `DatePicker()`, `TimePicker()`, and `DateTimePicker()`.
- Web (`leptoskit_web`): renders native `<input type="number|file|color|date|time|datetime-local">` with `<label for>`, bounds/step/accept/multiple attributes, controlled listeners, and browser-safe `FileList` filename reading.
- Native & TUI: wired across wire ABI (codes 29–31), terminal keyboard/mouse stepping, and desktop/mobile backends and bridge renderers.

#### Retained Canvas element, LK2D protocol & WebGL2 portability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1383](https://github.com/leptoskit/leptoskit/pull/1383)

- Add `NativeKind::Canvas`, `Element::canvas(CanvasId)`, and the `Canvas(CanvasId)` component builder (rendering `<canvas data-lk-canvas="id">` on web with accessible `role="img"` / `aria-label` or `aria-hidden` semantics), plus the `canvas` and `canvas-renderer` features on `leptoskit`.
- Add the compact binary `LK2D` retained display-list protocol (`CanvasId`, `PathId`, `ImageId`, `PictureId`, `CanvasOp`, `RetainedCanvas`, `encode_ops`/`decode_ops`) and `CanvasHub` sharing `leptoskit_gpu::GpuHub::global()`.
- Replace storage buffers in `leptoskit_canvas/src/shader.wgsl` with a universal `Rgba32Float` 2D paint texture, switch stencil attachments to `Depth24PlusStencil8` with dynamic `1×`/`4×` MSAA probing, and validate shader translation across MSL, SPIR-V, HLSL, and GLSL ES 3.0 (WebGL2) via `naga`.
- Add a reusable `TessellatorPool` with a collision-free bounded LRU path tessellation cache, hardware `set_scissor_rect` fast-path and culling for axis-aligned rectangular clips, clip-bounded layer texture allocation and compositing, final-pass `StoreOp::Discard` for TBDR GPUs, and render-pass state deduplication.

#### Add RichText sanitized HTML and Link target/rel support

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1306](https://github.com/leptoskit/leptoskit/pull/1306) · _Closed issues:_ [#766](https://github.com/leptoskit/leptoskit/issues/766), [#767](https://github.com/leptoskit/leptoskit/issues/767)

Resolves #766 and #767:

- `RichText(html)` / `SanitizedHtml(html)` (`NativeKind::RichText`, wire code 32): sanitizes HTML fragments via a built-in allow-list sanitizer (stripping `<script>`, `<iframe>`, `on*` handlers, and unsafe URLs), renders sanitized HTML on web SSR & CSR, and automatically extracts clean, entity-decoded plain text on native desktop, mobile, and terminal backends.
- Link `target` & `rel`: adds `Element::rel(...)`, `Element::target_name(...)`, `LinkTarget::{Parent, Top}`, and ergonomic `Link(label, href)` while always preserving `noopener noreferrer` on `target="_blank"` anchors.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Move keyboard focus once with `FocusRequest`

_Owner:_ Ifiok Jr. · _Introduced in:_ [f9752b8](https://github.com/leptoskit/leptoskit/commit/f9752b87d178230e24d89cb8df527e6f7e9518b6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`FocusRequest::new()` makes a `Copy` handle. Give it to a widget with `focus_on(request)` and call `request()` from any handler: focus moves to that widget once, after the screen next updates, and later updates leave focus where the person has since put it. Use it to land in the code field after a code is sent, to return to the button that opened a menu, or to put a screen reader on an error summary. `focused(true)` is unchanged and still suits a widget that should always hold focus.

It works on every backend: `focus()` on the web (text and containers get `tabindex="-1"` so they can take it), the focus ring in the terminal, `grab_focus` on GTK, first responder on macOS and iOS, `SetFocus` on Windows and `requestFocus` on Android. Where a platform has no keyboard focus for a widget, iOS and Android move the VoiceOver or TalkBack cursor instead, and macOS and Windows leave focus alone. On macOS, Windows, iOS and Android the widget does not hear a `Focus` event for a requested move.

Renderer authors: `NativeProps` gains `focus_request`. `NativeSurface` sends it only with the commit that makes a new request, so a backend focuses `MutationList::focus_target()` after applying a batch and keeps no state.

#### Windows presents Modal and Popover in popup windows

_Owner:_ Ifiok Jr. · _Introduced in:_ [4296978](https://github.com/leptoskit/leptoskit/commit/4296978771add99ec48b27131f629d9ceb7fa214) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

On Windows a `Modal` is now a popup window owned by your app's window: it is as large as what the modal holds, the window behind takes no input until it closes, and Tab stays inside. A `Popover` is a popup window placed beside its anchor where `placement` says. Escape asks either one to dismiss, as do Alt+F4 for a modal and losing the keyboard for a popover, such as a press elsewhere in your window. Neither closes until your `open` signal says so. Focus moves to `initial_focus`, or else to the first control inside, and returns to where it was on close.

What differs from the web: Windows does not dim the window behind a modal, the popup is a plain rectangle, and a press on a popover's anchor does not ask to dismiss, so the control that opened it decides.

`WindowsBackend` gains `overlay_shown` and `overlay_window`. `WindowsWindow`'s message loops now route Tab and Escape to the popup a message belongs to. An app with its own message loop must do the same with `IsDialogMessageW`.

#### Scroll an element into view with `Reveal`

_Owner:_ Ifiok Jr. · _Introduced in:_ [6aef48a](https://github.com/leptoskit/leptoskit/commit/6aef48a580ac38f8dc06b281c49c9036faf04151) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A screen can now bring one element into view without knowing where layout put it. Create a `Reveal`, give it to the element with `reveal_on(&reveal, ScrollAlign::Nearest)`, and call `reveal.request()` from any handler. Each request scrolls once, after the next update, and the person scrolls freely afterwards. `ScrollAlign` is `Start`, `Center`, `End` or `Nearest`, and `Nearest` does nothing when the element is already in view.

On the web this is the browser's `scrollIntoView`, smooth unless the person asked for reduced motion. In native apps the surface works out the offset from layout and scrolls the nearest `ScrollView` around the element. Only that one view scrolls, and an element outside any `ScrollView` is left alone.

The GTK, Windows, AppKit and UIKit backend crates now apply `scroll_offset`, which they ignored before, so `Reveal` and `VirtualList`'s programmatic scrolling work in the generated Windows and Linux apps. GTK, Windows and AppKit jump to the offset; UIKit animates when asked. The terminal and HarmonyOS still don't scroll from code.

`NativeProps` gains a `reveal` field, which the surface answers itself and never sends to a backend.

#### TextArea: a field for several lines of text

_Owner:_ Ifiok Jr. · _Introduced in:_ [ce9d470](https://github.com/leptoskit/leptoskit/commit/ce9d470863cd327cdd87a36a12738c0fd356986c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`TextArea()` is a new component, with its own `NativeKind::TextArea`, for notes, comments and messages. Enter adds a line instead of submitting, long lines wrap, and the field scrolls its own content. It is controlled like `TextInput`: `on_change` receives the proposed text with lines separated by `\n`, and `placeholder`, `read_only`, `max_length`, `capitalize`, `autocorrect` and `autocomplete` apply. It never raises `Submit`.

The web renders a `<textarea>`; macOS an `NSTextView` in an `NSScrollView`; iOS a `UITextView`; Android a multi-line `EditText`; Linux a `gtk::TextView` in a `gtk::ScrolledWindow`; Windows a multi-line `EDIT` control; the terminal a wrapping editor with line-wise arrow keys. The Swift and Kotlin renderers that generated apps use draw it too. GTK and Windows show no placeholder, and HarmonyOS and the watch surfaces do not draw the component.

`aria_multiline(true)` on a `TextInput` or `PasswordInput` now fails validation, because a single-line field that calls itself multi-line misreports itself to assistive technology. Use `TextArea` instead.

- **Typed text-input hints.** `TextInput` now carries the keyboard and text-editing hints that hand-written JavaScript used to provide, so every interface stays in leptoskit's own Wasm tree: `keyboard` (Text, Email, Number, Decimal, Phone, Url, Search), `read_only`, `max_length`, `capitalize` (None, Words, Sentences, Characters), `autocorrect`, and `submit_label` (Done, Go, Next, Search, Send). Each platform maps them to its own controls: the web to `type`, `inputmode`, `readonly`, `maxlength`, `autocapitalize`, `autocorrect`, `spellcheck`, and `enterkeyhint`; iOS to `keyboardType`, `autocapitalizationType`, `autocorrectionType`, `spellCheckingType`, and `returnKeyType`; Android to `inputType`, `imeOptions`, `InputFilter.LengthFilter`, and a cleared key listener for read-only fields; GTK to `set_input_purpose`, `set_editable`, `set_max_length`, and `InputHints`; macOS to `isEditable` and delegate truncation plus the field editor's correction and spell checking; Windows to `EM_SETREADONLY` and `EM_LIMITTEXT`. `read_only` implies `aria-readonly`. The Swift and Kotlin bridge renderers and the terminal backend honour the same props. _Owner:_ Ifiok Jr. · _Introduced in:_ [6d42b06](https://github.com/leptoskit/leptoskit/commit/6d42b068273560b572fa4c7f5f4475b33a03563b) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

### Fixes

- **Wait for composition before native pixel verification.** Native Windows widget fixtures disable transitions on their own window and wait for queued composition before reading screen pixels. Exact color tolerances and transparency assertions remain unchanged; production windows and desktop settings are unaffected. _Owner:_ Ifiok Jr. · _Introduced in:_ [73b0e5b](https://github.com/leptoskit/leptoskit/commit/73b0e5b607b305f3d1f6e16e4a0f4bd43d7480c9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_windows: the Windows backend

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_windows` renders shared leptoskit elements as Win32 windows and native controls: every element owns a child window, and interactive elements, password fields included, use real Windows controls so keyboard and accessibility behave natively.

`leptoskit build --platform windows` produces an app that draws every component with it and embeds the common-controls manifest for you; a hand-written host must embed the crate's `app.manifest` itself. The backend stays on one UI thread, reuses the shared Yoga layout, and never embeds a browser. `Switch` is drawn as a checkbox, rounded corners have unsmoothed edges, and the generated app can't host plugins yet.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
