# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_uikit` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Tell VoiceOver about roles and states

_Owner:_ Ifiok Jr. · _Introduced in:_ [a7fe3a9](https://github.com/leptoskit/leptoskit/commit/a7fe3a94b3a079594f25269599e30cbed4f9cbf1)

In a generated macOS or iOS app, VoiceOver now hears the role, states, description, and value text you declare with ARIA: headings, links, tabs, toggle buttons, custom checkboxes and switches, selected and expanded items, dialogs, lists, and landmarks. `Status` and `Alert` announce their changes.

A named view that holds other elements stays a group you can move into, so its contents are no longer hidden from VoiceOver. A named link or picture reads as one item. An `Image` with a description is found on iOS, and one without is skipped.

Apps built on the `leptoskit_appkit` and `leptoskit_uikit` backends get the same. A checkbox on iOS says "on" and "off" as a switch does, and a radio button says that it is selected.

#### Fit text for people who turned on bold text

_Owner:_ Ifiok Jr. · _Introduced in:_ [f4dc534](https://github.com/leptoskit/leptoskit/commit/f4dc5343b19966af6f6656b523dd1145b76eac69)

Someone can ask their device for bold text everywhere. iOS and Android 12 and later then draw every label heavier, which also makes it wider.

- An iOS app measures its text again when Bold Text is switched on or off while it runs. Before, the heavier labels were cut off until the app was started again.
- On iOS, a `TextArea` placeholder that is longer than its line continues on the next one in apps built on `leptoskit_uikit`. Before, it ran out of its box.
- An Android app measures its text as heavy as Android draws it. Before, long labels lost their end.

An iOS host you wrote around a `NativeSurface` yourself calls `leptoskit_uikit::fonts_changed()` and then `refresh_text_measurer` when `legibilityWeight` changes. `UIKitHost` does this by itself.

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

### Fixes

#### Fit text, switches and corners to their boxes

_Owner:_ Ifiok Jr. · _Introduced in:_ [1bb864d](https://github.com/leptoskit/leptoskit/commit/1bb864dc8b1e56934de97935b358021ef623ca2c)

- **Padding on text:** padding and borders set directly on a `Text`, `TextInput`, `PasswordInput`, `NumberInput` or `TextArea` now move the text in from the edges on iOS, Android and macOS. Before, the box grew but the text stayed at its edge. `NativeSurface` passes the space to backends as the new `content_insets` property. Padding given as a percentage still takes its space in layout but does not move the text.
- **Cut-off text on iOS:** text no longer loses its top or bottom after a screen change. A reused label kept the line height of the text it showed before.
- **Switches on iOS:** generated apps scale a `Switch` to the space layout gives it, as `leptoskit_uikit` does, so the wider iOS 26 switch no longer runs past its row.
- **`rounded-full` on macOS:** generated apps limit a corner radius to half the view's shorter side. Before, a larger radius made the view disappear.
- **Text fields on macOS:** a field taller than its text centres the text and the placeholder.
- **Placeholders:** on iOS and macOS a placeholder is a faded version of the field's own text colour, so it stays readable on dark fields.
- **Pressables and VoiceOver:** generated iOS apps left every `Pressable` out of VoiceOver. It is now one button named by its label, on iOS and macOS, unless the app hides it with `aria_hidden`. One that the app stops hiding comes back, and `leptoskit_uikit` no longer shows VoiceOver a hidden one.
- **The `switch` role:** a `Pressable` with this role is reported as the system's own switch, on or off, on iOS and macOS. Before, iOS and generated Mac apps ignored the role, and `leptoskit_appkit` reported a group.
- **Popovers on macOS:** a popover opened again while it was still fading out now stays open.

- **Say "Loading" in the app's language.** Screen readers call an `ActivityIndicator` without a label, and a `LinearProgressIndicator` without a fraction, by the `loading` word an app gives with `provide_component_labels`. They said the English "Loading" in every language. In apps that host `leptoskit_uikit`, a progress bar keeps the `aria_value_text` its app gives it. _Owner:_ Ifiok Jr. · _Introduced in:_ [6729663](https://github.com/leptoskit/leptoskit/commit/6729663d4bc57bcb3c559b758f95d13c64192776)

#### Lay out right-to-left languages from the root

_Owner:_ Ifiok Jr. · _Introduced in:_ [bcf6a14](https://github.com/leptoskit/leptoskit/commit/bcf6a14c3c00a863fc8ae62199aaaf688b0ffdbe)

Set the direction once, on the outermost element, and everything inside follows: `View().direction(l10n.locale().direction())`. Before, an Arabic or Hebrew screen had to set `Direction::Rtl` on every element. `Locale::direction` says which way a language runs.

Tailwind's logical utilities work on every platform: `ms-*`, `me-*`, `ps-*`, `pe-*`, `start-*`, `end-*`, `border-s`, `border-e`, and `rounded-s`, `-e`, `-ss`, `-se`, `-es`, `-ee`. The `ltr:` and `rtl:` variants apply a class in one direction only.

On the web, an element that sets its direction gets the HTML `dir` attribute instead of the CSS `direction` property.

`Direction` is in the prelude, and has a third value, `Inherit`, and it is the default. A `match` over it needs one more arm; `Direction::is_rtl` is usually shorter.

#### Keep typed text in fields without a value

_Owner:_ Ifiok Jr. · _Introduced in:_ [5004cec](https://github.com/leptoskit/leptoskit/commit/5004cec9aaf6ca6a67c57167e1bd0648abc49f79)

A text field that you give no `value` now keeps what the person types on every platform. Before, it lost each letter on the web, in the terminal, and on Linux and Windows as soon as the app redrew the screen, for example to show how many letters were typed. Generated iOS, Android, and macOS apps lost the text when anything else about the field changed.

A field with a `value` works as before: it goes back to the value you render. When you take the value away, the field empties once and then belongs to the person typing in it.

`NumberInput` now takes typed numbers in the terminal, where only the Up and Down keys worked, and it shows its value and reports changes on Windows, where it did neither. `NativeKind::is_text_field` tells a backend which kinds a person types into.

On HarmonyOS, submitting a field without a `value` now sends the text in it instead of nothing.

Backends can ask `NativeProps::field_text` and `NativeProps::field_text_after` what to write into a field.

#### Half-ticked checkboxes on every platform

_Owner:_ Ifiok Jr. · _Introduced in:_ [70c6bd8](https://github.com/leptoskit/leptoskit/commit/70c6bd8a03da315e669f8554cd0fb0089a6f2ea1)

`Checkbox(false).indeterminate(true)` stands for several other boxes of which some are ticked. Only the web and Linux showed it. Now every platform does, and its screen reader says that the box is mixed. A press proposes the opposite of the box's own value, as on the web.

VoiceOver on iOS also says it in the user's language for a control you drew yourself with `aria_checked` or `aria_pressed`, where it read the English word "mixed".

TalkBack has no word of its own for such a box and called it "not checked". It now says "Partially checked", or what the app puts in the new `partially_checked` of `ComponentLabels`.

- **VoiceOver goes through a scrolled page in order.** On iOS, swiping through a page that was scrolled part of the way jumped to the tab bar in the middle of it, and stuck at the page's last element. VoiceOver now goes through all of a `ScrollView` before what is around it. _Owner:_ Ifiok Jr. · _Introduced in:_ [2b856dc](https://github.com/leptoskit/leptoskit/commit/2b856dc24a96010870be973f105f75841f847dad)
- **Show digits for a number field on phones.** A `NumberInput` brought up the keyboard with letters on iOS and Android unless the app chose another. It now shows digits, a decimal separator and a minus sign, as `<input type="number">` does in a phone's browser. On Android, letters of a hardware keyboard no longer get into it, and `Keyboard::Date` and `Keyboard::Time` bring up digits too. _Owner:_ Ifiok Jr. · _Introduced in:_ [1cab086](https://github.com/leptoskit/leptoskit/commit/1cab086e0cbbb816d1be1adadfa9a0c43ca0c7b4)

#### One rule for what screen readers announce

_Owner:_ Ifiok Jr. · _Introduced in:_ [a50752a](https://github.com/leptoskit/leptoskit/commit/a50752ad5444edebd5f3925b7f2c27e38d57eb82)

A polite live region, such as `Status`, no longer reads itself out on iOS and macOS just because its screen opens. It speaks when its text changes, as it already did on Linux and the web. To announce something new, keep the region on the screen and change its text.

An `Alert` is announced as soon as it appears. In apps that use `leptoskit_appkit` or `leptoskit_windows`, which includes generated Windows apps, it was silent until its text changed.

#### Slim native host features, linker flags, and size profiles

_Owner:_ Ifiok Jr. · _Introduced in:_ [c4b660e](https://github.com/leptoskit/leptoskit/commit/c4b660e3ecac9dcd9b54d440a2a2a7fbd8c49dd9)

- Generate native host manifests with `leptoskit_bridge_ffi`'s slim `app-core` feature and enable `updates`, `codepush-http`, `dev-reload`, `detailed-errors`, and `rive` only when the app or build mode requires them.
- Gate desktop runner `dev-reload` and `rive` hooks behind optional features and drop unused `codepush-http` from TUI runners; apply `bundle.optimize` release profiles to Linux, Windows, and TUI desktop runners too.
- Disable default `wat` and `detailed-errors` features on `leptoskit_wasm` in the `leptoskit` facade crate.
- Gate the full Rust widget backends in `leptoskit_appkit` and `leptoskit_uikit` behind a default `backend` feature so `leptoskit_bridge_ffi` only compiles `AppKitTextMeasurer` and `UIKitTextMeasurer` for generated macOS and iOS apps.
- Add `strip = "symbols"` and `opt-level = 3` overrides for hot runtime crates (`wasmi`, `wasmi_core`, `wasmi_ir`, `leptoskit_yoga`, `leptoskit_native`) in `HOST_SMALLEST_PROFILE`.
- Add `-fvisibility=hidden -fvisibility-inlines-hidden -Wl,--exclude-libs,ALL -Wl,--icf=safe` to Android CMake builds and Swift `-Osize` + whole-module optimization + Clang `-Os` to Apple Release builds.

#### iOS: suggestions lie on the page, and fields say more

_Owner:_ Ifiok Jr. · _Introduced in:_ [94bc6df](https://github.com/leptoskit/leptoskit/commit/94bc6df52351acc79efe6122638d27a425693e71)

In generated iOS apps, a popover that leaves the keyboard with its field, such as the list of a `ComboBox`, now lies on the page under the field. iOS showed it over the whole screen before: VoiceOver left the keyboard after each letter that opened it and couldn't go back to the field, and the list could sit behind the keyboard. It now takes the side of the field that has room, scrolls when it is longer than that, and follows the field when the page scrolls.

`Element::focus_on` takes VoiceOver along to a text field, so a form can lead a person to what is wrong in it. Only the keyboard went there before. A `ColorPicker` is called what the app calls it instead of "Color", and the placeholder of an empty `TextArea` is read with the field instead of after it.

After a press on a radio button, a tab or a segment, VoiceOver says that it is the selected one now, as it does in Apple's own apps.

An empty landmark, such as the place toasts appear in, no longer hides the page behind it from VoiceOver.

#### Popovers and fields on the direct iOS host

_Owner:_ Ifiok Jr. · _Introduced in:_ [42a6bbf](https://github.com/leptoskit/leptoskit/commit/42a6bbf0db010419c16c33e61f8697a46e1c4c95)

Apps that host `leptoskit_uikit` themselves had some faults the generated iOS app did not, or no longer has.

- A `Popover` closed by itself whenever assistive technology read the screen. Now only a touch outside, Escape or the VoiceOver escape gesture asks to close it.
- A `Modal` that opened as a `Popover` closed could stay off the screen. It now waits until the other one is gone. An overlay closed while it is still opening goes away.
- A `Popover` takes the other side of its anchor when only that one has room for it, as above a field that the on-screen keyboard has come up to.
- When an overlay closes, focus goes back to the text field that had it.
- The caret stays at the text being typed when the app replaces the text of a `TextInput` or `TextArea`.

- **An image keeps its role on the direct iOS host.** In a Rust app that hosts `leptoskit_uikit` itself, the role an app gives an `Image`, such as `Role::Link`, was ignored, and VoiceOver still called it an image. The role now counts, as in a generated app. _Owner:_ Ifiok Jr. · _Introduced in:_ [de4ce18](https://github.com/leptoskit/leptoskit/commit/de4ce18dcf77b1da616847515873c1fcb0d3d985)

#### Lead VoiceOver back when an overlay closes

_Owner:_ Ifiok Jr. · _Introduced in:_ [f0b4fe8](https://github.com/leptoskit/leptoskit/commit/f0b4fe8ec48cbcba0943f5118d23251e84cdf5bc)

On iOS VoiceOver started again at the top of the page after a dialog, a sheet, a menu or a popover had closed. It goes back to the control that opened it now, unless the app sends it somewhere else, as it does with a new page or `Element::focus_on`.

- In a dialog that opens on one of its buttons VoiceOver starts at the title, as in the alerts of the system. It said the name of the button and nothing of the question.
- A `Tooltip` lies on the page and is read out once. It was a popover that VoiceOver moved into, with the rest of the page out of reach.
- A sheet keeps clear of a camera on one side of the screen, as on a folded iPhone Duo.
- An overlay that opens again starts where it did the first time, and not where VoiceOver was when it closed.

- **VoiceOver finds what a press just opened.** After a press opened a part of a page on iOS, VoiceOver's next swipe passed over it, because it still knew the page as it was. It is told now when something comes or goes. A slider says "40" and no longer "40.0". In a generated app, pages also stay clear of the camera on a phone held sideways, and of the clock on a folded iPhone Duo. _Owner:_ Ifiok Jr. · _Introduced in:_ [6be7275](https://github.com/leptoskit/leptoskit/commit/6be7275d23e138a88eee9311b5cbd1072310a8da)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_uikit` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Float controls on glass

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1345](https://github.com/leptoskit/leptoskit/pull/1345) · _Closed issues:_ [#1305](https://github.com/leptoskit/leptoskit/issues/1305)

`Element::backdrop(Backdrop::glass())` shows a material behind an element's content: what is behind it, blurred and brightened, for toolbars, sidebars, and floating buttons. On the web it is a CSS `backdrop-filter`; on macOS 26 and iOS 26 it is the system's Liquid Glass (`NSGlassEffectView`, `UIGlassEffect`), in the backdrop's style and tint and rounded like the element; earlier macOS and iOS get the system's blur material. Other platforms draw only the element's background for now. `Backdrop::clear()` blurs less, and `.blur`, `.saturation`, and `.tint` tune either.

`leptoskit_skribble` adds `WiredGlass`, skribble's hand-drawn glass: a frosted pane on a backdrop with a rough ink rim and two brush-stroke glints, in `GlassVariant::Regular`, `Clear`, `Tinted`, or `Prominent` for the one loud action. Leave `corner_radius` unset for a capsule bar or button, or set it for a panel such as a sidebar.

On macOS, a `rounded-full` view (a capsule button or chip) no longer vanishes: AppKit now keeps the corner radius to half the view's shorter side, as UIKit already did, because a masked layer with a larger radius draws nothing.

### Fixes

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

#### Add cross-platform `Select` component with optgroups

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1255](https://github.com/leptoskit/leptoskit/pull/1255) · _Closed issues:_ [#763](https://github.com/leptoskit/leptoskit/issues/763)

Adds a first-class `Select()` (`NativeKind::Select`) dropdown/picker control and `SelectOption`:

- Builders: `Select()`, `.option(value, label)`, `.option_item(SelectOption::new(v, l).group(...).disabled(...))`, `.options(...)`, `.multiple(bool)`, alongside `.name(...)`, `.value(...)`, `.placeholder(...)`, `.required(...)`, and `.on_change(...)`.
- Web (`leptoskit_web`): renders native `<select>` with `<option>`, `<optgroup>`, `<label for>` auto-wiring, live `HtmlSelectElement.value` syncing, and controlled `"change"` event dispatch (supporting both JS-enhanced reactive selection and no-JS SSR form submission).
- Terminal (`leptoskit_tui`): keyboard-focusable selector rendering `[ selected v ]` with Up/Down/Left/Right/Enter/Space and click option cycling.
- Wired across wire ABI (code 28), native backends, and Swift/Kotlin bridge renderers.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### CanvistEditor: a place for a canvist text editor

_Owner:_ Ifiok Jr. · _Introduced in:_ [5c71502](https://github.com/leptoskit/leptoskit/commit/5c71502b830239c1bcbf9301497142aa2003aa9a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`CanvistEditor(id)` is a new element, with its own `NativeKind::CanvistEditor`, that marks where a [canvist](https://github.com/canvist/canvist) text editor shows. The app owns the editor through a state handle and gives the element the handle's id, so the document never travels through props. `placeholder`, `read_only`, and an accessible label work as on a `TextArea`, and the element must have a name like any text field.

This change adds only the place. On the web the element renders an empty `<div data-lk-canvist-editor="id">` that the editor's host looks for, and a server-rendered page names the browser's own editor on it when it hydrates; the host is the experimental, unpublished `leptoskit_canvist` crate, and the `leptoskit` component that joins the two comes next. macOS, iOS, Android, Linux, and Windows show an empty view, the terminal a dim block, and the watch surfaces refuse the element. The Swift and Kotlin renderers that generated apps use show an empty view too; the Swift ones used to stop on a kind they did not know.

The wire name is `canvist_editor`, appended last in the wire kind table, so existing codes keep their meaning.

#### Date and time fields on `TextInput`

_Owner:_ Ifiok Jr. · _Introduced in:_ [bbc40cd](https://github.com/leptoskit/leptoskit/commit/bbc40cd01577edbdf282bacbda927be4835fdcd2)

`Keyboard` gains `Date`, `Time`, and `DateTime`, which make a `TextInput` a date or time field without hand-written JavaScript. Its value is the ISO 8601 text a browser's own picker produces: `YYYY-MM-DD`, `HH:MM`, or `YYYY-MM-DDTHH:MM`, with no offset or time zone. `Element::min` and `Element::max` bound it in the same format, `NativeProps::min` and `NativeProps::max` read the bounds back, and `Keyboard::check` checks a value against the format, the calendar, and the bounds, answering a `DateTimeError` (`Empty`, `Malformed`, `BeforeMin`, or `AfterMax`).

The web renders `<input type="date">`, `type="time"`, or `type="datetime-local"` with `min` and `max`. Every other platform has no picker yet and shows a text field with the format as its placeholder, which `Element::keyboard` sets when the field has none: iOS (UIKit and the Swift renderer) offers its numbers-and-punctuation keyboard, the terminal takes only digits and the format's separators up to its length, and Android, macOS, Windows, and GTK take any text. No native platform enforces the bounds. Matching on `Keyboard` now needs arms for the three new kinds.

#### Move keyboard focus once with `FocusRequest`

_Owner:_ Ifiok Jr. · _Introduced in:_ [f9752b8](https://github.com/leptoskit/leptoskit/commit/f9752b87d178230e24d89cb8df527e6f7e9518b6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`FocusRequest::new()` makes a `Copy` handle. Give it to a widget with `focus_on(request)` and call `request()` from any handler: focus moves to that widget once, after the screen next updates, and later updates leave focus where the person has since put it. Use it to land in the code field after a code is sent, to return to the button that opened a menu, or to put a screen reader on an error summary. `focused(true)` is unchanged and still suits a widget that should always hold focus.

It works on every backend: `focus()` on the web (text and containers get `tabindex="-1"` so they can take it), the focus ring in the terminal, `grab_focus` on GTK, first responder on macOS and iOS, `SetFocus` on Windows and `requestFocus` on Android. Where a platform has no keyboard focus for a widget, iOS and Android move the VoiceOver or TalkBack cursor instead, and macOS and Windows leave focus alone. On macOS, Windows, iOS and Android the widget does not hear a `Focus` event for a requested move.

Renderer authors: `NativeProps` gains `focus_request`. `NativeSurface` sends it only with the commit that makes a new request, so a backend focuses `MutationList::focus_target()` after applying a batch and keeps no state.

#### An app's own fonts on every platform

_Owner:_ Ifiok Jr. · _Introduced in:_ [b4744bd](https://github.com/leptoskit/leptoskit/commit/b4744bd432011c953a8a1a932f3306b270eed0ef) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Declare the typefaces an app bundles once, in `leptoskit.toml`, and choose one with the class the web already uses:

```toml
[theme.fonts.hand]
family = "Skribble Noto Sketch"
faces = [
	{ file = "fonts/NotoSketch-Regular.ttf" },
	{ file = "fonts/NotoSketch-Bold.ttf", weight = 700 },
	{ file = "fonts/NotoSketch-Italic.ttf", style = "italic" },
]

[theme.fonts.display]
faces = [{ file = "fonts/Recursive.ttf", weight = [300, 1000] }]
```

`font-[var(--hand)]` now draws the family on the web, iOS, Android, and macOS, and every text inside the element inherits it. Faces are matched by weight and style as `@font-face` rules are, a variable face draws the weight asked for on its `wght` axis, and layout measures each label in the face that draws it.

- The build checks every declared file and stops with an error naming the `[theme.fonts]` entry and the path it looked at when a file is missing or isn't a TrueType or OpenType font.
- Native builds write `fonts.json` beside the app bundle; the generated iOS, Android, and macOS hosts register the files before their first layout. The web build writes and links `leptoskit-fonts.css`.
- `leptoskit_native::fonts` holds the manifest, the face selection, and `install` for hosts written in Rust; `NativeProps::font_family` and `TextStyle::{italic, face}` carry the choice to measurement and drawing. `font-sans`, `font-serif`, and `font-mono` now return to the system font on native platforms.
- The AppKit and UIKit backends draw and measure declared faces once installed. The host text measurer's C ABI gains the face to measure in, and `lk_fonts_install` and `lk_fonts_select` let Swift and Kotlin hosts install the manifest and choose faces exactly as layout does.
- Windows, Linux, HarmonyOS, watchOS, the terminal, and the Rust `leptoskit_android` backend still draw the system font.

#### iOS presents Modal as a sheet and Popover as a popover

_Owner:_ Ifiok Jr. · _Introduced in:_ [9055533](https://github.com/leptoskit/leptoskit/commit/905553347de313983dc7fadd12b419d286dabe38) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

On iOS a `Modal` is now a form sheet: it dims the screen, keeps touches and VoiceOver to itself, and gives focus back when it closes. A `Popover` is a system popover pointing at its anchor, on an iPhone as well as an iPad. A swipe down on the sheet, a press outside the popover, Escape on a hardware keyboard and the VoiceOver escape gesture all ask to dismiss, and the overlay stays until your `open` signal closes it. `initial_focus` raises the keyboard for a field and moves the VoiceOver cursor for anything else. This holds for generated iOS apps (the Swift renderer) and for Rust hosts on `UIKitBackend`.

What differs from the web: a sheet is as large as what the modal holds on an iPad and as wide as the screen on an iPhone, and the modal's own background is not drawn; and a popover is centred on its anchor, so `placement` picks above or below only.

`UIKitBackend` gains `overlay_shown`, `overlay_controller`, `perform_dismiss` and `present_overlays`. A controller that mounts the tree itself calls `present_overlays` from `viewDidAppear:`; `UIKitHost` does so already. Generated iOS projects ship one more Swift file, `MobileOverlayView.swift`.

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

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_uikit: the iOS backend

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_uikit` is the iOS backend: it renders shared leptoskit components as real UIKit views and controls, such as `UISwitch`, `UISlider`, `UIProgressView`, and secure text fields for password inputs, and measures text with Core Text.

It draws every component when you host screens with `UIKitHost` in your own app, which keeps the layout inside a view controller and reports rotation and safe-area insets. The app generated by `leptoskit build` does not use it yet: that app draws ten components through its own Swift renderer. iOS 15 is the minimum, and images load from local files and app bundle resources, not web URLs.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
- **Use Objective-C message forwarding for UIKit text input traits so debug builds can create text and password fields without crashing.** _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #516](https://github.com/leptoskit/leptoskit/pull/516)
