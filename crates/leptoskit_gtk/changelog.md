# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-19)

### Fixes

#### Shrink Element, NativeProps, WireNode, and VNode layouts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1483](https://github.com/leptoskit/leptoskit/pull/1483)

- Expose `leptoskit_yoga::Style::DEFAULT` and introduce `leptoskit_native::LayoutStyle` (`Option<Box<Style>>`, 1 word) for `Element.style` and `WireNode.style`, eliminating ~256 bytes of inline default-style traffic on every declarative node and making default checks/equality O(1).
- Move 9 cold/large fields (`source`, `accessibility_label`, `aria`, `id`, `border_width`, `border_color`, `opacity`, `line_height`, `font_family`) from `NativeProps` into `RareProps` (still accessible by name via `Deref`/`DerefMut` and serialized identically on the wire), preserving `LogBudget`'s O(1) fast path for ARIA rows.
- Box cold `Element` interactive metadata (`handlers`, `gesture`, `bindings`, `region`) into `ElementExtras` and simplify `Element::owns_nothing`, cutting `Element` by ~3.6× on 64-bit (~4.2× on `wasm32`) and cutting Wasmtime AOT guest instruction counts by ~50% and `native.build-1000` by 67% (3× faster).
- Box `VNode::Island(Box<VIsland>)` in `leptoskit_web` (cutting `VNode` from 112 B to 32 B on 64-bit), outline generic UI kit builders in `components/kit.rs`, and add unit tests locking in `Element`, `NativeProps`, `LayoutStyle`, and `VNode` size bounds.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_gtk` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Fixes

#### Animate scroll offsets on GTK

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

A scroll offset marked `animated` jumped to its place at once on Linux, since GTK animates no scroll of its own. It now moves there over a quarter second, easing out, as Android's `smoothScrollTo` and UIKit's animated `setContentOffset` do, and the scroll view reports each offset it passes as the person's own scrolling would. A later offset, or the person scrolling, stops the animation where it is.

The arena's `busy` scenario, which blocks app logic while the platform animates a scroll, measured nothing on Linux before: the scroll ended within one frame, before the first block.

#### Draw the text layout Yoga already measured

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

Yoga measured each text by shaping it in a Pango layout, and the text widget then shaped the same text again in a layout of its own to draw it. On the GTK thread the measurer now shapes with the Pango contexts GTK draws with and keeps each layout until the commit after next, and the text widget draws the one measured for its text, font, and direction when that layout breaks the text into the lines its own width would. A layout kept at a wider width puts a centered or right-aligned line elsewhere, so the widget places a single such line where Pango would at its own width, and lays a paragraph aligned so out again.

Measurement also uses the italic face when a node sets `italic`, as drawing already did.

With 1,000 cards in the arena under callgrind, mounting, updating, and clearing them five times went from 8.9 to 7.8 billion instructions. The gallery draws the same pixels.

#### Draw only the rows a GTK scroll view shows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

GTK draws every child a widget hands it, and its Cairo renderer has no culling, so a scroll view over a thousand cards drew the text of all thousand to show the twenty in view, on every frame it painted. A scroll view's content, and any frame inside it with sixteen or more children, now draws only the children within half a page of what the viewport shows, and draws again whenever the viewport scrolls or its content changes size.

With 1,000 cards in the arena, mounting, updating and clearing them five times took 18% fewer instructions, and drawing them 92% fewer. A screen capture of the arena's fast autoscroll shows every row drawn in every frame.

#### Make fewer GTK objects for each node

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

Every node made a frame for children and a stylesheet, whether it used them or not. Only views, pressables, and scroll views show a children frame, and only controls that set a font or theme chrome need a stylesheet, so the rest now make neither until something asks for it.

A view also no longer gets a stylesheet for its text color. The surface already copies a view's color and font to every element inside it, so the stylesheet repeated what each child already had, and each one cost a style cascade that GTK searched again whenever another was dropped. A view that a plugin fills keeps its stylesheet, since the plugin's own GTK widgets inherit color only through CSS.

With 1,000 cards in the arena under callgrind, mounting, updating, and clearing them five times went from 10.1 to 8.9 billion instructions.

- **Give GTK text and plain views no stylesheet of their own.** Every control got a stylesheet of its own, and GTK keeps a style cascade for each, parses each stylesheet, and searches every other cascade's signal handlers when one is dropped. Text now sets its font and color itself, and a plain view gets a stylesheet only when it has a color for the text inside to inherit. The backend also hashes node ids with a multiply-rotate hash instead of `SipHash`, and inserting a child no longer copies its siblings' ids. Mounting 1,000 cards in the arena under Xvfb now runs 10.1 billion instructions, against 59.8 billion before these GTK changes, and creating them takes about 160 ms, against 375 ms. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

#### GTK leaves out views that only arrange children

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

A `View` with no background, border, corners, opacity, transform, clipping, accessibility or id draws nothing, yet on Linux each one was a GTK widget: created, styled, laid out and drawn. Android and iOS already leave such views out and place their children in the nearest view that draws, as React Native's view flattening does; GTK now does the same. Hit testing and events run on the surface's own tree, so they are unchanged, and the gallery renders pixel for pixel as before.

With 1,000 cards in the arena, mounting, updating and clearing them five times takes 23% fewer instructions, and creating them 30% less time under Xvfb.

`Flattener::presenting_overlays` makes a flattener for a backend that presents `Modal` and `Popover` itself: their frames are in viewport coordinates, so the containers flattened above them no longer move them.

#### Spare GTK's object system work for each widget

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

The widget classes the GTK backend defines in Rust got their own property notification hooks from the Rust bindings, and with them the object system emitted a `notify` signal for every property change, even with nothing listening. GTK changes a widget's parent, root and state several times while showing it, so each widget paid for a handful of signals nobody received. The classes now keep GTK's own hooks, and the object system skips those signals.

A frame also tells the backend it was mapped or unmapped from its own `map` and `unmap`, where before the backend connected two signal handlers to every frame and dropped them again when the frame went away.

With 1,000 cards in the arena, mounting them took 8% fewer instructions.

#### Shape short text once when measuring it on GTK

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

Pango shapes every run of a wrapping layout twice: once to find where lines break and again to place the run on its line. A label short enough for one line now gets measured without wrapping first, so Pango shapes it once, and it wraps only when it turns out wider than the space it has. Its lines and position are the same either way.

With 1,000 cards in the arena, measuring their text took 30% fewer instructions, and mounting them 5% fewer.

#### Take removed subtrees off the screen at once

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

The surface removes a subtree children first, so the backend took each frame out of its parent while that parent was still on screen: GTK unmapped and unrealized it, invalidated the parent's style and size, and a deleted frame was then made insensitive and hidden. When a parent goes in the same batch as its child, the child's frame now stays in the parent's until GTK drops the parent, which takes the whole subtree off the screen in one pass. A deleted frame that is in no tree is no longer made insensitive and hidden, since nothing draws it or sends it input, and children leave the backend's lists from the end, where removals start.

With 1,000 cards in the arena under callgrind, mounting, updating, and clearing them five times went from 7.8 to 7.4 billion instructions.

#### Restyle only the GTK widgets that changed

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

Every commit, and every event a control sent, configured every widget in the tree again. Setting a label's font, even the same one, makes GTK lay the label out again, so a commit that changed one card measured the text of every card on screen once more. The backend now configures the widgets created or given new props since the last refresh, the ones GTK mapped or unmapped, and the controls a person can change. A label gets new attributes only when its font changes.

A frame also gets its corner-radius stylesheet only once it has corners. GTK keeps a style cascade for each widget with its own stylesheet, and dropping one searches the signal handlers of all the others, so removing many widgets took time quadratic in their number.

With 1,000 cards in the arena under Xvfb, updating a hundred titles went from 183 ms to 17 ms, clearing the cards from 724 ms to 203 ms, and creating them from 375 ms to 311 ms.

#### Reuse GTK frames from deleted text and views

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

GTK spends about 50,000 instructions making a widget and dropping it again, and a list that replaces its rows or scrolls through them does both all the time. The GTK backend now keeps the frames of deleted text and plain views and gives them to the next text and views it creates, as the Android renderer already does with its labels and containers. A frame is kept only when nothing it was given outlasts the props of its next node: it has no explicit accessible role or other accessibility property, no stylesheet of its own, and no child it could not give back.

With 1,000 cards in the arena, mounting, updating and clearing them five times took 16% fewer instructions, and under Xvfb creating the cards took 59 ms and clearing them 16 ms.

- **Report the offset a GTK scroll view ends at.** A scroll view given a `scroll_offset` scrolled there, but its `Scroll` event was dropped because events are held back while a commit applies, so an app that set the offset never heard where the view ended up. The backend now reports it once the commit ends, as the event's contract says. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1188](https://github.com/leptoskit/leptoskit/pull/1188)

#### Round GTK frames from one shared stylesheet

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

A frame with rounded corners gave GTK its corner radius through a stylesheet of its own, so GTK kept a style cascade for each rounded frame. Dropping a cascade searches the signal handlers of every other one, which made removing many rounded cards take time quadratic in their number. Frames now take a class, one for each radius, from a single stylesheet on the display.

With 1,000 rounded cards in the arena, mounting them took 10% fewer instructions.

- **Measure Linux text on Pango's shared font map.** `GtkTextMeasurer` measured every label on a font map of its own, which loaded the system fonts again each time: about 1.3 ms per label with Pango 1.52, so a list that showed 100 new labels spent over 100 ms measuring them. It now measures on the calling thread's default font map, the one GTK draws labels with, at about 45 µs per label. The sizes are the same: both maps read the same fontconfig setup. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1175](https://github.com/leptoskit/leptoskit/pull/1175)

#### Make each text one GTK widget

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

A text was a frame that drew its background and border around a text widget that drew the text, so every text cost GTK two widgets. The text widget is now a frame of its own, with the `label` CSS name and role it had: it draws its background, then its text clipped to its bounds as before, then its border, and Yoga's frame places it directly.

With 1,000 cards in the arena under callgrind, mounting, updating, and clearing them five times went from 6.7 to 5.3 billion instructions. The gallery draws the same pixels, and GTK's grid layout parity check finds no mismatches.

- **Shape GTK text once, in the frame Yoga measured.** Text drew with `GtkLabel`, which measures its own size. For wrapping text its minimum width lays the text out at zero width, one shaped line per character, and GTK asks for it before every height-for-width query, so a new label was shaped about four times before it drew. Yoga has already measured the text, so text now draws with a widget that asks GTK for no size and shapes its text once, at the width it is given. It draws as the label did: the same Pango layout, alignment, and line height, in the color of a `label` CSS node, so themes still style it. The gallery's screens draw the same pixels. Creating 1,000 cards in the arena under Xvfb went from about 311 ms to 205 ms, and GTK's layout pass from a third of the work to 2%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

#### Make each view one GTK widget

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

A view was a frame that drew its background and border around a second frame that held its children, so every view cost GTK two widgets to create, style, lay out, give an accessible, and drop. The view's frame now holds its children itself, between its background and its border as before, and carries the view's accessible role and labels.

With 1,000 cards in the arena under callgrind, mounting, updating, and clearing them five times went from 7.4 to 6.7 billion instructions. The gallery draws the same pixels, and GTK's grid layout parity check finds no mismatches.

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

#### Move keyboard focus once with `FocusRequest`

_Owner:_ Ifiok Jr. · _Introduced in:_ [f9752b8](https://github.com/leptoskit/leptoskit/commit/f9752b87d178230e24d89cb8df527e6f7e9518b6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`FocusRequest::new()` makes a `Copy` handle. Give it to a widget with `focus_on(request)` and call `request()` from any handler: focus moves to that widget once, after the screen next updates, and later updates leave focus where the person has since put it. Use it to land in the code field after a code is sent, to return to the button that opened a menu, or to put a screen reader on an error summary. `focused(true)` is unchanged and still suits a widget that should always hold focus.

It works on every backend: `focus()` on the web (text and containers get `tabindex="-1"` so they can take it), the focus ring in the terminal, `grab_focus` on GTK, first responder on macOS and iOS, `SetFocus` on Windows and `requestFocus` on Android. Where a platform has no keyboard focus for a widget, iOS and Android move the VoiceOver or TalkBack cursor instead, and macOS and Windows leave focus alone. On macOS, Windows, iOS and Android the widget does not hear a `Focus` event for a requested move.

Renderer authors: `NativeProps` gains `focus_request`. `NativeSurface` sends it only with the commit that makes a new request, so a backend focuses `MutationList::focus_target()` after applying a batch and keeps no state.

- **Gestures on a view.** A view can follow a finger. `gesture(Gesture::tap())`, `pan`, `long_press`, `pinch`, `rotation`, and `fling` recognize the pointer in one arena shared by the Android widget backend and Linux. `simultaneous`, `exclusive`, and `race` compose recognizers the way a pinch and a rotation share one gesture, or a pan wins over a tap. A drag that wins claims the pointer so the control underneath does not also click. A tap does not, so a button still presses. iOS, macOS, Windows, the web, the terminal, and the generated Swift and Kotlin renderers still deliver presses and clicks only. _Owner:_ Ifiok Jr. · _Introduced in:_ [955a1bf](https://github.com/leptoskit/leptoskit/commit/955a1bf7d00666992a8ccd52032131c7ae97cca1) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Linux presents Modal as a window and Popover as a popover

_Owner:_ Ifiok Jr. · _Introduced in:_ [313f08c](https://github.com/leptoskit/leptoskit/commit/313f08c84b08a32ffba7de566395f256e1a56622) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

On Linux a `Modal` is now a modal window above your app's window: it has no title bar, is as large as what the modal holds, and keeps presses, keys and the screen reader to itself. A `Popover` is a GTK popover placed beside its anchor where `placement` says. Escape asks either one to dismiss, as do the window manager's close for a modal and a press outside a popover. Neither closes until your `open` signal says so. Focus moves to `initial_focus`, or else to the first control inside, and returns to where it was when a popover closes.

What differs from the web: the modal's own background is not drawn and GTK does not dim the window behind, the window manager chooses where the modal goes, and a press on a popover's anchor does not ask to dismiss, so the control that opened it decides.

`GtkBackend` gains `overlay_shown`, `overlay_window` and `overlay_popover`.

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

#### Date and time fields on `TextInput`

_Owner:_ Ifiok Jr. · _Introduced in:_ [bbc40cd](https://github.com/leptoskit/leptoskit/commit/bbc40cd01577edbdf282bacbda927be4835fdcd2)

`Keyboard` gains `Date`, `Time`, and `DateTime`, which make a `TextInput` a date or time field without hand-written JavaScript. Its value is the ISO 8601 text a browser's own picker produces: `YYYY-MM-DD`, `HH:MM`, or `YYYY-MM-DDTHH:MM`, with no offset or time zone. `Element::min` and `Element::max` bound it in the same format, `NativeProps::min` and `NativeProps::max` read the bounds back, and `Keyboard::check` checks a value against the format, the calendar, and the bounds, answering a `DateTimeError` (`Empty`, `Malformed`, `BeforeMin`, or `AfterMax`).

The web renders `<input type="date">`, `type="time"`, or `type="datetime-local"` with `min` and `max`. Every other platform has no picker yet and shows a text field with the format as its placeholder, which `Element::keyboard` sets when the field has none: iOS (UIKit and the Swift renderer) offers its numbers-and-punctuation keyboard, the terminal takes only digits and the format's separators up to its length, and Android, macOS, Windows, and GTK take any text. No native platform enforces the bounds. Matching on `Keyboard` now needs arms for the three new kinds.

- **On GTK 4.22, buttons, radios, switches, checkboxes, and drawings are registered with assistive technologies after the window is on screen.** That release could assign them a bus path before the accessibility connection was up and then never publish the object, so a screen reader saw the frame and the slider but not the named control. Right-to-left text fields on that release also keep logical start on the right. GTK 4.22 no longer mirrors `xalign` itself, so the older compensation was pinning the text to the left. _Owner:_ Ifiok Jr. · _Introduced in:_ [f8aeca8](https://github.com/leptoskit/leptoskit/commit/f8aeca89b200e4e20479d0ec2bfece3dcbc5c6e9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_gtk: the Linux backend

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_gtk` renders the shared element tree as real GTK 4 Linux widgets, consuming the same Yoga mutation stream as every other backend, and draws every built-in component. It needs GTK 4.6 or newer.

The Linux app `leptoskit new` generates uses it through the `linux` feature. A host initializes GTK on the application thread, hands a `GtkBackend` to `NativeSurface`, shows a committed root with `open_window`, and runs the loop with `run_application`; GTK objects stay on their creating thread.

### Fixes

- **GTK grid parity probe against Yoga frames.** Adds a `grid_parity_gtk` example that mounts the same Tailwind grid/flex fixtures as the web probe on real GTK 4 widgets under Xvfb, asserts allocations match Yoga within half a CSS pixel, and writes PNGs for cross-device layout evidence. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #542](https://github.com/leptoskit/leptoskit/pull/542)
- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
- **Paint italic text and per-edge borders on Linux and Android.** `border-t`, `border-l-2`, and the other edge border utilities now get the same default stroke color as a uniform `border`, and GTK and Android paint each edge instead of leaving those strokes undrawn. The `italic` utility also draws through GTK labels and Android text views, matching the web and the terminal. AppKit, UIKit, and Win32 still leave per-edge borders undrawn and italic upright. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #534](https://github.com/leptoskit/leptoskit/pull/534)
