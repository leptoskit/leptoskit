# Creating a project

`leptoskit new` creates one app that runs in the browser and as a native app on iOS, Android, macOS, Windows, and Linux. You write the screens once; each platform draws them with its own widgets.

```bash
leptoskit new water
cd water
leptoskit dev
```

The starter comes set up to:

- render each page on the server first (`app.render = "ssr"`);
- turn files under `src/routes/` into screens (the `router` plugin);
- lint for the builder style its screens are written in (`[lint]`);
- build with a pinned toolchain (`rust-toolchain.toml`), so its `edition = "2024"` workspace builds even when rustup's default toolchain is older.

`leptoskit dev` builds the app, starts a server at `http://127.0.0.1:3000`, and rebuilds when you save. Open that address and you get the starter:

- **Three screens:** a home screen with an **Add one** button, a Kit tab of the shared controls, and a Platforms tab. The server renders the page as HTML first, and the browser then takes it over, so the button works.
- **The same screens natively:** `dev` also opens them in the iOS Simulator, on an Android emulator, and as a desktop app, on every platform this machine can run, and updates them all when you save.
- **A QR code for your phone:** the LeptosKit app, in `examples/dev_client`, scans it and runs the same guest.

[Building and serving](04-building.md#leptoskit-dev) lists what runs where.

## What's in the project

```text
water/
├── leptoskit.toml        app name, platforms, file router, lint
├── Cargo.toml            the web server package and the workspace
├── src/main.rs           the web server: renders pages and mounts the backend
├── water_app/            your app: screens, components, state
│   ├── build.rs          turns on per-platform files (see below)
│   └── src/
│       ├── lib.rs        entry points: browser, server, and native apps
│       ├── routes.rs     generated from routes/; do not edit by hand
│       ├── routes/
│       │   ├── index.rs       `/` — the home screen
│       │   ├── kit.rs         `/kit` — shared controls
│       │   ├── platforms.rs   `/platforms` — where the app runs
│       │   ├── _layout.rs     the tab bar around every screen
│       │   └── +not-found.rs  unmatched URLs
│       ├── components/   reusable pieces of UI
│       └── services/     app state, such as the counter
├── water_backend/        server-only code, such as GET /api/health
├── water_shared/         types the app and the backend both use
├── web/  assets/         the browser's HTML page and shared files
├── .github/workflows/release.yml
│                         publishes to the stores on a version tag,
│                         once you set them up
├── ios/  android/        a small native app for each phone
│                         platform, each running water_app
└── macos/  windows/  linux/
                          the same for each desktop
```

Most of your work happens in `water_app`. Screens are files under `routes/`; the router plugin regenerates `routes.rs` when you build. The platform folders hold what only that platform needs: its permissions, its startup code, and its native dependencies. Build output goes into `.leptoskit/`, which is ignored by Git.

## Other starters

For a **web-only** project ready to ship to [LeptosKit Cloud](41-leptoskit-cloud.md) with sign-in and Postgres (skipping the mobile and desktop host directories):

```bash
leptoskit new notes --web-only --cloud --auth
```

`--web-only` sets `app.platforms = ["web"]` and omits native runners so builds stay lean. `--cloud` writes a starter `[cloud]` table and defaults `--auth` without `--db` to Postgres instead of SQLite so your local database matches managed cloud Postgres.

For a **marketing site**, **product app**, and **admin console** as separate deployments in one repository:

```bash
leptoskit new shop --frontends
leptoskit new shop --frontends landing,app --web-only --cloud --auth
```

That writes `leptoskit.workspace.toml` and `apps/{landing,app,admin}/` (pass `landing,app,admin` explicitly to name a subset). `--frontends` combines cleanly with `--db`, `--auth`, `--web-only`, and `--cloud` (wiring database and sign-in onto `apps/app`, or the first frontend when `app` is omitted). See [Applications in one workspace](33-workspaces.md#multiple-frontends).

## Make it yours

The starter counter is deliberately plain. Here is a screen that shows what leptoskit is for: one page, drawn by six different toolkits, that tells you which one is drawing it.

### A water tracker

Replace `water_app/src/routes/index.rs` with:

```rust
use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::Counter;

/// Glasses of water in a day's goal.
const GOAL: i32 = 8;

/// Names the route `Home` instead of `Index`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Home;

/// Builds the same screen for the browser and every native app.
#[component]
pub fn Page() -> Element {
	let state = leptoskit::reactive::use_context::<Counter>()
		.expect("the app entry provides Counter before rendering routes");
	let glasses = state.value();
	let filled = glasses.clamp(0, GOAL) as f32 / GOAL as f32;
	let counter = state.clone();

	View()
		.class(
			"min-h-screen items-center justify-center gap-6 p-6 bg-sky-950 text-white",
		)
		.child(Text("Water today").class("text-3xl font-bold"))
		.child(Text(format!("{glasses} of {GOAL} glasses")).class("text-xl"))
		// A progress bar made of two boxes: the inner one is a
		// fraction of the outer one's width.
		.child(View().class("h-3 w-64 rounded-[6px] bg-sky-800").child(
			View().class("h-full rounded-[6px] bg-sky-400").with_style(
				move |style| style.width = Dimension::Percent(filled),
			),
		))
		.child(
			Button("Drink a glass")
				.class(
					"rounded-lg bg-sky-400 px-6 py-3 font-semibold text-sky-950",
				)
				.on_press(move || counter.increment()),
		)
		.child(
			Text(format!("Drawn with {}", toolkit()))
				.class("text-sm text-sky-200"),
		)
}

/// The toolkit that draws this build. Each build turns on exactly one
/// platform feature, so only one branch is compiled in.
fn toolkit() -> &'static str {
	if cfg!(feature = "ios") {
		"UIKit"
	} else if cfg!(feature = "android") {
		"Android views"
	} else if cfg!(feature = "macos") {
		"AppKit"
	} else if cfg!(feature = "windows") {
		"Win32 controls"
	} else if cfg!(feature = "linux") {
		"GTK 4"
	} else {
		"the browser"
	}
}
```

Save, and the page reloads: a dark blue screen titled "Water today", a count of glasses, a progress bar that fills an eighth with each tap of **Drink a glass**, and a line naming the toolkit that drew it ("Drawn with the browser" here, "Drawn with AppKit" in the macOS app).

### What each part does

- **`View`, `Text`, and `Button`** are leptoskit's built-in components. In the browser they become HTML elements. In a native app they become that platform's real controls: `Button` is a `UIButton` on iOS, an `NSButton` on macOS, an Android `Button`, a GTK button, or a Win32 `BUTTON`. Nothing runs in a web view.
- **`.class(...)`** takes Tailwind classes. They are built in: there is no Tailwind install and no CSS build step. In the browser they become CSS; on native, leptoskit's own layout engine applies them, so `items-center`, `gap-6`, and `w-64` lay the screen out the same way everywhere. `with_style` sets a style from a value instead, here the bar's width as a fraction of its track.
- **`Counter`** is the starter's state, in `water_app/src/services/`. The app entry provides it before the router renders; `Page` reads it from context. `on_press` calls `increment`, and the screen is rebuilt from the new value: the browser re-renders it, and a native app commits only the widgets that changed.
- **`cfg!(feature = "ios")`** picks a value per platform. The CLI builds your app with one platform feature turned on: `web`, `ios`, `android`, `macos`, `windows`, or `linux`. Use the feature, not `target_os`: native apps run your code as WebAssembly, so `target_os` is the same on every native platform.

### Why builder calls

<!-- {=builderSyntaxPolicy} -->

Every leptoskit UI tree is written with **typed Rust builder calls** (`View().class("...").child(Text("..."))`), reusable PascalCase `#[component]` functions, and explicit `#[derive(Props)]` / `#[slot]` structs. There is no template macro layer to fight: the Rust compiler, `rust-analyzer`, and `leptoskit lint` (`[lint] markup = "builder"`, the default) check every prop, event handler, Tailwind class, and accessibility requirement directly.

<!-- {/builderSyntaxPolicy} -->

## Run it as a native app

Build the app for a platform with `--platform`:

```bash
leptoskit build --platform macos     # on a Mac: an .app in .leptoskit/macos/
leptoskit build --platform ios       # on a Mac: an iOS app for a device
leptoskit native build ios-simulator # on a Mac: an iOS app for the simulator
leptoskit build --platform android   # an arm64 APK
leptoskit build --platform windows   # on Windows: a Win32 executable
leptoskit build --platform linux     # on Linux: a GTK 4 executable
```

Each build prints where it wrote the app. Apple apps build on a Mac, the Windows app on Windows, and the Linux app on Linux; Android builds anywhere its SDK runs. A native build needs that platform's tools on your machine: Xcode for iOS and macOS, the Android SDK and NDK for Android, the MSVC toolchain on Windows, and GTK 4 on Linux. You can create the project without any of them. [Host projects](../platforms/host-projects.md) lists each platform's requirements and how to open the project in Xcode or Android Studio.

On macOS, open the app:

```bash
open .leptoskit/macos/App.app
```

The same screen appears in a native window, and the last line reads **Drawn with AppKit**.

Every generated platform app renders the full set of built-in widgets. See [Platforms](../platforms/readme.md) for platform-specific capabilities and host notes.

The CLI picks the browser when you don't pass `--platform`. To make another platform the default, create the project with it, for example `leptoskit new water --platform ios`, or change `app.default_platform` in `leptoskit.toml`. Every platform folder is generated either way. `leptoskit new .` creates the project in the current, empty directory, and `--name <NAME>` sets the app name when it differs from the directory. `leptoskit new` never overwrites existing files.

HarmonyOS is not part of this project layout yet. It has its own experimental starter: see [HarmonyOS](../platforms/harmonyos.md).

## Use a different file on one platform

Sometimes one piece of UI should differ on one platform. Say a greeting component should use iOS's larger title style, while every other platform keeps the shared version. Rather than filling the shared code with `cfg!` checks, give iOS its own copy of that module.

Route files under `src/routes/` cannot use per-platform names yet (`index.ios.rs` is rejected). For reusable modules — components, helpers, services — declare them with `platform_module!` instead of a plain `mod`:

```rust
leptoskit::platform_module!(pub mod heading = "components/heading");
```

Declare this in `water_app/src/components/mod.rs`. `"components/heading"` is the module's path relative to `water_app/src`, without the `.rs`. Next to the shared file, add one named for the platform:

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

Keep the entries the starter put in each feature; add yours after them. Your app compiles to WebAssembly on every native platform, so a dependency added here must build for `wasm32-unknown-unknown`. Crates that call UIKit, Android's Java APIs, or other operating system libraries can't. Put those in the platform's folder, such as `ios/Cargo.toml`, or use a [runtime plugin](../platforms/plugins.md).

## Pinning `wasm-bindgen`

Web and browser-extension builds run `wasm-bindgen` in-process inside the `leptoskit` CLI, which requires the `wasm-bindgen` version locked in `Cargo.lock` to share its schema with the embedded CLI version. Projects created by `leptoskit new` pin `wasm-bindgen = "=…"` in their app `Cargo.toml` automatically.

If you scaffold a hand-written or nested workspace inside a larger monorepo, add the matching pin to your workspace `[workspace.dependencies]` (or run the `--manifest-path` `cargo update --package wasm-bindgen --precise …` command printed by `leptoskit doctor`) so a routine lockfile refresh does not drift past the embedded `wasm-bindgen`. On native-only projects (`app.platforms` without `web` or `extension`), `leptoskit doctor` reports a `wasm-bindgen` drift as advisory rather than a hard failure because native guest builds do not run `wasm-bindgen`.
