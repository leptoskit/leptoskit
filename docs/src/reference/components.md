# Component API reference

leptoskit's primary components are native primitive builders exported by `leptoskit::components` and `leptoskit::prelude`. Each returns an `Element` and understands Tailwind. `View`, `Text`, `Image`, `ScrollView`, editable inputs, buttons, and native controls provide the building blocks for shared screens.

The primary API exports native primitive builders (including forms, pickers, overlays, media, and optional `Rive`, `Video`, and `Camera`), ready-to-use composable UI kit builders (`Callout`, `Avatar`, `Skeleton`, `Breadcrumb`, `Pagination`, `SegmentedControl`, `Accordion`, `Tooltip`, `AlertDialog`, `Sheet`, `EmptyState`, `StatCard`, `Link`, `Toast`), and 31 optional layout helpers under `leptoskit::components::helpers`. Try every family in the [component gallery](../components/readme.md).

`View()` is a column container, `Text(content)` displays inherited system-font text, `RichText(html)` (`SanitizedHtml`) renders sanitized HTML on the web and clean plain text natively, `Image(source)` displays a host-resolvable image, `Vector(view_box)` draws filled and stroked paths, and `ScrollView()` contains scrolling children. The sections below list the form, control, UI kit, and overlay builders.

Write screens with these uppercase builder functions, and mark reusable UI functions with `#[component]` and `#[derive(Props)]`. See the [components, props, and slots reference](view.md) for reusable components and slots.

## Optional layout and presentation helpers

Use `View` plus Tailwind for rows, grids, and layered content. Helpers remain available through an explicit import such as `use leptoskit::components::helpers::Stack;`. The table includes the basic primitives for comparison; all other builders in this section belong to `helpers`.

| Builder                                | Contract                                                                                                                                                                         |
| -------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `View()`                               | A column container.                                                                                                                                                              |
| `Text(content)`                        | A text label with inherited system-font styling; accepts a string or a reactive closure (`impl IntoText`).                                                                       |
| `Heading(level, content)`              | Semantic heading (`1..=6`; `<h1>`–`<h6>` on web, native heading trait on mobile/desktop).                                                                                        |
| `Status(content)` / `Alert(content)`   | Polite (`role="status"`) and assertive (`role="alert"`) accessible live-region banners.                                                                                          |
| `RichText(html)` / `SanitizedHtml`     | Sanitized HTML fragment on the web (`<div data-lk-rich-text>`) and entity-decoded plain-text fallback on native platforms and terminals.                                         |
| `Image(source)`                        | An image from a host-resolvable source. `asset://<path>` loads a bundled file from `assets/` everywhere; native hosts also take local paths and file URLs, the web browser URLs. |
| `Vector(view_box)`                     | Inline SVG / native CoreGraphics / Skia / Cairo vector paths and imported SVG documents (`svg` feature).                                                                         |
| `Rive(playback)`                       | An owned [Rive vector animation](../guide/20-rive.md), behind the `rive` feature. Requires an explicit size and accessible label or decorative hiding.                           |
| `Scene3d(scene)`                       | GPU-rendered glTF 2.0 [3D scene](../guide/33-3d-scenes.md) by `SceneId` (`3d` feature).                                                                                          |
| `Canvas(canvas)`                       | Immediate-mode retained 2D GPU canvas by `CanvasId` (`canvas` feature).                                                                                                          |
| `Video(player)`                        | A host-owned video surface by player id from the `video` plugin. Requires an explicit size and accessible label or decorative hiding.                                            |
| `Camera(session)`                      | A host-owned camera preview by session id from the `camera` plugin. Requires an explicit size and accessible label or decorative hiding.                                         |
| `Map(session)`                         | A host-owned interactive map view by session id from the `map` plugin.                                                                                                           |
| `LivePhoto(session)`                   | A host-owned Live Photo / motion photo view by session id from the `live_photo` plugin.                                                                                          |
| `CanvistEditor(editor)`                | A host-owned rich document editor surface by editor id (`leptoskit_canvist`).                                                                                                    |
| `Splash()`                             | Launch overlay controlled via `leptoskit::splash` (`hold` / `dismiss`).                                                                                                          |
| `Row()`, `Column()`, `Flex(direction)` | Flex containers (`helpers`). Children do not shrink by default. `FlexDirection` includes reversed directions.                                                                    |
| `Wrap()`                               | A horizontal flex container with wrapping and start-aligned runs (`helpers`). Tailwind controls direction, gaps, and alignment.                                                  |
| `Grid(columns)`                        | Equal-width `minmax(0, 1fr)` columns and automatic rows (`helpers`). The count is `NonZeroU8`.                                                                                   |
| `Padding(insets)`                      | A wrapper with `Rect<Dimension>` padding (`helpers`). Percentages resolve against the containing width. `Auto` means zero.                                                       |
| `SizedBox(width, height)`              | Explicit wrapper dimensions (`helpers`). `Dimension::Auto` leaves an axis automatic.                                                                                             |
| `ConstrainedBox(constraints)`          | Validated CSS minimum and maximum dimensions on the wrapper (`helpers`).                                                                                                         |
| `AspectRatio(ratio)`                   | A preferred width-to-height ratio (`helpers`). At least one definite axis is needed to derive the other. Explicit dimensions and minimum or maximum constraints take precedence. |
| `Align(alignment)`, `Center()`         | Nine-position alignment within the wrapper's allocated box (`helpers`). Multiple children form a column. Start and end follow the wrapper's direction.                           |
| `Expanded(child)`                      | Modifies the supplied child to use `flex: 1 1 0` with zero minimum dimensions (`helpers`). It adds no wrapper.                                                                   |
| `Spacer()`                             | Empty expanded flex space (`helpers`).                                                                                                                                           |
| `Stack(children)`                      | Overlaps the supplied collection in one grid cell (`helpers`). Non-positioned children determine intrinsic size. Later children paint above earlier children.                    |
| `Positioned(insets, child)`            | Modifies the supplied child to use absolute positioning (`helpers`). In a stack, the grid cell defines its containing block. In a flex container, the parent's padding box does. |
| `ColoredBox(color)`                    | A solid background (`helpers`).                                                                                                                                                  |
| `ClipRect()`, `ClipRRect(radius)`      | Rectangular clipping or clipping with a uniform corner radius (`helpers`).                                                                                                       |
| `Opacity(value)`                       | Composites the subtree at a uniform opacity (`helpers`). Zero opacity preserves layout and input.                                                                                |
| `DefaultTextStyle(style)`              | Inherited font size, weight, and text alignment (`helpers`). `.color(...)` supplies an inherited foreground.                                                                     |
| `Visibility(visible)`                  | Collapses the subtree when false (`helpers`). Nodes remain reconciled, but hidden descendants take no space and receive no input.                                                |
| `Divider()`, `VerticalDivider()`       | One-pixel separators that stretch across the appropriate cross axis (`helpers`).                                                                                                 |
| `Card()`                               | A padded white container with rounded corners (`helpers`). It has no elevation or implicit action.                                                                               |
| `Badge(label)`, `Chip(label)`          | Decorative labels (`helpers`). Chips have no selection, deletion, or press behavior.                                                                                             |
| `ListTile(leading, content, trailing)` | A noninteractive row with optional leading and trailing slots and an expanded content slot (`helpers`). Slots can contain real controls.                                         |
| `AppBar(title)`                        | A header with an expanded title (`helpers`). Additional children are action slots. It does not control window chrome.                                                            |
| `Scaffold(header, body, footer)`       | A column with optional header and footer and an expanded body (`helpers`). It needs a definite height or a parent allocation.                                                    |
| `ScrollView()`                         | A scroll container. `scroll_offset` scrolls it to a number and `reveal_on` [scrolls an element inside it into view](../guide/shared/controls.md#scroll-an-element-into-view).    |
| `ListView()`, `GridView(columns)`      | Eager scrolling collections (`helpers`) that fill the available height in a bounded column. Every item is constructed and laid out.                                              |

## Reactive control flow and boundaries

Exported from `leptoskit::prelude` (and `leptoskit::native::reactive`):

| Builder                         | Contract                                                                                                          |
| ------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| `Show(when, view)`              | Conditionally mounts `view()` when `when()` is `true` without rebuilding enclosing siblings.                      |
| `For(each, key, view)`          | Keyed reactive list reconciliation; updates only inserted, moved, or changed rows.                                |
| `ErrorBoundary(view, fallback)` | Catches `Result::Err` values from fallible subtrees and renders `fallback(err)`.                                  |
| `Suspense(fallback, view)`      | Displays `fallback()` while async queries or resources read inside `view()` are loading; holds SSR until settled. |
| `ThemeScope(overrides, child)`  | Overrides `[theme]` color or length tokens for a subtree without affecting siblings.                              |
| `Element::memo(deps, build)`    | Skips rebuilding and diffing a subtree on native guests (and eligible web subtrees) while `deps` is unchanged.    |

### Composable UI kit

Ready-to-use composed builders exported from `leptoskit::prelude` and `leptoskit::components` (built entirely on the shared primitives with full WAI-ARIA wiring):

| Builder                                                      | Purpose                                                                                                            | Interactive studio                                   |
| ------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------ | ---------------------------------------------------- |
| `Link(label, href)`                                          | Accessible link with `.target(LinkTarget)` and `.rel(...)` (automatically adds `noopener noreferrer` on `NewTab`). | [Navigation and layout](../components/navigation.md) |
| `Callout(tone, title, body)`                                 | Tone-styled status or alert banner (`Info`, `Success`, `Warning`, `Danger`).                                       | [Overlays and feedback](../components/overlays.md)   |
| `Avatar(name, src, size)`                                    | Image or initials avatar (`Sm`, `Md`, `Lg`).                                                                       | [Navigation and layout](../components/navigation.md) |
| `Skeleton(w, h)`, `SkeletonCircle(d)`, `SkeletonText(lines)` | Decorative loading placeholders (`aria-hidden="true"`).                                                            | [Overlays and feedback](../components/overlays.md)   |
| `Breadcrumb(items)`                                          | `<nav aria-label="Breadcrumb">` trail with current page indicator.                                                 | [Navigation and layout](../components/navigation.md) |
| `Pagination(page, total, on_page)`                           | `<nav aria-label="Pagination">` page bar with Previous/Next and active page.                                       | [Navigation and layout](../components/navigation.md) |
| `SegmentedControl(label, options, selected, on_change)`      | Single-select pill group (`radiogroup` / `radio`).                                                                 | [Navigation and layout](../components/navigation.md) |
| `Accordion(id, items, open, on_toggle)`                      | Collapsible disclosure sections with `aria-expanded` / `aria-controls`.                                            | [Navigation and layout](../components/navigation.md) |
| `Tooltip(anchor_id, text, open)`                             | Anchored `Popover` with `role="tooltip"` (chain `.on_dismiss(...)` to close on Escape / outside press).            | [Overlays and feedback](../components/overlays.md)   |
| `AlertDialog(…)`                                             | Confirmation `Modal` with `role="alertdialog"`, confirm & cancel actions.                                          | [Overlays and feedback](../components/overlays.md)   |
| `Sheet(id, title, side, open, on_dismiss, content)`          | Edge-aligned slide-over modal (`Left`, `Right`, `Bottom`).                                                         | [Overlays and feedback](../components/overlays.md)   |
| `EmptyState(title, body, action)`                            | Centered placeholder panel with optional primary action.                                                           | [Navigation and layout](../components/navigation.md) |
| `StatCard(label, value, delta)`                              | Compact metric summary card.                                                                                       | [Navigation and layout](../components/navigation.md) |

### Toasts

Ding-inspired status pills live under `leptoskit::components::toast` (also re-exported from `leptoskit::components`). Hold a `Toaster`, call `success` / `error` / `warning` / `info` / `loading`, rebuild from `toaster.state()`, and advance phases with `poll`. `ToastViewport` draws the stack; `Toast` draws one pill; `WithToasts` wraps a screen with its viewport; `ToastIcon` renders a status icon. Springs match Ding (enter 320 / 26, morph 340 / 27, stack 400 / 36). See [Toasts](../guide/33-toasts.md).

`BoxConstraints::new(min_width, max_width, min_height, max_height)` accepts finite nonnegative minima and optional finite maxima. A maximum cannot be smaller than its minimum. `BoxConstraints::tight(width, height)` fixes both dimensions. These constraints apply to the CSS box, rather than Flutter's parent-to-child constraint protocol.

`AspectRatio`, `ClipRRect`, and `Opacity` return `Result<Element, LayoutError>`. Ratios range from `1e-6` through `1e6`. Radii must be finite and nonnegative. Opacity must be finite and between zero and one.

`Align` has no Flutter `widthFactor` or `heightFactor`. Give the wrapper dimensions or a flex allocation when it needs extra space. `Expanded` must be a direct child of a flex container. It implements a tight flex allocation, with no `Flexible` loose-fit equivalent.

`Stack` assigns overlap placement to the collection passed to its constructor. Appending `.child(...)` afterward uses ordinary grid placement. Positioned children do not contribute to intrinsic size. A stack containing only positioned children needs explicit dimensions or a parent allocation.

## Controls

| Builder                                            | Shared value and events                                                                                                                                                                                                                  | AppKit widget                             | Web element                                                                     |
| -------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------- | ------------------------------------------------------------------------------- |
| `Form()`                                           | `.action(...)`, `.method(...)`, `.enctype(...)`, `.novalidate(...)`, `.on_submit(Fn())`                                                                                                                                                  | Submit-coordinating `NSView`              | `form`                                                                          |
| `HiddenInput(name, value)`                         | `.name(...)`, `.value(...)`                                                                                                                                                                                                              | Hidden non-visual node                    | `input[type="hidden"]`                                                          |
| `Button(label)`                                    | `.on_press(Fn())`, `.submit()`, `.button_type(...)`                                                                                                                                                                                      | `NSButton`                                | `button` (`type="button\|submit\|reset"`)                                       |
| `Pressable(label)`                                 | Accessible label and decorative children. `.on_press(Fn())`, `.href(...)`, `.target(...)`, `.rel(...)`                                                                                                                                   | Flipped `NSButton` with child hit routing | `button` or `a` (when `href` is set)                                            |
| `TextInput()`                                      | `.name(...)`, `.required(...)`, `.pattern(...)`, `.value(...)`, `.on_change(Fn(&str))`, `.keyboard(...)`, `.min(...)`, `.max(...)`, `.read_only(...)`, `.max_length(...)`, `.capitalize(...)`, `.autocorrect(...)`, `.submit_label(...)` | `NSTextField`                             | Text `input`; `date`, `time`, or `datetime-local` for a date or time `keyboard` |
| `PasswordInput()`                                  | The same single-line text contract, with masked display                                                                                                                                                                                  | `NSSecureTextField`                       | Password `input`                                                                |
| `TextArea()`                                       | Several lines of text. `.name(...)`, `.required(...)`, `.value(...)`, `.on_change(Fn(&str))`, `.read_only(...)`, `.max_length(...)`, `.capitalize(...)`, `.autocorrect(...)`                                                             | `NSTextView` in an `NSScrollView`         | `textarea`                                                                      |
| `Select()`                                         | `.name(...)`, `.required(...)`, `.multiple(...)`, `.value(...)`, `.option(...)`, `.option_item(SelectOption)`, `.on_change(Fn(&str))`                                                                                                    | `NSPopUpButton`                           | `select` with `<optgroup>` and `<option>`                                       |
| `NumberInput()`                                    | `.name(...)`, `.required(...)`, `.min(...)`, `.max(...)`, `.step(...)`, `.value(...)`, `.on_change(Fn(&str))`                                                                                                                            | Numeric `NSTextField`                     | `input[type="number"]`                                                          |
| `DatePicker()`, `TimePicker()`, `DateTimePicker()` | `.name(...)`, `.required(...)`, `.min(...)`, `.max(...)`, `.value(...)`, `.on_change(Fn(&str))`                                                                                                                                          | ISO 8601 `NSTextField`                    | `input[type="date\|time\|datetime-local"]`                                      |
| `FileInput()`                                      | `.name(...)`, `.required(...)`, `.accept(...)`, `.multiple(...)`, `.value(...)`, `.on_change(Fn(&str))`                                                                                                                                  | Document-picker control                   | `input[type="file"]`                                                            |
| `ColorPicker()`                                    | `.name(...)`, `.required(...)`, `.value(...)`, `.on_change(Fn(&str))`                                                                                                                                                                    | `NSColorWell` / color field               | `input[type="color"]`                                                           |
| `Switch(checked)`                                  | `.name(...)`, `.value(...)`, `.on_toggle(Fn(bool))`                                                                                                                                                                                      | `NSSwitch`                                | Checkbox `input` with switch role                                               |
| `Checkbox(checked)`                                | `.name(...)`, `.value(...)`, `.indeterminate(bool)`, `.on_toggle(Fn(bool))`                                                                                                                                                              | Switch-type `NSButton`                    | Checkbox `input` (supports indeterminate mixed state)                           |
| `Radio(group, checked)`                            | `.name(...)`, `.value(...)`, `.on_toggle(Fn(bool))` proposes selection                                                                                                                                                                   | Radio-type `NSButton`                     | Radio `input`                                                                   |
| `Slider(state)`                                    | `.name(...)`, `.on_value_change(Fn(f64))`                                                                                                                                                                                                | `NSSlider`                                | Range `input`                                                                   |
| `LinearProgressIndicator(progress)`                | Determinate fraction or indeterminate animation                                                                                                                                                                                          | Bar `NSProgressIndicator`                 | `progress`                                                                      |
| `ActivityIndicator(running)`                       | Running or stopped animation                                                                                                                                                                                                             | Spinning `NSProgressIndicator`            | Styled `span` with progress role                                                |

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

Applications own whether an overlay is open. `on_dismiss` is a request to close, from Escape or a press outside, and the overlay closes when the next tree says so. The web and the terminal present overlays fully, macOS and iOS show a sheet and a system popover, Android shows a dialog and a popup window, Linux shows a modal window and a GTK popover, and Windows shows owned popup windows. [Show a dialog or a menu above the screen](../guide/shared/overlays.md#show-a-dialog-or-a-menu-above-the-screen) says what each platform does.

## Vector drawings

Icons, hand-drawn underlines, and chart lines are shapes, not pictures, and a file-based `Image` can't draw them on native platforms. `Vector(view_box)` draws SVG-style paths directly, as native shapes on macOS, iOS, Android, Linux, and Windows, and as inline SVG on the web:

```rust
use leptoskit::prelude::*;

#[component]
fn Underline() -> Element {
	let ink = Color::rgba(0x1e, 0x40, 0xaf, 0xff);
	let stroke = Stroke::new(ink, 3.0).expect("a positive width").round();
	let wave = PathData::parse("M2 6 C20 2 38 9 56 5 S86 2 98 6")
		.expect("valid path data");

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

Basic shapes need no path data: `PathData::rect`, `rounded_rect`, `circle`, `ellipse`, `line`, `polyline`, and `polygon`. `PathData::from_commands` builds a path from absolute `PathCommand` values, for generated geometry such as hand-drawn ink, without formatting a string. `.transform(Affine)` moves, scales, rotates, or skews a path exactly, and `Affine::parse` reads an SVG transform list such as `rotate(45 12 12) translate(2)`.

### Painting

Each `VectorPath` takes an optional `fill(...)` and an optional `stroke(...)`. Both take a `Color` or `Paint::CurrentColor`, which paints with the element's text color, as SVG's `currentColor` does: give the `Vector` a class such as `text-indigo-600`, or let it inherit its parent's, and the icon follows. `.fill_rule(FillRule::Evenodd)` punches holes where shapes nest; the default is SVG's nonzero rule.

`Stroke::new(paint, width)?` has butt caps, miter joins, and a miter limit of 4 unless you set `.cap(...)`, `.join(...)`, `.round()` for both, or `.miter_limit(...)?`. `.dashes(&[4.0, 2.0], offset)?` dashes it, as SVG's `stroke-dasharray` and `stroke-dashoffset`; an odd list repeats, and every dash gets the line's caps. Stroke widths and dashes are in layout units and never scale, so a stretched line stays the same thickness along its length. `.scaling(StrokeScaling::Drawing)` makes them scale with the drawing instead, as SVG strokes do by default; under uneven `Stretch` scaling, native platforms grow them by the square root of the area scale, while the web distorts them with the stretch.

Add several paths with repeated `.path(...)` calls or one `.paths(...)`; later paths paint over earlier ones, and each path paints its fill before its stroke.

### SVG documents

With the `svg` feature, `Drawing::parse_svg(document)` turns an SVG file, such as an icon from your design tool, into a drawing, and `.drawing(...)` puts it on a `Vector`:

```rust
use std::sync::LazyLock;

use leptoskit::prelude::*;

static CHECK: LazyLock<Drawing> = LazyLock::new(|| {
	Drawing::parse_svg(include_str!("check.svg")).expect("the icon imports")
});

#[component]
fn Check() -> Element {
	Vector(ViewBox::UNIT)
		.drawing(CHECK.clone())
		.class("size-6 text-emerald-600")
}
```

The importer reads `<svg>`, `<g>`, `<path>`, `<rect>`, `<circle>`, `<ellipse>`, `<line>`, `<polyline>`, and `<polygon>`, with `viewBox`, `preserveAspectRatio`, nested `transform` attributes, presentation attributes and `style` declarations, CSS colors (hex, `rgb()`, `hsl()`, and named), `currentColor`, `opacity`, `fill-opacity` and `stroke-opacity`, fill rules, every stroke property, `vector-effect="non-scaling-stroke"`, absolute units, and percentages. `<defs>`, `<title>`, `<desc>`, `<metadata>`, and other tools' namespaces are skipped. Group opacity is folded into each shape's colors, which differs from SVG only where shapes in one translucent group overlap.

Anything else that would change how the document looks is an error that names it, never a silently different drawing: gradients and patterns used as paints, text, `<use>`, images, clipping paths, masks, filters, markers, `<style>` sheets, and font-relative units.

### Performance

Parse a path or import a document once, for example in a `LazyLock`, and reuse it. Paths and drawings are shared, immutable values: cloning one copies a pointer, a screen that reuses the same drawing diffs it with a pointer comparison, and native platforms skip redrawing a drawing that hasn't changed. Path data is formatted for the web and the wire once per path, not once per render.

### Frames, clipping, and accessibility

Drawings are not clipped to their frame, so a stroke on the edge of the view box shows in full. Add `overflow-hidden` or a corner radius to clip. A `Vector` cannot have children. Backgrounds, borders, and opacity apply to it as to a `View`; on the web, a border on the `Vector` itself shrinks the drawing's frame to the inside of the border, while native platforms map the drawing onto the whole frame, so draw outlines as paths instead.

A drawing with an `aria_label` is an image to screen readers. One without a label is decoration, and assistive technology skips it.

## React Native mapping

This table covers all 24 entries in the [React Native core component catalog](https://reactnative.dev/docs/components-and-apis), checked on 20 October 2026. An equivalent names a useful shared contract, rather than full React Native property compatibility.

| React Native entry                                                                              | leptoskit mapping or missing foundation                                                                                                                                                                                              |
| ----------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `View`, `Text`, `Image`, `Button`, `ScrollView`, `TextInput`                                    | Shared builders with those names. `TextInput` is single-line; `TextArea` takes several lines.                                                                                                                                        |
| `Switch`, `ActivityIndicator`                                                                   | Real shared controls with those names.                                                                                                                                                                                               |
| `Pressable`                                                                                     | `Pressable`, with activation and pressed styles but no press callbacks, as above.                                                                                                                                                    |
| `TouchableHighlight`, `TouchableOpacity`, `TouchableWithoutFeedback`, `TouchableNativeFeedback` | `Pressable` dims while held, as `TouchableOpacity` does, and `active:` utilities restyle it. The separate components and touch lifecycle are not implemented.                                                                        |
| `FlatList`, `SectionList`, `VirtualizedList`                                                    | `VirtualList` in [`leptoskit_virtual`](../guide/17-virtualized-lists.md) renders only the items a scrolled viewport shows. Section headers, sticky headers, and node reuse are not implemented. `ListView` and `GridView` are eager. |
| `Modal`                                                                                         | `Modal(open)`, `AlertDialog`, and `Sheet` provide top-layer modal presentation, focus capture, Escape dismissal, and backdrop handling across platforms.                                                                             |
| `RefreshControl`                                                                                | Deferred. It needs overscroll gestures and a controlled refresh lifecycle.                                                                                                                                                           |
| `KeyboardAvoidingView`                                                                          | Deferred. It needs host keyboard-occlusion data.                                                                                                                                                                                     |
| `StatusBar`                                                                                     | Deferred host system-UI service.                                                                                                                                                                                                     |
| `InputAccessoryView`                                                                            | Deferred iOS keyboard attachment service.                                                                                                                                                                                            |
| `SafeAreaView`                                                                                  | Deprecated upstream. `*-safe` padding utilities resolve against the host's window insets.                                                                                                                                            |
| `ImageBackground`                                                                               | Deprecated upstream. `Stack` with an `Image` and foreground content supplies the visual composition.                                                                                                                                 |
| `DrawerLayoutAndroid`                                                                           | Deprecated upstream. Use `Sheet` or a file-router drawer navigator.                                                                                                                                                                  |

## Lynx mapping

Lynx separates its small [built-in element vocabulary](https://lynxjs.org/guide/ui/elements-components.html) from composed UI and extended native elements. leptoskit uses the same distinction between primitive rendering behavior and optional composition helpers.

| Lynx element                           | leptoskit contract                                                                                                                                                                                                                                       |
| -------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `view`, `text`, `image`, `scroll-view` | `View`, `Text`, `RichText`, `Image`, and `ScrollView`, with shared Tailwind styling.                                                                                                                                                                     |
| `page`                                 | The host owns the root view and viewport; no extra page builder is required.                                                                                                                                                                             |
| `list`                                 | `VirtualList` in [`leptoskit_virtual`](../guide/17-virtualized-lists.md) renders only the visible items. `ScrollView` and the optional `ListView` helper are eager.                                                                                      |
| `frame`                                | Not implemented.                                                                                                                                                                                                                                         |
| Extended `input`                       | `Form`, `HiddenInput`, `TextInput`, `PasswordInput`, `TextArea`, `Select`, `NumberInput`, `DatePicker`, `TimePicker`, `DateTimePicker`, `FileInput`, and `ColorPicker`.                                                                                  |
| `svg`                                  | `Vector` draws paths and basic shapes with fills, strokes, dashes, and transforms, and imports SVG documents. Gradients, text, clipping, and masks are not supported.                                                                                    |
| Other extended elements                | Refresh gestures, pagers, blur, and embedded web views require additional native contracts. They are not supplied by a styled `View`. Inline URL video uses `Video` plus the `video` plugin; live camera preview uses `Camera` plus the `camera` plugin. |

## Optional Flutter-inspired helpers

The table groups the [Flutter widget index](https://docs.flutter.dev/reference/widgets) and [widget catalog](https://docs.flutter.dev/ui/widgets) by family and says what leptoskit offers for each.

| Flutter family                                          | leptoskit coverage and limits                                                                                                                                                                                                                                                                                                      |
| ------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Basic containers, flex, wrapping, alignment, and sizing | `Row`, `Column`, `Flex`, `Wrap`, `Padding`, `SizedBox`, `ConstrainedBox`, `AspectRatio`, `Align`, `Center`, `Expanded`, and `Spacer`. leptoskit uses CSS box sizing and flex allocation.                                                                                                                                           |
| Overlap and positioning                                 | `Stack` and `Positioned`. No `IndexedStack`, positioned transitions, or directional-inset wrapper.                                                                                                                                                                                                                                 |
| Painting and decoration                                 | `ColoredBox`, rectangular or rounded clips, `Opacity`, backgrounds, borders, shadows, transforms, `Backdrop::glass()`, filled or stroked paths through `Vector`, and immediate-mode 2D GPU painting through `Canvas` (`leptoskit_canvas`).                                                                                         |
| Text and images                                         | `Text`, `Heading`, `RichText` (`SanitizedHtml`), `DefaultTextStyle`, `Image`, `LivePhoto`, and `CanvistEditor`.                                                                                                                                                                                                                    |
| Scrolling                                               | Eager `ScrollView`, `ListView`, and `GridView`, and the lazy `VirtualList` / `MemoVirtualList` from [`leptoskit_virtual`](../guide/17-virtualized-lists.md).                                                                                                                                                                       |
| Visibility and hit behavior                             | Collapsing `Visibility`. No offstage measurement, space-preserving visibility, `IgnorePointer`, or `AbsorbPointer`. Disabled controls do not reproduce those hit-test contracts.                                                                                                                                                   |
| Buttons and selection                                   | `Button`, `Pressable`, `Link`, `Switch`, `Checkbox` (including tri-state `indeterminate`), `Radio`, `Select`, `SegmentedControl`, and `Slider`.                                                                                                                                                                                    |
| Text input and forms                                    | `Form`, `HiddenInput`, `TextInput`, `PasswordInput`, `TextArea`, `Select`, `NumberInput`, `DatePicker`, `TimePicker`, `DateTimePicker`, `FileInput`, and `ColorPicker`, with `name`, `required`, `pattern`, `autocomplete`, and `leptoskit_form` state/validation.                                                                 |
| Progress and communication                              | `LinearProgressIndicator`, `ActivityIndicator`, `Callout`, `Status`, `Alert`, `Toast`, `Tooltip`, `Skeleton*`, `Badge`, `Chip`, and dividers. Chips are decorative.                                                                                                                                                                |
| Cards, list rows, and application layout                | `Card`, `StatCard`, `EmptyState`, `Avatar`, `ListTile`, `AppBar`, and `Scaffold`. Safe-area padding comes from `*-safe` and `*-safe-offset-*` Tailwind utilities.                                                                                                                                                                  |
| Navigation, dialogs, sheets, and menus                  | `Modal`, `Popover`, `AlertDialog`, `Sheet`, `Breadcrumb`, `Pagination`, `Accordion`, plus `Dialog`, `Menu`, `Tabs`, and `ComboBox` from `leptoskit_aria` and file-router Stack/Tabs/Drawer navigators. `ComboBox` keyboard handling is complete on web and terminal.                                                               |
| Animation and motion                                    | Declarative `Motion` / `Pose` / `Spring` / `Easing` (`leptoskit::prelude`), scroll-linked `ViewRange` animations, and `leptoskit_animation` (Reanimated-style shared values, `.entering(...)`, `.exiting(...)`, `.layout_transition(...)`). See [Motion](../guide/32-motion.md) and [Animations](../guide/32-animations.md).       |
| Gestures, drag, and zoom                                | Built-in `Gesture` arena (`.gesture(Gesture::tap / long_press / pan / pinch / fling)`) across web, mobile, and desktop. See [Gestures](../guide/38-gestures.md).                                                                                                                                                                   |
| Accessibility                                           | Every element carries ARIA-shaped props: names, descriptions, roles (including semantic HTML elements on the web), states, range values, live regions, and relationships, mapped onto each platform's accessibility API. Pressables and text inputs require an accessible name; a placeholder is the last resort.                  |
| Async, state, and inherited environment                 | `leptoskit::reactive` (`RwSignal`, `ArcRwSignal`, `Memo`, `Effect`, `Owner`, `provide_context`/`use_context`), `leptoskit::store` (`#[derive(Store, Patch)]`, `ArcStore`), `remember` / `remember_keyed`, `Show`, `For`, `ErrorBoundary`, `Suspense`, `ThemeScope`, and `leptoskit_query`.                                         |
| Styling and platform adaptation                         | Built-in Tailwind, responsive widths, dark mode (`appearance::set`), `[theme]` tokens, `ThemeScope`, custom fonts (`[theme.fonts]`), safe-area padding, `TargetPlatform` / `PlatformSwitch`, and `leptoskit::platform::*` OS integrations (`menu`, `window-state`, `live-activities`, `home-widgets`, `app-shortcuts`, `updater`). |
| Platform views, media, and specialized surfaces         | `Rive`, `Scene3d`, `Canvas`, `Video`, `Camera`, `Map`, `LivePhoto`, `CanvistEditor`, and `leptoskit_watch` for watch faces/tiles/complications.                                                                                                                                                                                    |

## First-party UI crates

Higher-level component families ship as dedicated first-party crates (many also re-exported through Cargo features on `leptoskit`):

| Crate                                                               | `leptoskit` feature | Provides                                                                                                                                                               | Guide                                                                 |
| ------------------------------------------------------------------- | ------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------- |
| `leptoskit_aria`                                                    | `aria`              | Headless WAI-ARIA `DisclosureButton`, `DisclosurePanel`, `ToggleButton`, `Tabs`, `RadioGroup`, `Field`, `Dialog`, `Menu`, `ComboBox`                                   | [Accessible components](../guide/16-accessible-components.md)         |
| `leptoskit_form`                                                    | `form`              | Headless form state, sync validation, blur/submit lifecycle, and ARIA field wiring                                                                                     | [Forms](../guide/19-forms.md)                                         |
| `leptoskit_table`                                                   | `table`             | Typed columns, filtering, sorting, pagination, and accessible `DataTable`                                                                                              | [Tables](../guide/18-tables.md)                                       |
| `leptoskit_virtual`                                                 | `virtual`           | Windowed `Virtualizer`, `VirtualList`, and `MemoVirtualList` for huge lists                                                                                            | [Virtualized lists](../guide/17-virtualized-lists.md)                 |
| `leptoskit_auth_ui`                                                 | `auth-ui`           | Drop-in sign-in, passkey, OAuth, MFA, session, and organization screens                                                                                                | [Sign-in](../guide/23-sign-in.md)                                     |
| `leptoskit_agent_ui`                                                | `agent-ui`          | Runtime agent-authored Markdown UIs with components, formulas, charts, and actions                                                                                     | [Agent-written interfaces](../guide/31-agent-interfaces.md)           |
| `leptoskit_mcp_ui`                                                  | `mcp-ui`            | `ConnectAi` button/modal, connected apps list, and Personal Access Token controls                                                                                      | [MCP servers](../guide/43-mcp.md)                                     |
| [`leptoskit_skribble`](https://crates.io/crates/leptoskit_skribble) | —                   | Hand-drawn ink frames, cards, glass rims, and sketch typography styling; external, maintained by [skribble](https://openbudgetfun.github.io/skribble/guides/leptoskit) | [Brand](../brand.md)                                                  |
| `leptoskit_rive`                                                    | `rive`              | Bounded Rive `.riv` assets and `Rive` state-machine playback                                                                                                           | [Rive animations](../guide/20-rive.md)                                |
| `leptoskit_3d`                                                      | `3d`                | GPU glTF 2.0 scenes, toon/ink/relief-print shading, and `Scene3d`                                                                                                      | [3D scenes](../guide/33-3d-scenes.md)                                 |
| `leptoskit_canvas`                                                  | `canvas`            | Immediate-mode 2D GPU canvas scenes for `Canvas`                                                                                                                       | —                                                                     |
| `leptoskit_canvist`                                                 | —                   | Rich document editor surface for `CanvistEditor`                                                                                                                       | —                                                                     |
| `leptoskit_watch`                                                   | —                   | Compact watch UI API (pages, tiles, glances, complications) for Wear OS and watchOS                                                                                    | [watchOS](../platforms/watchos.md), [Wear OS](../platforms/wearos.md) |

## Backend availability

Web renders semantic DOM controls through `leptoskit_web`, including async server rendering, single-pass hydration, and selective islands. macOS renders real AppKit widgets, iOS renders UIKit views, Android renders Android views, Linux renders GTK 4 widgets, Windows renders Win32 common controls, and the terminal renders an interactive cell grid. The headless backend verifies the shared tree and layout without OS widgets.

Every backend crate and every generated macOS, iOS, Android, Windows, and Linux app renders the full set of built-in widget kinds (media and 3D views such as `Scene3d`, `Video`, `Camera`, `Map`, and `LivePhoto` require their corresponding runtime plugins). HarmonyOS (experimental) draws a smaller subset. [Platforms](../platforms/readme.md) lists each platform's exact capabilities and gaps.

The [CSS coverage reference](css-coverage.md) records engine and utility limits. In particular, the grid engine does not yet implement full right-to-left grid placement. Flex cross-axis alignment does follow its direction.
