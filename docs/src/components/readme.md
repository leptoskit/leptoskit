# Component gallery

Every component in leptoskit is a Rust builder function exported from `leptoskit::prelude` (and `leptoskit::components`) that returns an `Element`. You write a screen once with Tailwind classes; on the web it renders real semantic HTML elements (including server rendering and hydration), and on macOS, iOS, Android, Linux, Windows, the terminal, HarmonyOS (experimental), and Wear OS / watchOS (experimental) it commits native widgets laid out by `leptoskit_yoga`.

Every section below embeds the real WebAssembly build of that studio so you can type, select, toggle, open dialogs, and submit forms directly in the browser. Each builder's full contract is in the [component API reference](../reference/components.md).

<Cards>
	<Card title="Forms and inputs" href="forms.md">
		Native `<form>`, `<select>`, `<input>` types (`text`, `password`, `number`, `date`, `time`, `file`, `color`, `hidden`), indeterminate checkboxes, radio groups, and progressive enhancement.
	</Card>
	<Card title="Overlays and feedback" href="overlays.md">
		`Modal`, `Popover`, `AlertDialog`, `Sheet`, `Tooltip`, `Callout`, `Status`, `Toast`, progress indicators, and loading skeletons.
	</Card>
	<Card title="Navigation and layout" href="navigation.md">
		`Breadcrumb`, `SegmentedControl`, `Pagination`, `Accordion`, `Avatar`, `Link` with `target`/`rel`, `StatCard`, and `EmptyState`.
	</Card>
	<Card title="Rich content and data" href="content.md">
		Sanitized `RichText` HTML fragments, `Heading` hierarchy, `Vector` SVG paths, `Image`, and accessible tables and virtualized lists.
	</Card>
</Cards>

## Try the core component studio live

The studio below combines the core controls — text fields, switches, checkboxes, radio buttons, a slider, a password field, progress indicators, a layered `Stack`, a custom `Pressable`, and a scrolling preview list — running live in WebAssembly. Switch the toolbar to **AppKit** to inspect the same Rust tree rendered with real macOS AppKit widgets.

<Gallery>
	<Play app="gallery" start="?screen=components" title="Component studio" description="The component studio with native input controls, a layered composition, a custom purple button, and a scrolling preview list." width="1200" height="800" native="https://f002.backblazeb2.com/file/leptoskit/docs/component-studio.png">Shared builders compose real native controls, typed layouts, clipping, decorative labels, and an eager scrolling list. Drag the slider, tick a box, or add a preview.</Play>
</Gallery>

## Component families at a glance

| Category                               | Primitives & UI kit builders                                                                                                                                                                                          | Web output                                                                            | Native & terminal output                                           |
| -------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- | ------------------------------------------------------------------ |
| [Forms and inputs](forms.md)           | `Form`, `HiddenInput`, `TextInput`, `PasswordInput`, `TextArea`, `NumberInput`, `Select`, `DatePicker`, `TimePicker`, `DateTimePicker`, `FileInput`, `ColorPicker`, `Switch`, `Checkbox`, `Radio`, `Slider`, `Button` | Real `<form>`, `<select>`, `<optgroup>`, `<textarea>`, `<input type="…">`, `<button>` | Platform text/choice/picker controls; terminal editors & selectors |
| [Overlays and feedback](overlays.md)   | `Modal`, `Popover`, `AlertDialog`, `Sheet`, `Tooltip`, `Callout`, `Status`, `Toast`, `LinearProgressIndicator`, `ActivityIndicator`, `Skeleton`, `SkeletonCircle`, `SkeletonText`                                     | Top-layer `<dialog>`, `[popover]`, `role="status"` / `alert`, `<progress>`            | Sheets, dialogs, popovers, native progress bars & spinners         |
| [Navigation and layout](navigation.md) | `View`, `ScrollView`, `Pressable`, `Link`, `Breadcrumb`, `SegmentedControl`, `Pagination`, `Accordion`, `Avatar`, `StatCard`, `EmptyState`                                                                            | `<nav>`, `<a href target rel>`, `<button>`, semantic landmarks                        | Native containers, scroll views, pressables, external link opener  |
| [Rich content and data](content.md)    | `Text`, `Heading`, `RichText` (`SanitizedHtml`), `Vector`, `Image`, `Rive`, `Video`, `Camera`, `Scene3d`                                                                                                              | Sanitized HTML fragment, `<h1>`–`<h6>`, inline `<svg>`, `<img>`, `<video>`            | Native text fallback, CoreGraphics/Skia/Cairo paths, native media  |

For the complete contract of every primitive, layout helper, and accessibility guarantee, see the [component API reference](../reference/components.md) and the [shared components guide](../guide/07-shared-components.md).
