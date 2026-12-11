# Code reuse across platforms

A shared screen returns an `Element` tree built with leptoskit components. Native surfaces and the leptoskit web renderer (`leptoskit_web`) consume the same tree. Application code can share its screen construction, state, and callbacks without a second HTML implementation.

## One screen function

```rust
use leptoskit::prelude::*;

#[component]
pub fn Counter(
	count: usize,
	increment: impl Fn() + Send + Sync + 'static,
) -> Element {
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

The screen tree is shared. The host still owns its window, run loop, viewport, appearance updates, asset locations, and application lifecycle. Every native backend sends press, text change, submit, focus, blur, toggle, and value change events, and the generated macOS, iOS, Android, Linux, and Windows apps draw all built-in controls; see [platforms](readme.md#generated-apps-and-backend-crates). [Rive](../guide/20-rive.md) renders trusted vector files across the web and native hosts.

`NativeKind::Custom` and `NativeProps::extra` belong to platform integrations. The web renderer rejects custom native widgets. It also rejects children of `Image` and `TextInput`, which map to void HTML controls.

`Image` takes a source each platform must be able to load. An [`asset://` source](../guide/36-assets.md) names a file in your `assets/` folder and loads on every platform. Beyond that, native platforms load a local path or `file://` URL and the browser a URL, so a small function that picks the source per platform keeps those screens shared.

## Use a different file on one platform

Sometimes one piece of UI should differ on one platform. Say a greeting component should use iOS's larger title style, while every other platform keeps the shared version. Rather than filling the shared code with `cfg!` checks, give iOS its own copy of that module.

Route files under `src/routes/` cannot use per-platform names yet (`index.ios.rs` is rejected). For reusable modules — components, helpers, services — declare them with `platform_module!` instead of a plain `mod`:

```rust
leptoskit::platform_module!(pub mod heading = "components/heading");
```

Declare this in your app crate's `src/components/mod.rs` (`water_app` is the app crate of the project in [Creating a project](../guide/02-creating.md)). `"components/heading"` is the module's path relative to `water_app/src`, without the `.rs`. Next to the shared file, add one named for the platform:

```text
water_app/src/components/
├── heading.rs       used by web, Android, macOS, Windows, and Linux
└── heading.ios.rs   used by iOS builds only
```

`heading.ios.rs` must provide everything callers use from `heading.rs`. Here, that is `pub fn text() -> &'static str`:

```rust
pub fn text() -> &'static str {
	"Water"
}
```

Now `leptoskit build --platform ios` compiles `heading.ios.rs`, and every other platform compiles `heading.rs`. Code elsewhere keeps calling `crate::components::heading::text`; it never knows which file it got. The suffixes are `.web.rs`, `.ios.rs`, `.android.rs`, `.macos.rs`, `.windows.rs`, and `.linux.rs`. For a one-off difference inside a route file, use `cfg!(feature = "ios")` instead.

Two pieces make this work. `water_app/build.rs` calls `leptoskit_build::platforms()`, which reads the platform feature the CLI turned on and watches `src/`, so adding or removing an override file triggers a rebuild. And `platform_module!` picks the file for that platform, falling back to the shared one. A module declared with a plain `mod` never looks for overrides, so use `platform_module!` for each module that needs them.

## Add a dependency for one platform

The same features control dependencies. To use a crate only on iOS, make it optional and add it to the `ios` feature in `water_app/Cargo.toml`:

```toml
[dependencies]
serde_json = { version = "1", optional = true }

[features]
ios = ["native", "leptoskit/ios", "dep:serde_json"]
```

Keep the entries the starter put in each feature; add yours after them. Your app compiles to WebAssembly on every native platform, so a dependency added here must build for `wasm32-unknown-unknown`. Crates that call UIKit, Android's Java APIs, or other operating system libraries can't. Put those in the platform's folder, such as `ios/Cargo.toml`, or use a [runtime plugin](plugins.md).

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
