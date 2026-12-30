# Components & UI Kit

Every leptoskit component returns an `Element` (or `impl IntoView` for fragments) constructed with typed Rust builder calls. Import the common set with `use leptoskit::prelude::*;` (or helper builders from `leptoskit::components::helpers::*`).

## Built-in primitives

| Component           | Constructor                                 | Purpose & key methods                                                                                                                                                       |
| ------------------- | ------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `View`              | `View()`                                    | Flex/grid container (`column` by default). `.class(...)`, `.child(...)`, `.children(...)`, `.backdrop(...)`, `.scroll_offset(...)`                                          |
| `Text`              | `Text(content)`                             | Styled text label (static string or reactive `move \|\| ...`). Supports rich inline `.spans(vec![TextSpan::new(...)])`                                                      |
| `Button`            | `Button(label)`                             | Native button control. `.on_press(...)`, `.enabled(...)`, `.button_type(ButtonType::Submit)`                                                                                |
| `Pressable`         | `Pressable(label)`                          | Accessible interactive container wrapping decorative children (supports `active:` styles and keyboard activation). `.on_press(...)`; use `.gesture(...)` for long press/pan |
| `Link`              | `Link(label, href)`                         | Semantic navigation/external link (requires `leptoskit/links` for native external URLs). `.target(...)`, `.download(...)`                                                   |
| `ScrollView`        | `ScrollView()`                              | Vertical (or `.horizontal(true)`) scrolling container. `.scroll_offset(...)`, `.on_scroll(...)`                                                                             |
| `Image`             | `Image(source)`                             | Image view (`asset://...`, `file://...`, or web URL). Always supply `.aria_label(...)` / `.accessibility_label(...)` unless `.aria_hidden(true)`                            |
| `Vector`            | `Vector(view_box)`                          | Resolution-independent vector path graphic (`ViewBox`, `.path(...)`)                                                                                                        |
| `Rive`              | `Rive(playback)`                            | Vector Rive animation playback (`leptoskit/rive`, `Asset::new(...)` + `Playback`)                                                                                           |
| `Scene3d`           | `Scene3d(scene_id)`                         | GPU glTF 3D surface (`leptoskit/3d` — WebGPU/WebGL2, Metal, OpenGL ES/Vulkan)                                                                                               |
| `Canvas`            | `Canvas(canvas_id)`                         | Immediate-mode 2D GPU canvas surface (`leptoskit/canvas`)                                                                                                                   |
| `Video` / `Camera`  | `Video(player_id)` / `Camera(session_id)`   | Host-owned media surfaces bound to `video` / `camera` runtime plugins                                                                                                       |
| `Map` / `LivePhoto` | `Map(session_id)` / `LivePhoto(session_id)` | Native MapKit / Google Maps (`maps` plugin) and Apple `PHLivePhotoView` (`live-photo` plugin)                                                                               |
| `CanvistEditor`     | `CanvistEditor(editor_id)`                  | Experimental rich text & ink canvas editor (`leptoskit_canvist`, web only)                                                                                                  |
| `Splash`            | `Splash()`                                  | Launch splash screen surface                                                                                                                                                |
| `Modal` / `Popover` | `Modal(open)` / `Popover(anchor_id, open)`  | Top-layer dialog (`<dialog>` / sheet / modal window) and anchored popover. Chain `.on_dismiss(...)`                                                                         |

## Form & input controls

| Component                                       | Constructor                                                        | Key methods                                                                                                                                                    |
| ----------------------------------------------- | ------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Form`                                          | `Form()`                                                           | Semantic form container. `.on_submit(...)`                                                                                                                     |
| `TextInput`                                     | `TextInput()`                                                      | Single-line text input. `.value(...)`, `.placeholder(...)`, `.keyboard(Keyboard::Email\|Number\|Date\|Time\|DateTime)`, `.on_change(...)`, `.on_submit(...)`   |
| `PasswordInput`                                 | `PasswordInput()`                                                  | Masked password field backed by secure native text field                                                                                                       |
| `TextArea`                                      | `TextArea()`                                                       | Multi-line text field. `.rows(...)`, `.value(...)`, `.on_change(...)`                                                                                          |
| `HiddenInput`                                   | `HiddenInput(name, value)`                                         | Hidden HTML form field                                                                                                                                         |
| `Select`                                        | `Select()`                                                         | Native dropdown/picker (`.option(...)`, `.value(...)`, `.on_change(...)`)                                                                                      |
| `NumberInput`                                   | `NumberInput()`                                                    | Numeric input with `.min(...)`, `.max(...)`, `.step(...)`, `.on_value_change(...)`                                                                             |
| `DatePicker` / `TimePicker` / `DateTimePicker`  | `DatePicker()` / `TimePicker()` / `DateTimePicker()`               | ISO 8601 date/time pickers (native pickers on web; formatted text inputs on native)                                                                            |
| `FileInput`                                     | `FileInput()`                                                      | File picker input on web and terminal (`.accept(...)`, `.multiple(...)`); draws nothing in native apps, use a `Button` with `leptoskit_plugin_document_picker` |
| `ColorPicker`                                   | `ColorPicker()`                                                    | Color value picker                                                                                                                                             |
| `Switch` / `Checkbox` / `Radio`                 | `Switch(checked)` / `Checkbox(checked)` / `Radio(group, checked)`  | Controlled boolean/choice controls (`RadioGroup`). `.on_toggle(...)`, plus `.indeterminate(bool)` on `Checkbox` for tri-state display                          |
| `Slider`                                        | `Slider(state)`                                                    | Range slider taking `SliderState::new(min, max, value, step)?`. `.on_value_change(...)`                                                                        |
| `LinearProgressIndicator` / `ActivityIndicator` | `LinearProgressIndicator(progress)` / `ActivityIndicator(running)` | Determinate/indeterminate progress bar (`Progress`) and platform loading spinner                                                                               |
| `RichText` / `SanitizedHtml`                    | `RichText(html)` / `SanitizedHtml(html)`                           | Sanitized HTML fragment on web; safe plain-text extraction on native and terminal                                                                              |

## Composable UI kit, toasts, motion & helpers

Available from `leptoskit::prelude::*` and `leptoskit::components::helpers::*`:

- **Layout helpers:** `Row()`, `Column()`, `Flex(dir)`, `Wrap()`, `Grid(cols)`, `Padding(insets)`, `SizedBox(w, h)`, `Align(align)`, `Center()`, `Expanded(child)`, `Spacer()`, `Stack(children)`, `Positioned(insets, child)`, `Divider()`, `VerticalDivider()`, `Card()`, `Badge(label)`, `Chip(label)`, `ListTile(leading, content, trailing)`, `AppBar(title)`, `Scaffold(app_bar, body, bottom_bar)`, `ListView()`, `GridView(cols)`, `Heading(level, text)`, `Status(text)`, `Alert(text)`.
- **Overlays, feedback & toasts:** `AlertDialog(...)`, `Sheet(...)`, `Tooltip(anchor_id, text, open)` (**3 arguments**; chain `.on_dismiss(...)`), `Callout(tone, title, body)`, `Skeleton(w, h)` / `SkeletonCircle(d)` / `SkeletonText(lines)`, `EmptyState(...)`, plus Ding-inspired toasts (`Toaster`, `ToastViewport`, `WithToasts`, `Toast`, `ToastIcon`).
- **Navigation & display:** `Accordion(...)`, `Breadcrumb(items)`, `Pagination(...)`, `SegmentedControl(...)`, `Avatar(name, image_source, size)`, `StatCard(...)`.
- **Reveal scrolling:** `let req = Reveal::new();` + `.reveal_on(&req, ScrollAlign::Nearest)` + `req.request()`.
- **Built-in motion & gestures:** `.motion(Motion::enter(Pose::new()...).spring(Spring::GENTLE))`, `.stagger(...)`, `.gesture(Gesture::pan()...)`.

```rust
use leptoskit::prelude::*;

#[component]
pub fn TipDemo(open: RwSignal<bool>) -> Element {
	View()
		.class("gap-2")
		.child(
			Button("Info")
				.id("info-btn")
				.on_press(move || open.update(|v| *v = !*v)),
		)
		.child(
			Tooltip("info-btn", "Keyboard shortcuts: Cmd+K", open.get())
				.on_dismiss(move || open.set(false)),
		)
}
```

## Reactive control flow & optimization

| Primitive       | Usage                                                  | Behavior                                                                   |
| --------------- | ------------------------------------------------------ | -------------------------------------------------------------------------- |
| `Show`          | `Show(move \|\| cond.get(), \|\| Panel())`             | Conditionally renders child; add `.fallback(\|\| ...)` for the else branch |
| `For`           | `For(move \|\| items.get(), \|i\| i.id, \|i\| Row(i))` | Keyed list reconciler (LIS on web, keyed diff on native)                   |
| `ErrorBoundary` | `ErrorBoundary(\|\| body(), \|err\| Alert(err))`       | Catches recoverable fallible child errors                                  |
| `Suspense`      | `Suspense(\|\| loading(), \|\| async_view())`          | Coordinates async resources and SSR streaming fallback                     |
| `ThemeScope`    | `ThemeScope(theme, \|\| content())`                    | Overrides `[theme]` tokens for a subtree                                   |
| `Element::memo` | `Element::memo(dep_key, \|\| expensive_subtree())`     | Skips rebuilding an unchanged subtree when `dep_key` is equal              |

## Custom components (`#[component]`, `#[derive(Props)]`, `#[slot]`)

```rust
use leptoskit::prelude::*;

#[slot]
#[derive(Clone)]
pub struct PanelAction {
	#[prop(into)]
	pub label: String,
	#[prop(default = false)]
	pub primary: bool,
}

#[derive(Props)]
pub struct PanelProps {
	#[prop(into)]
	pub title: String,
	#[prop(optional, into)]
	pub subtitle: Option<String>,
	#[prop(slot)]
	pub actions: Vec<PanelAction>,
	#[prop(optional)]
	pub children: Children,
}

#[component]
pub fn Panel(props: PanelProps) -> Element {
	let mut root = View()
		.class("gap-3 rounded-xl border border-slate-200 p-4")
		.child(Text(props.title).class("text-lg font-semibold"));
	if let Some(sub) = props.subtitle {
		root = root.child(Text(sub).class("text-sm text-slate-500"));
	}
	root.children(props.children).children(
		props.actions.into_iter().map(|a| {
			Button(a.label).class(if a.primary {
				"bg-indigo-600 text-white px-3 py-1.5 rounded-lg"
			} else {
				"bg-slate-100 text-slate-900 px-3 py-1.5 rounded-lg"
			})
		}),
	)
}
```

Supported `#[prop(...)]` attributes: `into`, `optional`, `optional_no_strip`, `default = <expr>`, `slot`. Use `#[component(props)]` when the prop parameter is not named `props`.

## Key `Element` methods

- **Layout & style:** `.class("...")`, `.background(...)`, `.opacity(...)`, `.backdrop(...)`, `.transition(...)`, `.entering(...)`, `.exiting(...)`, `.layout_transition(...)`, `.motion(...)`, `.stagger(...)`, `.gesture(...)`.
- **Events:** `.on_press(...)`, `.on_change(...)`, `.on_toggle(...)`, `.on_value_change(...)`, `.on_submit(...)`, `.on_focus(...)`, `.on_blur(...)`, `.on_key(...)`, `.on_scroll(...)`.
- **Identity & a11y:** `.id("...")`, `.test_id("...")`, `.aria_label("...")` / `.accessibility_label("...")`, `.aria_labelled_by(["id"])`, `.role(Role::...)`, `.aria_live(Live::Polite|Assertive)`, `.focused(...)`, `.focus_on(&req)`, `.reveal_on(&req, ScrollAlign::Nearest)`, `.aria_hidden(true)`. Class `sr-only` keeps words for screen readers only.

## First-party UI crates

| Crate                                                               | `leptoskit` feature | Purpose                                                                                                                                                                |
| ------------------------------------------------------------------- | ------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `leptoskit_aria`                                                    | `aria`              | Headless accessible behaviors (`ComboBox`, `Dialog`, `Tabs`, `RadioGroup`, `Field`, `Menu`, `DisclosureButton`, `ToggleButton`)                                        |
| `leptoskit_form`                                                    | `form`              | Typed form state, validation, blur/submit lifecycle, and ARIA field wiring                                                                                             |
| `leptoskit_table`                                                   | `table`             | Headless sortable, filterable, paginated data tables (`DataTable`)                                                                                                     |
| `leptoskit_virtual`                                                 | `virtual`           | Windowed `Virtualizer`, `VirtualList`, and `MemoVirtualList` for huge lists                                                                                            |
| `leptoskit_agent_ui`                                                | `agent-ui`          | Safe runtime generative UI from agent Markdown (components, formulas, charts, controls, actions)                                                                       |
| `leptoskit_auth_ui`                                                 | `auth-ui`           | Drop-in and ejectable sign-in, passkey, TOTP, account, and OIDC `Consent` screens                                                                                      |
| `leptoskit_mcp_ui`                                                  | `mcp-ui`            | Builder UI for app MCP servers (`ConnectAi`, `ConnectedAiApps`, `PersonalAccessTokens`, `consent_access_levels`)                                                       |
| [`leptoskit_skribble`](https://crates.io/crates/leptoskit_skribble) | —                   | Hand-drawn ink frames, cards, glass rims, and sketch typography styling; external, maintained by [skribble](https://openbudgetfun.github.io/skribble/guides/leptoskit) |
| `leptoskit_rive`                                                    | `rive`              | Bounded Rive `.riv` assets and `Rive` state-machine playback                                                                                                           |
| `leptoskit_3d`                                                      | `3d`                | GPU glTF 2.0 scenes, shaders, and `Scene3d`                                                                                                                            |
| `leptoskit_canvas`                                                  | `canvas`            | Immediate-mode 2D GPU canvas scenes for `Canvas`                                                                                                                       |
| `leptoskit_canvist`                                                 | —                   | Experimental rich canvas text & ink editor (`ink` feature, web)                                                                                                        |
| `leptoskit_watch`                                                   | `watch`             | Compact watch UI API (pages, tiles, glances, complications) for Wear OS and watchOS                                                                                    |
| `leptoskit_l10n`                                                    | `l10n`              | Typed ARB localization with ICU plurals, selects, and RTL direction                                                                                                    |
| `leptoskit_use`                                                     | `hooks`             | Composable reactive hooks (async storage, media queries, debounce, timers, device hooks)                                                                               |
