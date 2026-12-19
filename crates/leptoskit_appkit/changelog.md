# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-19)

### Fixes

#### Slim native host features, linker flags, and size profiles

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1480](https://github.com/leptoskit/leptoskit/pull/1480)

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
