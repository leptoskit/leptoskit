# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_appkit` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Tell VoiceOver about roles and states

_Owner:_ Ifiok Jr. · _Introduced in:_ [a7fe3a9](https://github.com/leptoskit/leptoskit/commit/a7fe3a94b3a079594f25269599e30cbed4f9cbf1)

In a generated macOS or iOS app, VoiceOver now hears the role, states, description, and value text you declare with ARIA: headings, links, tabs, toggle buttons, custom checkboxes and switches, selected and expanded items, dialogs, lists, and landmarks. `Status` and `Alert` announce their changes.

A named view that holds other elements stays a group you can move into, so its contents are no longer hidden from VoiceOver. A named link or picture reads as one item. An `Image` with a description is found on iOS, and one without is skipped.

Apps built on the `leptoskit_appkit` and `leptoskit_uikit` backends get the same. A checkbox on iOS says "on" and "off" as a switch does, and a radio button says that it is selected.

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

#### `ComboBox` works on every native platform

_Owner:_ Ifiok Jr. · _Introduced in:_ [0a48ef3](https://github.com/leptoskit/leptoskit/commit/0a48ef3e77c3a9b5eb8b3e04413dfad5f22c3a58)

An option of a `ComboBox` could not be picked with a mouse or a finger in a native app, only with the keyboard. It can now.

The list also took the keyboard away from its field on Windows and Android. On Windows it closed as soon as it opened, and on Android the field could not be typed in while it showed. On Linux the field selected its text when the list opened, so the second letter typed replaced the first. Typing now goes on while the list is open, and the arrow keys, Enter and Escape work, on iOS and Android with a keyboard connected.

This holds for any `Popover` whose `initial_focus` names an element outside it: focus stays with that element. A press elsewhere still asks to close it, and so does going to another app on Windows and the Back gesture on Android.

On Linux, under X11 without a compositing window manager, a press in any `Popover` could go to what was behind it, so menus could not be clicked either. That is fixed too.

In generated iPhone and iPad apps, an open `Popover` closed by itself when accessibility software read the screen. It now closes only after a touch outside. A list under a field low on the screen opens above it when the on-screen keyboard leaves no room below.

When a menu closes, focus goes back to its button in generated Mac, iPhone and iPad apps too, and a field that gets focus back on the Mac keeps its caret rather than selecting its text.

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

- **Tab passes over the scroll bars on a Mac.** With Keyboard Navigation on, AppKit counts a scroll view's bars among the controls that Tab goes to. In a LeptosKit app the way from the last control of a page to the tabs below it went over "vertical scroll bar" and "horizontal scroll bar". They no longer take the keyboard. A page still scrolls to the control that does. _Owner:_ Ifiok Jr. · _Introduced in:_ [7837d77](https://github.com/leptoskit/leptoskit/commit/7837d77e6aedef581872794a57ed76b152cc6c7c)

#### The caret stays while typing on a Mac

_Owner:_ Ifiok Jr. · _Introduced in:_ [4818358](https://github.com/leptoskit/leptoskit/commit/48183589ff19d01ea792573aec792ce2b438f368)

On macOS the caret of a `TextArea` jumped to the end when the app replaced its text, and that of a `TextInput` kept its old distance from the start, so typing 12345 into a field that shows 12,345 gave 12,354. It now stays before the same text as it was, or as far along as the new text reaches, as on every other platform.

In a Rust app that hosts `leptoskit_appkit` itself, the keyboard also goes back to what had it when a `Popover` closes, and a text field gets its caret back with it.

#### Say what a described control is on a Mac

_Owner:_ Ifiok Jr. · _Introduced in:_ [bbbcf5e](https://github.com/leptoskit/leptoskit/commit/bbbcf5ef756c813ed2cc005361b3282c063db3e6)

VoiceOver said only the name of a button, field, drop-down or radio button in a generated Mac app once the app said anything more about it, such as a description, an error, or that it is required. "Country" came without "pop up button", and "Seats" without "edit text" or its value. It now says what the control is, as it does for one without a description.

`aria_hidden` had no effect on most of AppKit's controls and on pictures: VoiceOver stopped at a decorative picture without a word. They are left out now, in direct AppKit hosts too.

A `TextArea` gives its name, description and placeholder to the text that takes the keyboard. They were on the scroll view around it, so VoiceOver didn't say them when Tab came to the text.

- **Read a hint out on macOS when it opens.** A `Tooltip` that opened on macOS was silent for a person with VoiceOver: nothing in a hint takes focus, so VoiceOver never came to its words. It now says them when the hint opens, as the screen readers on iOS, Android, Windows and Linux do. _Owner:_ Ifiok Jr. · _Introduced in:_ [d208bea](https://github.com/leptoskit/leptoskit/commit/d208beab6f2f62b3c7cda1225a6d9f1962ea250d)
- **Open context menus in Mac windows behind another.** Up to macOS 26, a right click on a widget with `on_context_menu` did nothing while its window didn't have the keyboard, such as when another app was in front. Other apps open their menus there, and LeptosKit apps do now. _Owner:_ Ifiok Jr. · _Introduced in:_ [a0c5e29](https://github.com/leptoskit/leptoskit/commit/a0c5e29f7bdd6d69a09ab742d9b42260d0caa9e4)

#### Leave room for scroll bars on a Mac with a mouse

_Owner:_ Ifiok Jr. · _Introduced in:_ [684c373](https://github.com/leptoskit/leptoskit/commit/684c37351c27d336797be3202c6b4428627b1705)

With a mouse, or with "Show scroll bars: Always" in System Settings, macOS puts a bar beside the content instead of over it. A page was laid out as if the bar weren't there, so it covered the right edge, and a second bar came up below for what was hidden. Generated Mac apps also showed empty bars around everything that could scroll.

The layout now leaves the bar's width free while there is more content than fits, as a browser does. A generated app follows the setting while it runs, such as when a mouse is plugged in. A bar without anything to scroll is hidden.

`HeadlessBackend::set_scroll_bar_width`, `NativeSurface::scroll_bars_changed` and `lk_app_set_scroll_bar_width` are new, for hosts that draw the widgets themselves.

- **Say a slider's number on the Mac.** VoiceOver said how far along a slider was, such as "25%" for 3 days of 1 to 9. It now says the number, as on every other platform, or the words of `aria_value_text`. _Owner:_ Ifiok Jr. · _Introduced in:_ [8d9d8a4](https://github.com/leptoskit/leptoskit/commit/8d9d8a4b7cedbab5ebf296119a6af32498df3f10)
- **Reach views that come later with Tab on macOS.** AppKit works out where the Tab key goes once, as a window opens. In a Mac app everything the app showed after that, such as the next page, a field that a choice brings up, or a dialog's changed content, could be out of the keyboard's reach. The order now follows what the window shows. _Owner:_ Ifiok Jr. · _Introduced in:_ [1061200](https://github.com/leptoskit/leptoskit/commit/106120008e3e5f65eaa736b2a1d9a6c73d42e602)
- **Leave a text area with Tab on macOS.** Tab in a `TextArea` of a Mac app typed a tab character, so the keyboard couldn't get past the field with the keys that work everywhere else. Tab now goes to the next control and Shift+Tab to the one before, as on the web, Linux and Windows. Option+Tab still types a tab. _Owner:_ Ifiok Jr. · _Introduced in:_ [e1c4003](https://github.com/leptoskit/leptoskit/commit/e1c400340a7e454893013632c5fe66dafa403f4f)

#### One rule for what screen readers announce

_Owner:_ Ifiok Jr. · _Introduced in:_ [a50752a](https://github.com/leptoskit/leptoskit/commit/a50752ad5444edebd5f3925b7f2c27e38d57eb82)

A polite live region, such as `Status`, no longer reads itself out on iOS and macOS just because its screen opens. It speaks when its text changes, as it already did on Linux and the web. To announce something new, keep the region on the screen and change its text.

An `Alert` is announced as soon as it appears. In apps that use `leptoskit_appkit` or `leptoskit_windows`, which includes generated Windows apps, it was silent until its text changed.

#### Readable plain controls on the Mac

_Owner:_ Ifiok Jr. · _Introduced in:_ [04502f9](https://github.com/leptoskit/leptoskit/commit/04502f9e9e308c506e749929107bf032d21dbf53)

A `TextInput`, `TextArea` or `Button` without a background of its own took the text color of the page but kept the fill of the system's theme. On a dark page under the light theme that was white text on white. On macOS such a control now takes the theme that suits its text: the dark one for light text, and the light one for dark text. A color that shows on either changes nothing. The color of selected text follows too, also in a field that has a background. A plain `Button` of a generated Mac app now shows its title in the app's text color.

In a Rust app that hosts `leptoskit_android` itself, the fill of a plain `Button` suits its text in the same way.

On iPhone and iPad the text cursor now stays in place when the app replaces a letter and its separate accent with one accented letter, or the other way round.

#### Slim native host features, linker flags, and size profiles

_Owner:_ Ifiok Jr. · _Introduced in:_ [c4b660e](https://github.com/leptoskit/leptoskit/commit/c4b660e3ecac9dcd9b54d440a2a2a7fbd8c49dd9)

- Generate native host manifests with `leptoskit_bridge_ffi`'s slim `app-core` feature and enable `updates`, `codepush-http`, `dev-reload`, `detailed-errors`, and `rive` only when the app or build mode requires them.
- Gate desktop runner `dev-reload` and `rive` hooks behind optional features and drop unused `codepush-http` from TUI runners; apply `bundle.optimize` release profiles to Linux, Windows, and TUI desktop runners too.
- Disable default `wat` and `detailed-errors` features on `leptoskit_wasm` in the `leptoskit` facade crate.
- Gate the full Rust widget backends in `leptoskit_appkit` and `leptoskit_uikit` behind a default `backend` feature so `leptoskit_bridge_ffi` only compiles `AppKitTextMeasurer` and `UIKitTextMeasurer` for generated macOS and iOS apps.
- Add `strip = "symbols"` and `opt-level = 3` overrides for hot runtime crates (`wasmi`, `wasmi_core`, `wasmi_ir`, `leptoskit_yoga`, `leptoskit_native`) in `HOST_SMALLEST_PROFILE`.
- Add `-fvisibility=hidden -fvisibility-inlines-hidden -Wl,--exclude-libs,ALL -Wl,--icf=safe` to Android CMake builds and Swift `-Osize` + whole-module optimization + Clang `-Os` to Apple Release builds.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_appkit` was updated to 0.5.1 as part of group `release`.**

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

#### Draw focus by hand on Skribble controls

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1187](https://github.com/leptoskit/leptoskit/pull/1187)

A focused Skribble control now shows focus by redrawing its own hand-drawn outline in the focus colour with a heavier stroke, and no platform focus ring appears on it. Before, a focused `WiredInput` on macOS showed AppKit's crisp blue rounded ring around the real text field, inset inside the pen-drawn frame and over a bezelled fill of its own, so the field read as a box inside a box; browsers drew their outline the same way.

- `WiredInput` redraws its frame while the field holds focus. `WiredButton`, `WiredCheckbox`, `WiredRadio`, `WiredSwitch`, the map's zoom buttons and pressable pins redraw their outline after keyboard navigation and not after a click, as the web's `:focus-visible` does. Each takes a `focus` tone; the default, `focus::FOCUS`, is a blue ballpoint that keeps 3:1 against the paper in light and dark, drawn at twice the theme's line (at least 3 points). On a filled control the outline is drawn over a band of paper, so it stands apart from a fill close to the pen. The outline covers the control like its border does, so focus moves nothing.
- `leptoskit_skribble::focus` holds the rule and `FocusOutline`, which a control you draw yourself uses to follow it: put `indicator()` after the border and pass the focusable element through `control()`.
- `Element::draws_own_focus` says the app draws a control's focus indicator, so the platform draws none: the web sets `outline: none`, macOS turns off the field's or button's focus ring, iOS sets a focus effect that draws nothing, and Android turns off the default focus highlight. `Element::focus_indicator` marks the drawn indicator; the web shows it only while focus is inside its frame (`FocusIndicator::WhileFocused`) or the control has keyboard focus (`FocusIndicator::WhileFocusVisible`).
- The generated macOS app draws no bezel or fill of its own inside a text field the app paints (a background, border, or corners), as the AppKit backend and text areas already did, and reports focus when a field gains it rather than at the first keystroke.
- The AppKit backend turns a painted field's focus ring off only when the app draws its own, so a painted field without a drawn indicator keeps the system ring.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### CanvistEditor: a place for a canvist text editor

_Owner:_ Ifiok Jr. · _Introduced in:_ [5c71502](https://github.com/leptoskit/leptoskit/commit/5c71502b830239c1bcbf9301497142aa2003aa9a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`CanvistEditor(id)` is a new element, with its own `NativeKind::CanvistEditor`, that marks where a [canvist](https://github.com/canvist/canvist) text editor shows. The app owns the editor through a state handle and gives the element the handle's id, so the document never travels through props. `placeholder`, `read_only`, and an accessible label work as on a `TextArea`, and the element must have a name like any text field.

This change adds only the place. On the web the element renders an empty `<div data-lk-canvist-editor="id">` that the editor's host looks for, and a server-rendered page names the browser's own editor on it when it hydrates; the host is the experimental, unpublished `leptoskit_canvist` crate, and the `leptoskit` component that joins the two comes next. macOS, iOS, Android, Linux, and Windows show an empty view, the terminal a dim block, and the watch surfaces refuse the element. The Swift and Kotlin renderers that generated apps use show an empty view too; the Swift ones used to stop on a kind they did not know.

The wire name is `canvist_editor`, appended last in the wire kind table, so existing codes keep their meaning.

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

#### macOS shows Modal as a sheet and Popover as NSPopover

_Owner:_ Ifiok Jr. · _Introduced in:_ [4cba9d4](https://github.com/leptoskit/leptoskit/commit/4cba9d4cc9bafbfdd824dfca3ce310b3ad3cda0d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

On macOS a `Modal` is now a sheet on the app's window: it dims the window, keeps clicks and the keyboard to itself, and gives focus back when it closes. A `Popover` is an `NSPopover` pointing at its anchor. Escape asks to dismiss either one, and a press outside asks to dismiss a popover. `initial_focus` moves focus into the overlay when it opens. This holds for generated macOS apps (the Swift renderer) and for Rust hosts on `AppKitBackend`.

What differs from the web: a sheet is as large as what the modal holds and the modal's own background is not drawn; a sheet has no outside to press; and a popover is centred on its anchor, so `placement` picks above or below only.

`AppKitBackend` gains `overlay_shown`, `overlay_window` and `perform_dismiss`, and `open_window` shows overlays that were already open. Generated macOS projects ship one more Swift file, `MacOverlayView.swift`.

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

#### leptoskit_appkit: the macOS backend

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_appkit` is the macOS backend: it applies leptoskit mutation batches to real `NSView`s, from labels and buttons to `NSSecureTextField` password fields, sliders, and scroll views, and measures text with AppKit's own fonts.

A `NativeSurface` built on `AppKitBackend` renders the same tree the web build renders as DOM, and `snapshot_png` draws it offscreen without a window. AppKit is the reference backend that the others follow, and it draws every built-in component. The `macos` feature brings it in, but the macOS app `leptoskit new` generates still draws through a smaller Swift renderer, which covers ten components so far. On other platforms the crate compiles to an empty library.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
