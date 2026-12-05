# Component catalog

Leptoskit's primary components are native primitive builders exported by `leptoskit::components` and `leptoskit::prelude`. Each returns an `Element` and understands Tailwind. `View`, `Text`, `Image`, `ScrollView`, editable inputs, buttons, and native controls provide the building blocks for shared screens.

The primary API exports native primitive builders (including forms, pickers, overlays, media, and optional `Rive`, `Video`, and `Camera`), ready-to-use composable UI kit builders (`Callout`, `Avatar`, `Skeleton`, `Breadcrumb`, `Pagination`, `SegmentedControl`, `Accordion`, `Tooltip`, `AlertDialog`, `Sheet`, `EmptyState`, `StatCard`, `Link`, `Toast`), and 31 optional layout helpers under `leptoskit::components::helpers`. Try every family live in the [Component Library](../components/readme.md).

`View()` is a column container, `Text(content)` displays inherited system-font text, `RichText(html)` (`SanitizedHtml`) renders sanitized HTML on the web and clean plain text natively, `Image(source)` displays a host-resolvable image, `Vector(view_box)` draws filled and stroked paths, and `ScrollView()` contains scrolling children. The sections below list the form, control, UI kit, and overlay builders.

Write screens with these uppercase builder functions, and mark reusable UI functions with `#[component]` and `#[derive(Props)]`. See the [components, props, and slots reference](view.md) for reusable components and slots.

## Optional layout and presentation helpers

Use `View` plus Tailwind for rows, grids, and layered content. Helpers remain available through an explicit import such as `use leptoskit::components::helpers::Stack;`. The table includes the basic primitives for comparison; all other builders in this section belong to `helpers`.

| Builder                                | Contract                                                                                                                                                                           |
| -------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `View()`                               | A column container.                                                                                                                                                                |
| `Text(content)`                        | A text label with inherited system-font styling.                                                                                                                                   |
| `RichText(html)` / `SanitizedHtml`     | Sanitized HTML fragment on the web (`<div data-lk-rich-text>`) and entity-decoded plain-text fallback on native platforms and terminals.                                           |
| `Image(source)`                        | An image from a host-resolvable source. `asset://<path>` loads a bundled file from `assets/` everywhere; native hosts also take local paths and file URLs, the web browser URLs.   |
| `Rive(playback)`                       | An owned [Rive vector animation](../guide/20-rive.md), behind the `rive` feature. Requires an explicit size and accessible label or decorative hiding.                             |
| `Video(player)`                        | A host-owned video surface by player id from the `video` plugin. Requires an explicit size and accessible label or decorative hiding.                                              |
| `Camera(session)`                      | A host-owned camera preview by session id from the `camera` plugin. Requires an explicit size and accessible label or decorative hiding.                                           |
| `Row()`, `Column()`, `Flex(direction)` | Flex containers. Children do not shrink by default. `FlexDirection` includes reversed directions.                                                                                  |
| `Wrap()`                               | A horizontal flex container with wrapping and start-aligned runs. Tailwind controls direction, gaps, and alignment.                                                                |
| `Grid(columns)`                        | Equal-width `minmax(0, 1fr)` columns and automatic rows. The count is `NonZeroU8`.                                                                                                 |
| `Padding(insets)`                      | A wrapper with `Rect<Dimension>` padding. Percentages resolve against the containing width. `Auto` means zero.                                                                     |
| `SizedBox(width, height)`              | Explicit wrapper dimensions. `Dimension::Auto` leaves an axis automatic.                                                                                                           |
| `ConstrainedBox(constraints)`          | Validated CSS minimum and maximum dimensions on the wrapper.                                                                                                                       |
| `AspectRatio(ratio)`                   | A preferred width-to-height ratio. At least one definite axis is needed to derive the other. Explicit dimensions and minimum or maximum constraints take precedence.               |
| `Align(alignment)`, `Center()`         | Nine-position alignment within the wrapper's allocated box. Multiple children form a column. Start and end follow the wrapper's direction.                                         |
| `Expanded(child)`                      | Modifies the supplied child to use `flex: 1 1 0` with zero minimum dimensions. It adds no wrapper.                                                                                 |
| `Spacer()`                             | Empty expanded flex space.                                                                                                                                                         |
| `Stack(children)`                      | Overlaps the supplied collection in one grid cell. Non-positioned children determine intrinsic size. Later children paint above earlier children.                                  |
| `Positioned(insets, child)`            | Modifies the supplied child to use absolute positioning. In a stack, the grid cell defines its containing block. In a flex container, the parent's padding box does.               |
| `ColoredBox(color)`                    | A solid background.                                                                                                                                                                |
| `ClipRect()`, `ClipRRect(radius)`      | Rectangular clipping or clipping with a uniform corner radius.                                                                                                                     |
| `Opacity(value)`                       | Composites the subtree at a uniform opacity. Zero opacity preserves layout and input.                                                                                              |
| `DefaultTextStyle(style)`              | Inherited font size, weight, and text alignment. `.color(...)` supplies an inherited foreground.                                                                                   |
| `Visibility(visible)`                  | Collapses the subtree when false. Nodes remain reconciled, but hidden descendants take no space and receive no input.                                                              |
| `Divider()`, `VerticalDivider()`       | One-pixel separators that stretch across the appropriate cross axis.                                                                                                               |
| `Card()`                               | A padded white container with rounded corners. It has no elevation or implicit action.                                                                                             |
| `Badge(label)`, `Chip(label)`          | Decorative labels. Chips have no selection, deletion, or press behavior.                                                                                                           |
| `ListTile(leading, content, trailing)` | A noninteractive row with optional leading and trailing slots and an expanded content slot. Slots can contain real controls.                                                       |
| `AppBar(title)`                        | A header with an expanded title. Additional children are action slots. It does not control window chrome.                                                                          |
| `Scaffold(header, body, footer)`       | A column with optional header and footer and an expanded body. It needs a definite height or a parent allocation.                                                                  |
| `ScrollView()`                         | A scroll container. `scroll_offset` scrolls it to a number and `reveal_on` [scrolls an element inside it into view](../guide/07-shared-components.md#scroll-an-element-into-view). |
| `ListView()`, `GridView(columns)`      | Eager scrolling collections that fill the available height in a bounded column. Every item is constructed and laid out.                                                            |

### Composable UI kit

Ready-to-use composed builders exported from `leptoskit::prelude` and `leptoskit::components` (built entirely on the shared primitives with full WAI-ARIA wiring):

| Builder | Purpose | Interactive studio |
| --- | --- | --- |
| `Link(label, href)` | Accessible link with `.target(LinkTarget)` and `.rel(...)` (automatically adds `noopener noreferrer` on `NewTab`). | [Navigation and layout](../components/navigation.md) |
| `Callout(tone, title, body)` | Tone-styled status or alert banner (`Info`, `Success`, `Warning`, `Danger`). | [Overlays and feedback](../components/overlays.md) |
| `Avatar(name, src, size)` | Image or initials avatar (`Sm`, `Md`, `Lg`). | [Navigation and layout](../components/navigation.md) |
| `Skeleton(w, h)`, `SkeletonCircle(d)`, `SkeletonText(lines)` | Decorative loading placeholders (`aria-hidden="true"`). | [Overlays and feedback](../components/overlays.md) |
| `Breadcrumb(items)` | `<nav aria-label="Breadcrumb">` trail with current page indicator. | [Navigation and layout](../components/navigation.md) |
| `Pagination(page, total, on_page)` | `<nav aria-label="Pagination">` page bar with Previous/Next and active page. | [Navigation and layout](../components/navigation.md) |
| `SegmentedControl(label, options, selected, on_change)` | Single-select pill group (`radiogroup` / `radio`). | [Navigation and layout](../components/navigation.md) |
| `Accordion(id, items, open, on_toggle)` | Collapsible disclosure sections with `aria-expanded` / `aria-controls`. | [Navigation and layout](../components/navigation.md) |
| `Tooltip(anchor, text, open, on_dismiss)` | Anchored `Popover` with `role="tooltip"`. | [Overlays and feedback](../components/overlays.md) |
| `AlertDialog(…)` | Confirmation `Modal` with `role="alertdialog"`, confirm & cancel actions. | [Overlays and feedback](../components/overlays.md) |
| `Sheet(id, title, side, open, on_dismiss, content)` | Edge-aligned slide-over modal (`Left`, `Right`, `Bottom`). | [Overlays and feedback](../components/overlays.md) |
| `EmptyState(title, body, action)` | Centered placeholder panel with optional primary action. | [Navigation and layout](../components/navigation.md) |
| `StatCard(label, value, delta)` | Compact metric summary card. | [Navigation and layout](../components/navigation.md) |

### Toasts

Ding-inspired status pills live under `leptoskit::components::toast` (also re-exported from `leptoskit::components`). Hold a `Toaster`, call `success` / `error` / `warning` / `info` / `loading`, rebuild from `toaster.state()`, and advance phases with `poll`. `ToastViewport` draws the stack; `Toast` draws one pill. Springs match Ding (enter 320 / 26, morph 340 / 27, stack 400 / 36). See [Toasts](../guide/33-toasts.md).

`BoxConstraints::new(min_width, max_width, min_height, max_height)` accepts finite nonnegative minima and optional finite maxima. A maximum cannot be smaller than its minimum. `BoxConstraints::tight(width, height)` fixes both dimensions. These constraints apply to the CSS box, rather than Flutter's parent-to-child constraint protocol.

`AspectRatio`, `ClipRRect`, and `Opacity` return `Result<Element, LayoutError>`. Ratios range from `1e-6` through `1e6`. Radii must be finite and nonnegative. Opacity must be finite and between zero and one.

`Align` has no Flutter `widthFactor` or `heightFactor`. Give the wrapper dimensions or a flex allocation when it needs extra space. `Expanded` must be a direct child of a flex container. It implements a tight flex allocation, with no `Flexible` loose-fit equivalent.

`Stack` assigns overlap placement to the collection passed to its constructor. Appending `.child(...)` afterward uses ordinary grid placement. Positioned children do not contribute to intrinsic size. A stack containing only positioned children needs explicit dimensions or a parent allocation.

## Controls

| Builder                             | Shared value and events                                                                                                                                                                 | AppKit widget                             | Web element                                                                     |
| ----------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------- | ------------------------------------------------------------------------------- |
| `Form()`                            | `.action(...)`, `.method(...)`, `.enctype(...)`, `.novalidate(...)`, `.on_submit(Fn())`                                                                                                 | Submit-coordinating `NSView`              | `form`                                                                          |
| `HiddenInput(name, value)`          | `.name(...)`, `.value(...)`                                                                                                                                                             | Hidden non-visual node                    | `input[type="hidden"]`                                                          |
| `Button(label)`                     | `.on_press(Fn())`, `.submit()`, `.button_type(...)`                                                                                                                                     | `NSButton`                                | `button` (`type="button\|submit\|reset"`)                                       |
| `Pressable(label)`                  | Accessible label and decorative children. `.on_press(Fn())`, `.href(...)`, `.target(...)`, `.rel(...)`                                                                                  | Flipped `NSButton` with child hit routing | `button` or `a` (when `href` is set)                                            |
| `TextInput()`                       | `.name(...)`, `.required(...)`, `.pattern(...)`, `.value(...)`, `.on_change(Fn(&str))`, `.keyboard(...)`, `.min(...)`, `.max(...)`, `.read_only(...)`, `.max_length(...)`, `.capitalize(...)`, `.autocorrect(...)`, `.submit_label(...)` | `NSTextField`                             | Text `input`; `date`, `time`, or `datetime-local` for a date or time `keyboard` |
| `PasswordInput()`                   | The same single-line text contract, with masked display                                                                                                                                 | `NSSecureTextField`                       | Password `input`                                                                |
| `TextArea()`                        | Several lines of text. `.name(...)`, `.required(...)`, `.value(...)`, `.on_change(Fn(&str))`, `.read_only(...)`, `.max_length(...)`, `.capitalize(...)`, `.autocorrect(...)`          | `NSTextView` in an `NSScrollView`         | `textarea`                                                                      |
| `Select()`                          | `.name(...)`, `.required(...)`, `.multiple(...)`, `.value(...)`, `.option(...)`, `.option_item(SelectOption)`, `.on_change(Fn(&str))`                                                   | `NSPopUpButton`                           | `select` with `<optgroup>` and `<option>`                                       |
| `NumberInput()`                     | `.name(...)`, `.required(...)`, `.min(...)`, `.max(...)`, `.step(...)`, `.value(...)`, `.on_change(Fn(&str))`                                                                           | Numeric `NSTextField`                     | `input[type="number"]`                                                          |
| `DatePicker()`, `TimePicker()`, `DateTimePicker()` | `.name(...)`, `.required(...)`, `.min(...)`, `.max(...)`, `.value(...)`, `.on_change(Fn(&str))`                                                                          | ISO 8601 `NSTextField`                    | `input[type="date\|time\|datetime-local"]`                                      |
| `FileInput()`                       | `.name(...)`, `.required(...)`, `.accept(...)`, `.multiple(...)`, `.value(...)`, `.on_change(Fn(&str))`                                                                                 | Document-picker control                   | `input[type="file"]`                                                            |
| `ColorPicker()`                     | `.name(...)`, `.required(...)`, `.value(...)`, `.on_change(Fn(&str))`                                                                                                                   | `NSColorWell` / color field               | `input[type="color"]`                                                           |
| `Switch(checked)`                   | `.name(...)`, `.value(...)`, `.on_toggle(Fn(bool))`                                                                                                                                     | `NSSwitch`                                | Checkbox `input` with switch role                                               |
| `Checkbox(checked)`                 | `.name(...)`, `.value(...)`, `.indeterminate(bool)`, `.on_toggle(Fn(bool))`                                                                                                             | Switch-type `NSButton`                    | Checkbox `input` (supports indeterminate mixed state)                           |
| `Radio(group, checked)`             | `.name(...)`, `.value(...)`, `.on_toggle(Fn(bool))` proposes selection                                                                                                                  | Radio-type `NSButton`                     | Radio `input`                                                                   |
| `Slider(state)`                     | `.name(...)`, `.on_value_change(Fn(f64))`                                                                                                                                               | `NSSlider`                                | Range `input`                                                                   |
| `LinearProgressIndicator(progress)` | Determinate fraction or indeterminate animation                                                                                                                                         | Bar `NSProgressIndicator`                 | `progress`                                                                      |
| `ActivityIndicator(running)`        | Running or stopped animation                                                                                                                                                            | Spinning `NSProgressIndicator`            | Styled `span` with progress role                                                |

Applications own control values. Handlers receive proposed values. Rebuilding the tree commits an accepted value. Both adapters restore the last committed value when the application rejects a proposal, including a proposal that triggers no rebuild.

`RadioGroup::new(name)` validates a nonempty name of at most 128 bytes with no control characters. A group is scoped to one rendered tree, and at most one member can be selected. Applications update all related radio values together. Arrow keys move among enabled group members and propose selection.

`SliderState::new(min, max, value, step)` validates finite increasing bounds and an in-range value. `None` selects continuous values. A step must be positive and no larger than the range. At the endpoint with the largest magnitude, a step must span at least 16 adjacent representable `f64` values. This precision margin makes stepping and reconstruction stable throughout the range. A stepped value must lie on `min + n * step`, with one representable value of tolerance for rounding. The upper bound need not lie on that grid. Native, web, wire decoding, and the widget tester use the same quantization.

`Progress::Determinate(ProgressValue::new(fraction)?)` validates a finite fraction between zero and one. `Progress::Indeterminate` animates without a completion value. Hidden or stopped activity indicators do not animate. Browser animation respects reduced-motion preferences.

Checkboxes support boolean and tri-state (`indeterminate(true)`) display. Password display masking does not encrypt application state or wire data.

`Pressable` provides activation, keyboard focus, an accessible name, and decorative child content. Pointer activation stays within its bounds. While it is held down, it shows its `active:` utilities, or dims without them, as `Button` does; [Style the pressed state](../guide/07-shared-components.md#style-the-pressed-state) explains when each platform starts and ends a press. Handlers don't receive press-in or press-out. A drag, pinch, long press, or fling is a [gesture](../guide/38-gestures.md) on the element, not a press. Its accessible label must contain a non-whitespace character. Its content cannot contain interactive widgets, event handlers, custom platform widgets, or scrolling descendants. `Button` also rejects nested controls and scrolling descendants. Other leaf controls cannot contain children. `Element::validate` and `NativeSurface::try_set_root` report invalid trees before replacing the committed UI.

Native toolkit controls retain their platform appearance and keyboard behavior. Tailwind controls the shared layout and common paint properties. Platform control chrome is not pixel-identical to browser controls. Use `accessibility_label` for controls without a visible textual name.

AppKit inherits the system appearance until the host calls `NativeSurface::set_dark_mode`. A host with a fixed light theme should call `set_dark_mode(false)` before mounting. Later calls update existing controls and the appearance used by newly created controls. Native controls own their internal content layout; use a styled `View` around an input for portable outer padding, as the component studio does.

## Overlays

| Builder                 | What it shows                                                                                                                                          | Web element                         |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------ | ----------------------------------- |
| `Modal(open)`           | Content above the screen that blocks it while open. `.on_dismiss(Fn())`, `.initial_focus(id)`. Covers the viewport and centres what it holds           | `dialog`, opened with `showModal()` |
| `Popover(anchor, open)` | Content hanging from the element with the `id` `anchor`. `.placement(Placement)`, `.on_dismiss(Fn())`, `.initial_focus(id)`. As large as what it holds | An element with `popover="auto"`    |

Applications own whether an overlay is open. `on_dismiss` is a request to close, from Escape or a press outside, and the overlay closes when the next tree says so. The web and the terminal present overlays fully, macOS and iOS show a sheet and a system popover, Android shows a dialog and a popup window, Linux shows a modal window and a GTK popover, and Windows shows owned popup windows. [Show a dialog or a menu above the screen](../guide/07-shared-components.md#show-a-dialog-or-a-menu-above-the-screen) says what each platform does.

## Vector drawings

Icons, hand-drawn underlines, and chart lines are shapes, not pictures, and a file-based `Image` can't draw them on native platforms. `Vector(view_box)` draws SVG-style paths directly, as native shapes on macOS, iOS, Android, Linux, and Windows, and as inline SVG on the web:

```rust
use leptoskit::prelude::*;

#[component]
fn Underline() -> Element {
	let ink = Color::rgba(0x1e, 0x40, 0xaf, 0xff);
	let stroke = Stroke::new(ink, 3.0).expect("a positive width").round();
	let wave = PathData::parse("M2 6 C20 2 38 9 56 5 S86 2 98 6").expect("valid path data");

	View().class("w-[180px] h-[12px]").child(
		Vector(ViewBox::new(0.0, 0.0, 100.0, 10.0).expect("a positive size"))
			.scaling(VectorScaling::Stretch)
			.path(VectorPath::new(wave).stroke(stroke))
			.class("absolute inset-0"),
	)
}
```

Paths are written in the view box's coordinates and mapped onto the element's frame:

- `VectorScaling::Fit`, the default, scales both axes by the same factor so the whole drawing shows, like SVG's `meet`. Use it for icons and doodles that must keep their shape.
- `VectorScaling::Fill` scales both axes by the same factor so the drawing covers the frame, like `slice`. Add `overflow-hidden` to crop what overflows.
- `VectorScaling::Stretch` scales each axis on its own to fill the frame, like `preserveAspectRatio="none"`. Use it for borders, underlines, and other ink that follows a box of any size.

`.align(VectorAlignment::new(x, y))` places a fitted or filled drawing at the start, centre, or end of each axis, like SVG's `xMinYMax` and its siblings. The element has no size of its own: give it one with classes, or `absolute inset-0` to cover its parent.

### Paths

`PathData::parse` accepts all of SVG's path data: `M`, `L`, `H`, `V`, `C`, `S`, `Q`, `T`, `A`, and `Z`, absolute and relative, with SVG's number syntax and packed arc flags. Elliptical arcs become cubic curves of at most a quarter turn, following the SVG specification's arc rules, including growing radii that are too small to reach the end point. Malformed data is reported with its byte offset.

Basic shapes need no path data: `PathData::rect`, `rounded_rect`, `circle`, `ellipse`, `line`, `polyline`, and `polygon`. `PathData::from_commands` builds a path from absolute `PathCommand`s, for generated geometry such as hand-drawn ink, without formatting a string. `.transform(Affine)` moves, scales, rotates, or skews a path exactly, and `Affine::parse` reads an SVG transform list such as `rotate(45 12 12) translate(2)`.

### Painting

Each `VectorPath` takes an optional `fill(...)` and an optional `stroke(...)`. Both take a `Color` or `Paint::CurrentColor`, which paints with the element's text color, as SVG's `currentColor` does: give the `Vector` a class such as `text-indigo-600`, or let it inherit its parent's, and the icon follows. `.fill_rule(FillRule::Evenodd)` punches holes where shapes nest; the default is SVG's nonzero rule.

`Stroke::new(paint, width)?` has butt caps, miter joins, and a miter limit of 4 unless you set `.cap(...)`, `.join(...)`, `.round()` for both, or `.miter_limit(...)?`. `.dashes(&[4.0, 2.0], offset)?` dashes it, as SVG's `stroke-dasharray` and `stroke-dashoffset`; an odd list repeats, and every dash gets the line's caps. Stroke widths and dashes are in layout units and never scale, so a stretched line stays the same thickness along its length. `.scaling(StrokeScaling::Drawing)` makes them scale with the drawing instead, as SVG strokes do by default; under uneven `Stretch` scaling, native platforms grow them by the square root of the area scale, while the web distorts them with the stretch.

Add several paths with repeated `.path(...)` calls or one `.paths(...)`; later paths paint over earlier ones, and each path paints its fill before its stroke.

### SVG documents

With the `svg` feature, `Drawing::parse_svg(document)` turns an SVG file, such as an icon from your design tool, into a drawing, and `.drawing(...)` puts it on a `Vector`:

```rust
use std::sync::LazyLock;

use leptoskit::prelude::*;

static CHECK: LazyLock<Drawing> =
	LazyLock::new(|| Drawing::parse_svg(include_str!("check.svg")).expect("the icon imports"));

#[component]
fn Check() -> Element {
	Vector(ViewBox::UNIT)
		.drawing(CHECK.clone())
		.class("size-6 text-emerald-600")
}
```

The importer reads `<svg>`, `<g>`, `<path>`, `<rect>`, `<circle>`, `<ellipse>`, `<line>`, `<polyline>`, and `<polygon>`, with `viewBox`, `preserveAspectRatio`, nested `transform`s, presentation attributes and `style` declarations, CSS colors (hex, `rgb()`, `hsl()`, and named), `currentColor`, `opacity`, `fill-opacity` and `stroke-opacity`, fill rules, every stroke property, `vector-effect="non-scaling-stroke"`, absolute units, and percentages. `<defs>`, `<title>`, `<desc>`, `<metadata>`, and other tools' namespaces are skipped. Group opacity is folded into each shape's colors, which differs from SVG only where shapes in one translucent group overlap.

Anything else that would change how the document looks is an error that names it, never a silently different drawing: gradients and patterns used as paints, text, `<use>`, images, clipping paths, masks, filters, markers, `<style>` sheets, and font-relative units.

### Performance

Parse a path or import a document once, for example in a `LazyLock`, and reuse it. Paths and drawings are shared, immutable values: cloning one copies a pointer, a screen that reuses the same drawing diffs it with a pointer comparison, and native platforms skip redrawing a drawing that hasn't changed. Path data is formatted for the web and the wire once per path, not once per render.

### Frames, clipping, and accessibility

Drawings are not clipped to their frame, so a stroke on the edge of the view box shows in full. Add `overflow-hidden` or a corner radius to clip. A `Vector` cannot have children. Backgrounds, borders, and opacity apply to it as to a `View`; on the web, a border on the `Vector` itself shrinks the drawing's frame to the inside of the border, while native platforms map the drawing onto the whole frame, so draw outlines as paths instead.

A drawing with an `aria_label` is an image to screen readers. One without a label is decoration, and assistive technology skips it.

## React Native mapping

This table covers all 24 entries in the [React Native core component catalog](https://reactnative.dev/docs/components-and-apis), checked on 20 October 2026. An equivalent names a useful shared contract, rather than full React Native property compatibility.

| React Native entry                                                                              | Leptoskit mapping or missing foundation                                                                                                                                                                                              |
| ----------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `View`, `Text`, `Image`, `Button`, `ScrollView`, `TextInput`                                    | Shared builders with those names. `TextInput` is single-line; `TextArea` takes several lines.                                                                                                                                        |
| `Switch`, `ActivityIndicator`                                                                   | Real shared controls with those names.                                                                                                                                                                                               |
| `Pressable`                                                                                     | `Pressable`, with activation and pressed styles but no press callbacks, as above.                                                                                                                                                    |
| `TouchableHighlight`, `TouchableOpacity`, `TouchableWithoutFeedback`, `TouchableNativeFeedback` | `Pressable` dims while held, as `TouchableOpacity` does, and `active:` utilities restyle it. The separate components and touch lifecycle are not implemented.                                                                        |
| `FlatList`, `SectionList`, `VirtualizedList`                                                    | `VirtualList` in [`leptoskit_virtual`](../guide/17-virtualized-lists.md) renders only the items a scrolled viewport shows. Section headers, sticky headers, and node reuse are not implemented. `ListView` and `GridView` are eager. |
| `Modal`                                                                                         | `Modal(open)`, `AlertDialog`, and `Sheet` provide top-layer modal presentation, focus capture, Escape dismissal, and backdrop handling across platforms.                                                                            |
| `RefreshControl`                                                                                | Deferred. It needs overscroll gestures and a controlled refresh lifecycle.                                                                                                                                                           |
| `KeyboardAvoidingView`                                                                          | Deferred. It needs host keyboard-occlusion data.                                                                                                                                                                                     |
| `StatusBar`                                                                                     | Deferred host system-UI service.                                                                                                                                                                                                     |
| `InputAccessoryView`                                                                            | Deferred iOS keyboard attachment service.                                                                                                                                                                                            |
| `SafeAreaView`                                                                                  | Deprecated upstream. `*-safe` padding utilities resolve against the host's window insets.                                                                                                                                            |
| `ImageBackground`                                                                               | Deprecated upstream. `Stack` with an `Image` and foreground content supplies the visual composition.                                                                                                                                 |
| `DrawerLayoutAndroid`                                                                           | Deprecated upstream. Use `Sheet` or a file-router drawer navigator.                                                                                                                                                                  |

## Lynx mapping

Lynx separates its small [built-in element vocabulary](https://lynxjs.org/guide/ui/elements-components.html) from composed UI and extended native elements. Leptoskit uses the same distinction between primitive rendering behavior and optional composition helpers.

| Lynx element                           | Leptoskit contract                                                                                                                                                                                                                                                 |
| -------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `view`, `text`, `image`, `scroll-view` | `View`, `Text`, `RichText`, `Image`, and `ScrollView`, with shared Tailwind styling.                                                                                                                                                                               |
| `page`                                 | The host owns the root view and viewport; no extra page builder is required.                                                                                                                                                                                       |
| `list`                                 | `VirtualList` in [`leptoskit_virtual`](../guide/17-virtualized-lists.md) renders only the visible items. `ScrollView` and the optional `ListView` helper are eager.                                                                                                |
| `frame`                                | Not implemented.                                                                                                                                                                                                                                                   |
| Extended `input`                       | `Form`, `HiddenInput`, `TextInput`, `PasswordInput`, `TextArea`, `Select`, `NumberInput`, `DatePicker`, `TimePicker`, `DateTimePicker`, `FileInput`, and `ColorPicker`.                                                                                            |
| `svg`                                  | `Vector` draws paths and basic shapes with fills, strokes, dashes, and transforms, and imports SVG documents. Gradients, text, clipping, and masks are not supported.                                                                                              |
| Other extended elements                | Refresh gestures, pagers, blur, and embedded web views require additional native contracts. They are not supplied by a styled `View`. Inline URL video uses `Video` plus the `video` plugin; live camera preview uses `Camera` plus the `camera` plugin.           |

## Optional Flutter-inspired helpers

The table groups the [Flutter widget index](https://docs.flutter.dev/reference/widgets) and [widget catalog](https://docs.flutter.dev/ui/widgets) by family and says what leptoskit offers for each.

| Flutter family                                           | Leptoskit coverage and limits                                                                                                                                                                                                                                                                                                                                                                       |
| -------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Basic containers, flex, wrapping, alignment, and sizing  | `Row`, `Column`, `Flex`, `Wrap`, `Padding`, `SizedBox`, `ConstrainedBox`, `AspectRatio`, `Align`, `Center`, `Expanded`, and `Spacer`. Leptoskit uses CSS box sizing and flex allocation.                                                                                                                                                                                                            |
| Overlap and positioning                                  | `Stack` and `Positioned`. No `IndexedStack`, positioned transitions, or directional-inset wrapper.                                                                                                                                                                                                                                                                                                  |
| Painting and decoration                                  | `ColoredBox`, rectangular or rounded clips, `Opacity`, existing backgrounds and uniform borders, and filled or stroked paths through `Vector`. Transforms, shaders, gradients, filters, shadows, and imperative canvas painting need renderer support.                                                                                                                                              |
| Text and images                                          | `Text`, `RichText` (`SanitizedHtml`), `DefaultTextStyle`, and `Image`. Selection handles, image-provider caches, and animated-image contracts are not implemented.                                                                                                                                                                                                                                  |
| Scrolling                                                | Eager `ScrollView`, `ListView`, and `GridView`, and the lazy `VirtualList` from [`leptoskit_virtual`](../guide/17-virtualized-lists.md). Slivers, scroll controllers, snapping pages, nested scroll coordination, and reorderable lists need runtime support.                                                                                                                                       |
| Visibility and hit behavior                              | Collapsing `Visibility`. No offstage measurement, space-preserving visibility, `IgnorePointer`, or `AbsorbPointer`. Disabled controls do not reproduce those hit-test contracts.                                                                                                                                                                                                                    |
| Buttons and selection                                    | `Button`, `Pressable`, `Link`, `Switch`, `Checkbox` (including tri-state `indeterminate`), `Radio`, `Select`, `SegmentedControl`, and `Slider`. No Material or Cupertino theme compatibility, range slider, or gesture lifecycle.                                                                                                                                                                   |
| Text input and forms                                     | `Form`, `HiddenInput`, `TextInput`, `PasswordInput`, `TextArea`, `Select`, `NumberInput`, `DatePicker`, `TimePicker`, `DateTimePicker`, `FileInput`, and `ColorPicker`, with `name`, `required`, `pattern`, `autocomplete`, and `leptoskit_form` state/validation. IME configuration and selection controllers need additional contracts.                                                              |
| Progress and communication                               | `LinearProgressIndicator`, `ActivityIndicator`, `Callout`, `Status`, `Toast`, `Tooltip`, `Skeleton*`, `Badge`, `Chip`, and dividers. Chips are decorative.                                                                                                                                                                                                                                          |
| Cards, list rows, and application layout                 | `Card`, `StatCard`, `EmptyState`, `Avatar`, `ListTile`, `AppBar`, and `Scaffold`. No elevation, floating action placement, or automatic safe-area handling.                                                                                                                                                                                                                                         |
| Navigation, dialogs, sheets, and menus                   | `Modal`, `Popover`, `AlertDialog`, `Sheet`, `Breadcrumb`, `Pagination`, `Accordion`, plus `Dialog::modal`, `Menu`, `Tabs`, and `ComboBox` from `leptoskit_aria` and file-router Stack/Tabs/Drawer navigators. `ComboBox` keyboard handling is complete on web and terminal.                                                                                                                         |
| Animation and motion                                     | Only platform progress animations. General animation clocks, retained transitions, heroes, and animated layout need a shared runtime.                                                                                                                                                                                                                                                               |
| Gestures, drag, and zoom                                 | Basic control activation. Gesture recognition, drag targets, dismissal, pan, zoom, and reorder behavior need shared input infrastructure.                                                                                                                                                                                                                                                           |
| Accessibility                                            | Every element carries ARIA-shaped props: names, descriptions, roles (including semantic HTML elements on the web), states, range values, live regions, and relationships, mapped onto each platform's accessibility API. Pressables and text inputs require an accessible name; a placeholder is the last resort. Focus scopes, traps, custom actions, and accessibility scaling are still pending. |
| Async, state, and inherited environment                  | Application state and Leptos integration remain application concerns. `FutureBuilder`, `StreamBuilder`, inherited-widget protocols, restoration, and Flutter binding widgets have no direct port.                                                                                                                                                                                                   |
| Styling and platform adaptation                          | Built-in Tailwind, responsive widths, dark mode, inherited text, and safe-area padding. Keyboard metrics, device capabilities, Material themes, and Cupertino themes are not implemented.                                                                                                                                                                                                           |
| Platform views, system services, and development widgets | Deferred host integration. Embedded platform views, platform menus, system shortcuts, inspection widgets, and performance overlays are not shared layout components.                                                                                                                                                                                                                                |

## Backend availability

Web renders semantic DOM controls through Leptos, including server rendering and hydration. macOS renders real AppKit widgets, iOS renders UIKit views, Android renders Android views, Linux renders GTK 4 widgets, and Windows renders Win32 common controls. The headless backend verifies the shared tree and layout without OS widgets.

Every backend crate renders every primitive above, and each is checked in CI on a simulator, an emulator, or a desktop runner. The apps `leptoskit new` generates for macOS, iOS, and Android draw `View`, `Text`, `Button`, `Pressable`, `TextInput`, `PasswordInput`, `TextArea`, `ScrollView`, `Image`, `Vector`, `Rive`, `Scene3d`, `Video`, and `Camera` for now (3D, video, and camera need their plugins). HarmonyOS draws neither `Pressable` nor `Vector`. [Platforms](../platforms/readme.md#what-each-platform-doesnt-do-yet) lists each platform's gaps.

The [CSS coverage reference](css-coverage.md) records engine and utility limits. In particular, the grid engine does not yet implement full right-to-left grid placement. Flex cross-axis alignment does follow its direction.
