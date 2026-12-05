# Code reuse across platforms

A shared screen returns an `Element` tree built with leptoskit components. Native surfaces and the optional Leptos web renderer consume the same tree. Application code can share its screen construction, state, and callbacks without a second HTML implementation.

## One screen function

```rust
use leptoskit::prelude::*;

#[component]
pub fn Counter(count: usize, increment: impl Fn() + Send + Sync + 'static) -> Element {
	View()
		.class("w-full gap-4 p-6 md:flex-row")
		.child(Text(format!("Count: {count}")).class("text-3xl font-bold"))
		.child(
			Button("Increment")
				.class("rounded-lg bg-indigo-500 px-4 py-2 text-white")
				.on_press(increment),
		)
}
```

The [built-in primitives](../reference/components.md) are uppercase Rust builder functions. Each returns an `Element` with the common layout, props, and event vocabulary. Use `View` plus Tailwind for visual composition. Optional layout and presentation functions live under `components::helpers`. Interactive builders become real platform controls, or DOM controls on the web, and your app owns their values.

The built-in class compiler interprets the supported Tailwind subset. Native resolution produces Yoga styles and widget props. Web rendering generates CSS for the same declarations. [CSS coverage](../reference/css-coverage.md) records the supported behavior and limits.

## Native rendering

The native host commits the shared screen and forwards platform events:

```rust
use leptoskit::native::HeadlessBackend;
use leptoskit::prelude::*;

let mut surface = NativeSurface::new(HeadlessBackend::new());
surface.set_viewport(390.0, 844.0);
surface.set_root(&Counter(0, || println!("increment")));
```

Swap `HeadlessBackend` for a platform backend to draw real widgets: `AppKitBackend`, `UIKitBackend`, `AndroidBackend`, `GtkBackend`, or `WindowsBackend`. The headless backend checks the tree, layout, and widget changes without drawing anything, which is what tests use. The apps `leptoskit new` generates create the surface for you.

The host rebuilds the tree when application state changes. The surface retains unresolved classes and updates responsive layout when the host calls `set_viewport`. `set_dark_mode` updates dark variants. Repeated environment values do not trigger a new commit.

## Web rendering

Enable `leptoskit`'s `web` (or `csr`/`hydrate`/`ssr`) feature and mount the same screen function directly to the browser DOM:

```rust
use leptoskit::prelude::*;

pub fn mount_browser_root() {
	let count = RwSignal::new(0usize);
	leptoskit::web::mount_element_to_body(move || {
		Counter(
			count.get(),
			move || count.update(|count| *count += 1),
		)
	})
	.forget();
}
```

The owned `leptoskit_web` renderer maps the shared controls to semantic DOM elements, connects the shared event handlers, and handles fine-grained keyed reconciliation, Async SSR, and single-pass hydration directly on top of `leptoskit_reactive`. Browser media queries update responsive classes without rebuilding the tree. Yoga computes native frames. The browser computes web layout. Font metrics and unsupported CSS behavior can differ between them.

## Platform boundaries

The screen tree is shared. The host still owns its window, run loop, viewport, appearance updates, asset locations, and application lifecycle. Every native backend sends press, text change, submit, focus, blur, toggle, and value change events. Scroll events come from every native backend and the web, but not yet from the generated macOS, iOS, and Android apps, which also draw only ten components; see [platforms](readme.md#generated-apps-and-backend-crates). [Rive](../guide/20-rive.md) renders trusted vector files across the web and native hosts.

`NativeKind::Custom` and `NativeProps::extra` belong to platform integrations. The web renderer rejects custom native widgets. It also rejects children of `Image` and `TextInput`, which map to void HTML controls.

`Image` takes a source each platform must be able to load. An [`asset://` source](../guide/36-assets.md) names a file in your `assets/` folder and loads on every platform. Beyond that, native platforms load a local path or `file://` URL and the browser a URL, so a small function that picks the source per platform keeps those screens shared.

## Shared layers

| Layer                             | Shared implementation                             |
| --------------------------------- | ------------------------------------------------- |
| Components and callbacks          | `leptoskit::components` and `Element`             |
| Reactive graph and stores         | `leptoskit_reactive`                              |
| Tailwind parsing and declarations | `leptoskit_native::tailwind`                      |
| Native layout and reconciliation  | `leptoskit_yoga` and `leptoskit_native`           |
| Browser DOM, SSR, and islands     | `leptoskit_web` (re-exported at `leptoskit::web`) |
| Native wasm runtime and updates   | `leptoskit_wasm` and `leptoskit_codepush`         |
| Configuration                     | `leptoskit_config`                                |

The [shared component guide](../guide/07-shared-components.md) covers class validation, typed base styles, controls, and scrolling. The [platform probe](https://github.com/leptoskit/leptoskit/tree/main/examples/platform_probe) exercises native runtime and update contracts. It does not substitute for a platform widget backend or CSS conformance tests.
