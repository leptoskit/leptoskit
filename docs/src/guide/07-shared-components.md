# Shared components and Tailwind

Build your screen from native primitives such as `View`, `Text`, `Image`, `ScrollView`, `Form`, `Select`, and `Pressable`. These Rust functions return the same `Element` type on native and web. Tailwind expresses layouts and visual composition. The [component API reference](../reference/components.md) lists every primitive, composable UI kit builder, and optional layout helper, and the [component gallery](../components/readme.md) lets you try them live.

```rust
use leptoskit::prelude::*;

#[component]
pub fn Counter(
	count: usize,
	on_increment: impl Fn() + Send + Sync + 'static,
) -> Element {
	View()
		.class("w-full gap-4 p-6 bg-slate-100 dark:bg-slate-950")
		.child(
			Text(format!("Count: {count}"))
				.class("text-3xl font-bold text-indigo-500"),
		)
		.child(
			Button("Increment")
				.class("rounded-lg bg-indigo-500 px-4 py-2 text-white")
				.on_press(on_increment),
		)
}
```

Use builder calls for shared screens and `#[component]` with PascalCase names and `#[derive(Props)]` for reusable components. Every tree is plain Rust checked directly by the compiler, producing the same `Element` tree on web and native platforms.

This page covers components, rendering on each platform, and styling. Three pages under it go further:

- [Screen state](shared/state.md): one value updated without a rebuild, state that survives rebuilds, timers, stores, animation from app code, the app leaving the screen, and saved preferences.
- [Use controls and scrolling](shared/controls.md): text fields, password manager hints, dates and times, several lines of text, and scrolling an element into view.
- [Links, dialogs, and menus](shared/overlays.md): leaving the screen for another site or a file, and what sits above it.

## Define reusable components with `#[derive(Props)]`

`leptoskit::prelude` exports `#[component]`, `#[derive(Props)]`, and `#[slot]`. Annotate an explicit props struct with `#[derive(Props)]` and pass it to an uppercase `#[component]` function so callers can construct it directly or via its compile-time-checked builder:

```rust
use leptoskit::prelude::*;

#[derive(Props)]
pub struct CounterProps<F> {
	pub count: usize,
	pub on_increment: F,
}

#[component]
pub fn Counter<F: Fn() + Send + Sync + 'static>(
	props: CounterProps<F>,
) -> Element {
	View()
		.class("w-full gap-4 p-6 bg-slate-100 dark:bg-slate-950")
		.child(
			Text(format!("Count: {}", props.count))
				.class("text-3xl font-bold text-indigo-500"),
		)
		.child(
			Button("Increment")
				.class("rounded-lg bg-indigo-500 px-4 py-2 text-white")
				.on_press(props.on_increment),
		)
}

let screen = Counter::builder()
	.count(0)
	.on_increment(|| println!("increment"))
	.build();
```

Both `Counter(CounterProps { .. })` and `Counter::builder()...build()` work out of the box, and positional `#[component]` functions remain supported too. The [components, props, and slots reference](../reference/view.md) covers props, slots, children, fragments, and islands.

Flutter-inspired compositions remain optional. Import them from `leptoskit::components::helpers` when useful; the default prelude keeps their functions out of your primary component vocabulary. A row can be `View().class("flex-row")`, and layered content can use a relative `View` with absolute children.

A screen whose root is a `View` or `ScrollView` fills the window's width, as its `<div>` does in a browser, so `items-center` centres content on the screen on every platform. A button centres its label unless you align it with `text-left` or `text-right`.

Tailwind utilities are built into leptoskit. You do not install Tailwind, scan source files, or run a Node build. The compiler parses classes into typed declarations. Native rendering applies those declarations to Yoga and widget props. The optional web renderer emits CSS from the same declarations.

## Commit the screen on native

Create a surface and set its viewport before the first commit:

```rust
use leptoskit::native::HeadlessBackend;
use leptoskit::prelude::*;

let mut surface = NativeSurface::new(HeadlessBackend::new());
surface.set_viewport(390.0, 844.0);
surface
	.set_root(
		&Counter::builder()
			.count(0)
			.on_increment(|| println!("increment"))
			.build(),
	);
```

`HeadlessBackend` lays the screen out without drawing it, which is useful in tests. A real host uses a platform backend instead, such as `AppKitBackend` on macOS or `UIKitBackend` on iOS. The apps `leptoskit new` generates do all of this for you; you only need a surface when you write your own host. Rebuild and commit the screen when your application state changes: native event callbacks update your state, and the host decides when to call `set_root` again.

## Render the same screen on the web

Enable the `web` feature (or `csr`, `hydrate`, `ssr`, `islands`):

```toml
[dependencies]
leptoskit = { version = "0.5.2", features = ["web"] }
```

In the browser, mount your reactive screen with `leptoskit::web::mount_element_to_body`:

```rust
use leptoskit::prelude::*;

#[cfg(all(target_arch = "wasm32", feature = "web"))]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
	let count = RwSignal::new(0usize);
	leptoskit::web::mount_element_to_body(move || {
		Counter::builder()
			.count(count.get())
			.on_increment(move || count.update(|count| *count += 1))
			.build()
	})
	.forget();
}
```

`Counter` is the same component used by the native surface. `leptoskit_web` creates semantic DOM controls, attaches the existing event handlers, and drives fine-grained DOM updates, server rendering, and hydration without any external web framework dependency.

Signals and the hooks in `leptoskit::hooks` (the `use` feature) also work in native apps on iOS, Android, macOS, Windows, and Linux. The view you pass to `leptoskit::guest::mount` runs again when it reads a signal that later changes. A value you bind, and a list or a condition you put in `For` or `Show`, updates on its own: writing the signal is enough, including from an event handler, and you do not call `leptoskit::guest::render()` afterwards. `leptoskit::prelude` carries `RwSignal`, `For`, `Show`, `ErrorBoundary`, `Suspense`, `ThemeScope`, and the reading and writing traits (`Get`, `Set`, `Update`, `With`, and their untracked twins). A hook you scope yourself uses `leptoskit::reactive::Owner`:

```rust
use leptoskit::hooks::use_toggle;
use leptoskit::prelude::*;
use leptoskit::reactive::Owner;

let owner = Owner::new();
let switch = owner.with(|| use_toggle(false));
leptoskit::guest::mount(move || {
	// The view keeps the owner, and with it the hooks, alive.
	let _scope = &owner;
	let toggle = switch.toggle.clone();
	let label = if switch.value.get() { "On" } else { "Off" };
	Button(label).on_press(move || toggle())
});
```

## Combine typed styles and classes

Use typed styles for values that come from application data. Classes override the typed base for properties they set, regardless of builder call order:

```rust
use leptoskit::prelude::*;

let card = View()
	.class("w-20 p-4")
	.with_style(|style| style.width = Dimension::Points(200.0))
	.class("rounded-lg bg-white");
```

The rendered width is 80 logical pixels. Each `.class(...)` call appends utilities. Duplicate tokens are removed. Class string order does not determine precedence. Broad spacing utilities precede axes and individual edges, responsive rules override base rules, and important utilities win. Avoid competing utilities for the same property and variant. Equal-rank conflicts use deterministic lexical order, which is not an upstream Tailwind compatibility guarantee.

Use a trailing `!` for an important utility, such as `p-4!`. The older leading form, `!p-4`, is also accepted.

Keep the source tree when you need responsive behavior. `NativeSurface` retains the source internally and resolves it again after viewport or appearance changes. `Element::resolved` returns a snapshot with its classes removed and is intended for renderer integration.

## Update responsive styles and dark mode

Use the default `sm`, `md`, `lg`, `xl`, and `2xl` variants. `max-*` variants select widths below a breakpoint. Variants can be combined into a range:

```rust
let panel = View().class("p-4 md:max-xl:p-8 xl:flex-row dark:bg-slate-950");

surface.set_root(&panel);
surface.set_viewport(900.0, 600.0);
surface.set_dark_mode(true);
```

`ltr:` and `rtl:` apply a utility only where text runs from left to right, or from right to left. See [Lay out right-to-left languages](./19-localization.md#lay-out-right-to-left-languages).

On native, the host supplies the viewport in logical pixels and calls `set_dark_mode` when appearance changes. The browser uses generated width media queries and `prefers-color-scheme`. Browser resizing does not require rebuilding the screen.

## Let people choose light or dark

Many apps offer a setting with three choices: Light, Dark, and Match device. `dark:` utilities follow the device until your app calls `appearance::set`; from then on they follow the choice, without a reload or a restart:

```rust
use leptoskit::appearance::{self, Appearance};
use leptoskit::prelude::*;

#[component]
pub fn AppearancePicker() -> Element {
	View()
		.class("flex-row gap-2")
		.child(
			Button("Light")
				.on_press(move || appearance::set(Appearance::Light)),
		)
		.child(
			Button("Dark").on_press(move || appearance::set(Appearance::Dark)),
		)
		.child(
			Button("Match device")
				.on_press(move || appearance::set(Appearance::System)),
		)
}
```

`appearance::get()` returns the current choice and is reactive, so a picker can mark the selected option with a binding or `Show`.

- **Web:** the choice marks the page's `<html>` element with `data-lk-appearance="light"` or `"dark"`, which the generated stylesheet reads, and sets its `color-scheme`, so the browser's own form controls and scrollbars match. Match device removes both.
- **macOS, iOS, Android, Linux, Windows, and the terminal:** the next render carries the choice to the host, which resolves `dark:` against it and tells the platform backend, so controls the backend crates draw match too. In the generated macOS, iOS, and Android apps, `dark:` utilities follow the choice, but a label with no colour class and the system's own control chrome still follow the device, so give text an explicit colour, as in `text-slate-900 dark:text-slate-100`.

Remembering the choice is up to your app. Store `Appearance::as_str()` (`"system"`, `"light"`, or `"dark"`) with the [`store` plugin](../platforms/plugin-inventory.md), a cookie, or your own settings, and call `appearance::set` with `stored.parse()` before the first screen renders. A server render can't know the choice, so on the web put the attribute on `<html>` yourself from the stored value to avoid showing the device's appearance first.

The [CSS coverage reference](../reference/css-coverage.md#defaults-and-units) lists breakpoint values, units, and component defaults.

## Style the pressed state

A button that looks the same while you press it feels broken. Add `active:` utilities to a `Button` or `Pressable` to restyle it while it is held down:

```rust
use leptoskit::prelude::*;

#[component]
pub fn AddButton(
	increment: impl Fn() + Send + Sync + 'static,
) -> Element {
	Button("Add one")
		.class(
			"rounded-lg bg-indigo-500 p-4 text-white active:bg-indigo-700",
		)
		.on_press(increment)
}
```

This works on every platform except HarmonyOS. On the web, `active:` compiles to CSS `:active`, and the rendered root listens for touches so that iOS Safari applies it too. On macOS, iOS, Android, Linux, and Windows, the native control reports when the platform starts showing it as pressed, and leptoskit applies the `active:` utilities to that control until it is released. Nothing else re-renders, and the control keeps its widget, accessible name, and role. `active:` rules override responsive and dark-mode rules while they apply, and combine with them, as in `dark:active:bg-indigo-300`.

Each platform decides when a press starts and ends, the same way it does for its own highlight. On the web and macOS, a press lasts until the pointer is released, even after the pointer leaves the control. On iOS and Windows, it ends when the finger or pointer slides away and returns if it comes back. On Android, it ends when the finger slides away. Linux follows GTK's pressed state for the button. Keys show the pressed style where the platform draws one for them: while Space is held on Android and Windows and in most browsers, and briefly on Linux. On macOS and iOS, a key press or VoiceOver activates the control without showing its pressed style.

Controls without `active:` utilities still respond. Every `Pressable`, and every `Button` with its own background, border, or corner radius, dims to 70 percent of its opacity while held. A `Button` without any of those keeps the platform's own pressed highlight instead. Browser buttons have no native chrome, so they always dim. Any `active:` utility replaces the dim; to keep a control unchanged while pressed, repeat a resting value, as in `bg-indigo-500 active:bg-indigo-500`.

`active:` is only valid on `Button` and `Pressable`, the controls whose presses every platform reports. On any other element, `.class` panics and `.try_class` returns an error. Inside a `Pressable`, put the pressed styles on the `Pressable` itself. Text color is inherited, so `active:text-white` on the `Pressable` also recolors any child text that sets no color of its own. To check pressed styles in a test, `WidgetTester::hold` holds a control down and `release` lets it go; see [Testing](08-testing.md).

## Respond to the pointer

On a computer, people look for what a control does by resting the pointer on it, and right-click things to act on them. Three calls cover that, and phones and watches ignore them:

```rust
#[component]
pub fn ClipRow(title: String) -> Element {
	let menu_open = remember(|| false);

	View()
		.class("flex-row items-center gap-3 rounded-lg px-4 py-3 hover:bg-slate-100")
		.on_context_menu(move |_x, _y| {
			menu_open.set(true);
			EventOutcome::Handled
		})
		.child(Text(title.clone()).class("flex-1"))
		.child(
			Pressable(format!("Delete {title}"))
				.tooltip("Delete")
				.class("rounded-md p-2 opacity-60 hover:opacity-100")
				.child(Text("×")),
		)
}
```

- **`hover:` classes** change colours, opacity, and the cursor while the pointer rests on the element. A row stays lit while the pointer is on a button inside it.
- **`focus-visible:` classes** change the same things on the web, while the control has the focus and was reached with the keyboard. Native apps ignore them and draw the platform's own focus ring. There is no `focus:` variant.
- **`.tooltip(…)`** shows a short hint after the pointer rests a moment. It suits icon-only buttons. A keyboard or a finger cannot open it, so give the button its full name too, as `Pressable` takes above.
- **`.on_context_menu(…)`** reports a right-click, with the point in the window. Open a [`Menu`](https://docs.rs/leptoskit_aria/latest/leptoskit_aria/struct.Menu.html) there, and keep every action reachable another way.

What each platform does:

- **Web:** CSS `:hover` behind `@media (hover:hover)`, so touch screens never keep it, the `title` attribute, and the browser's `contextmenu` event.
- **macOS, Windows, and Linux:** the window restyles the element without running your app, and shows the system's own tooltip. On Windows, the menu key opens the menu as well, and on a Mac so does a Control-click.
- **iOS, Android, HarmonyOS, watches, and the terminal:** nothing. The element looks as it does at rest.

To run code when the pointer arrives or leaves, use `.on_hover(|entered| …)`.

## Float controls on glass

Toolbars, sidebars, and floating buttons read best when the content scrolls under them and shows through, frosted. Give the element a translucent background and a backdrop:

```rust
use leptoskit::native::Backdrop;
use leptoskit::prelude::*;

#[component]
pub fn Toolbar() -> Element {
	View()
		.class("flex-row gap-3 rounded-full bg-white/40 px-4 py-2")
		.backdrop(Backdrop::glass())
		.child(Text("Weekend"))
}
```

`Backdrop::glass()` blurs what is behind the element and makes its colours glow; `Backdrop::clear()` blurs less, for panes over photos. `.blur(…)` and `.saturation(…)` tune either, and `.tint(color)` tints the platform's own glass.

What each platform draws:

- **Web:** CSS `backdrop-filter` with the blur and saturation, in every current browser.
- **macOS 26 and iOS 26 and later:** the system's Liquid Glass, in the backdrop's style and tint, rounded like the element. The system picks its own blur.
- **Earlier macOS and iOS:** the system's blur material behind the element.
- **Android, Linux, Windows, the terminal, HarmonyOS, and generated Apple and Android apps:** no blur yet. Only the element's background shows, so choose one that reads on its own.

Keep glass on the controls that float above content, and don't stack glass on glass. With skribble, `WiredGlass` from the external [`leptoskit_skribble`](https://crates.io/crates/leptoskit_skribble) crate, maintained by [skribble](https://openbudgetfun.github.io/skribble/guides/leptoskit), draws a pane with a hand-drawn rim on top of a backdrop.

## Clear the status bar and home indicator

Phones draw system UI over the edges of the screen. Padding utilities with a `safe` value pad by the inset the host reports for each edge, and `safe-offset-*` adds a spacing value to that inset. The names follow the `tailwindcss-safe-area` plugin:

```rust
let screen = ScrollView().class("w-full h-full bg-white").child(
	View().class("min-h-full px-6 pt-safe-offset-4 pb-safe-offset-4 gap-6"),
);
```

`p`, `px`, `py`, `pt`, `pr`, `pb`, and `pl` accept both forms. `UIKitHost` reads the controller view's `safeAreaInsets`. Other native hosts call `NativeSurface::set_safe_area` with the edges covered by system UI, in logical pixels; on Android, those are the window insets for system bars and display cutouts. Desktop windows report no insets, so the padding is just the offset. In a browser, the utilities emit `env(safe-area-inset-*)`, which needs `viewport-fit=cover` in the page's viewport meta tag.

## Validate dynamic classes

Use `.class(...)` for class strings you control. Invalid or unsupported tokens cause a panic with the class and its reason. Use `.try_class(...)` for dynamic input:

```rust
use leptoskit::prelude::*;

pub fn panel(classes: &str) -> Result<Element, ClassError> {
	View().try_class(classes)
}

let error =
	panel("md:focus:bg-red-500").expect_err("`focus-visible` is the variant");
assert_eq!(error.class, "md:focus:bg-red-500");
```

The compiler validates inactive variants too. An unsupported `2xl:columns-2` returns an error even in a narrow viewport. It rejects unknown utilities, invalid values, unsupported variants, and empty breakpoint ranges.
