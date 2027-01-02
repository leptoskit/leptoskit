# Building and serving

## `leptoskit dev`

One interface on six platforms means six places a change can look wrong. `leptoskit dev` runs all of them at once and keeps them current: save a file, and the browser tab, the iOS Simulator, the Android emulator, and the desktop window all show the change.

```bash
leptoskit dev
leptoskit dev --platform ios --platform android --headful
leptoskit dev --open --port 8080
leptoskit dev --platform tui
```

With no `--platform`, `dev` runs every platform in `app.platforms` that this machine can run, and says which it skipped and why. On a Mac with Xcode and the Android SDK installed, a new project runs on the web, iOS, Android, and macOS, and skips Windows and Linux. `--platform` runs only the platforms you name, and fails if this machine can't run one of them.

| Platform | Where it runs                                                                                    | When you save                                               |
| -------- | ------------------------------------------------------------------------------------------------ | ----------------------------------------------------------- |
| Web      | `dist/`, served on `serve.address` and `serve.port`                                              | The site rebuilds. A server-rendered app's server restarts. |
| iOS      | Every booted iOS Simulator. With none booted, the newest iPhone simulator boots.                 | The new interface replaces the old one in the running app.  |
| Android  | Every attached device or emulator. With none attached, apksim or the first available AVD starts. | The new interface replaces the old one in the running app.  |
| macOS    | This Mac.                                                                                        | The new interface replaces the old one in the same window.  |
| Windows  | This PC, when you run `dev` on Windows.                                                          | The new interface replaces the old one in the same window.  |
| Linux    | This machine, when you run `dev` on Linux.                                                       | The new interface replaces the old one in the same window.  |
| Terminal | This terminal, on its own.                                                                       | Nothing: quit with `Ctrl+C` and run `dev` again.            |

Each native app is built and installed once, when `dev` starts. After that, only your interface rebuilds: `dev` compiles the WebAssembly each app runs and sends it to the apps, which swap it in without being reinstalled, so the app keeps its window and its unchanged controls. Your app's state starts over with each change. If the new interface fails to start, the app keeps showing the last one that worked and logs the error, and the next save tries again.

The apps' logs appear in the same terminal, each line marked with its platform, such as `[ios]` or `[android]`. Changes to `leptoskit.toml` reach the interface, but plugins and other app settings need the apps rebuilt, so restart `dev` after changing them. iOS runs in the simulator only; to run on an iPhone, build it with `leptoskit build --platform ios` and install it from Xcode.

`dev` also starts the DevTools hub, which shows the element tree, styles, and data of every app it runs, on every platform at once: see [Debugging with DevTools](26-devtools.md).

By default, `dev` boots mobile devices in the background. For local Android launches, [apksim](../platforms/android.md#choose-an-android-runtime) is the default on Apple Silicon Macs and x86-64 Linux with Google’s Android CLI. Use `--android-runtime emulator` to start an AVD. Headless AVDs skip audio and the boot animation. On Apple Silicon Macs, local Android emulators [use the host GPU at 30 Hz](../platforms/android.md#rendering-without-a-window) unless you set `LEPTOSKIT_EMULATOR_PROFILE=full`. Both platforms still render the app, so you can [take screenshots](19-controlling-devices.md) without a window. Pass `--headful` to see newly started devices. It leaves attached phones and running devices as they are.

Ctrl-C stops `dev` along with your app's server and the desktop apps it opened. Simulators and emulators keep running for the next session. To stop one, use the command `dev` prints when it boots, such as `leptoskit device shutdown emulator-5554 --local`. You can also find the Android serial or iOS UDID with `leptoskit device list --local`. To change how an emulator starts, shut it down first.

The [terminal app](../platforms/tui.md) needs the terminal you run `dev` in, so it never runs beside the other platforms. A plain `dev` skips it unless `app.default_platform` is `tui`, and `--platform tui` must be the only platform you name. `dev` builds it once and runs it until you quit.

On the web, `app.render = "csr"` serves `dist/` itself. With `"ssr"` or `"islands"`, `dev` runs your server binary instead, with the `LEPTOSKIT_*` environment pointing at `dist/`. New projects render on the server, so `dev` builds and runs your server. `dev` watches workspace sources, configuration, and web assets, and waits for a burst of changes to finish before rebuilding.

| Flag                          | Default                                    | Meaning                                                                                                                                     |
| ----------------------------- | ------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------- |
| `--platform <PLATFORM>`       | every platform this machine can            | A platform to run. Repeat it for several; `tui` runs alone.                                                                                 |
| `--device <DEVICE>`           | every booted simulator and attached device | Runs iOS and Android only on this simulator (name or UDID) or adb serial. Repeat it for several; a named simulator that is shut down boots. |
| `--android-runtime <RUNTIME>` | automatic                                  | Selects `apksim` or `emulator`, overriding `LEPTOSKIT_ANDROID_RUNTIME`.                                                                     |
| `--headful`                   | off                                        | Shows windows for iOS simulators and Android emulators that this run starts.                                                                |
| `--port <PORT>`               | `serve.port` (`3000`)                      | The port to serve the web app on.                                                                                                           |
| `--open`                      | off                                        | Opens the web app in your browser.                                                                                                          |
| `--timings`                   | off                                        | Prints a per-phase timing table after every build and rebuild.                                                                              |
| `--expose-guests`             | off                                        | Serves the compiled guests on every network interface, so a phone on the same network can load the app. Without it they are loopback only.  |

It checks it can bind `serve.address` before the first build, so a port that's already taken fails straight away instead of after a build.

By default `dev` serves the guests of your native apps on a loopback port only, so the apps it launched on this machine, in a simulator or emulator, and a phone plugged in over USB (`adb reverse`) can reach them. Pass `--expose-guests` to also serve a phone on the same network: then `dev` prints a QR code whose link carries a token made for this run, and the server refuses any request whose link does not carry it — so anyone who can reach your machine still needs the link on your screen. The LeptosKit app (`examples/dev_client`) scans it, or you paste the address. An Android emulator uses `http://10.0.2.2:<port>/_leptoskit/dev/<token>` instead of the computer's own address. The guest is unsigned, so only a debug build of that app will run it.

Only debug builds accept an interface from `dev`, because those interfaces are not signed the way [code push](05-code-push.md) releases are. A release build ignores it, so never ship a debug build.

## `leptoskit build`

```bash
leptoskit build
leptoskit build --release --platform web --out dist
leptoskit build --platform macos
leptoskit native build ios-simulator
```

| Flag                          | Default                    | Meaning                                                                              |
| ----------------------------- | -------------------------- | ------------------------------------------------------------------------------------ |
| `--release`                   | off                        | An optimised build, with `wasm-opt`.                                                 |
| `--platform <PLATFORM>`       | `app.default_platform`     | The platform to build, from `app.platforms`.                                         |
| `--optimize <fast\|smallest>` | `bundle.optimize`          | How hard to optimize a release client.                                               |
| `--out <DIR>`                 | `dist`                     | Where the built web site goes.                                                       |
| `--timings`                   | off                        | Prints a per-phase timing table at the end of the build.                             |
| `--build-number <N>`          | none                       | A release's Android `versionCode` and iOS `CFBundleVersion`.                         |
| `--export-method <METHOD>`    | `native.ios.export-method` | Who an iOS release's `.ipa` is for: `app-store-connect`, `ad-hoc`, or `development`. |
| `--unsigned`                  | off                        | An Android, Quest, or iOS release built without signing it, which no store takes.    |

The platforms are `web`, `ios`, `android`, `macos`, `windows`, and `linux`, plus the experimental `harmonyos`. A native build compiles your app to WebAssembly, runs the platform's own build tools (Xcode, Gradle, Cargo), and writes into `.leptoskit/<platform>/`. `leptoskit native build` also takes simulator and architecture variants such as `ios-simulator` and `android-x86_64`. See [platforms](../platforms/readme.md) for what each needs.

A release for Android, Meta Quest, or an iOS device is signed for its store, with the keys from the environment: a signed App Bundle and APK, or an `.ipa`, in `.leptoskit/release/`. Without the keys it stops before compiling and names the variables it needs; see [Signing a release](24-signing.md). The rest of this section is about web builds.

A web build:

1. compiles the server package named by `app.name`, and the `cdylib` client's library for `wasm32-unknown-unknown`;
2. when the client contains lazy code, runs wasm-split in process by default, writing the lazily loaded chunks, their loader, and `__wasm_split_manifest.json` to `<out>/pkg/` (`bundle.split = false` opts out);
3. runs wasm-bindgen in process, writing `<out>/pkg/<client>.js` and `<out>/pkg/<client>_bg.wasm`;
4. runs `wasm-opt -Oz` over the module and every chunk on release builds, when `bundle.wasm_opt` is on;
5. copies `web/` into `<out>` and shared `assets/` into `<out>/assets/`;
6. on release builds, writes `.br` and `.gz` copies of every compressible file, and prints the [client bundle report](09-small-bundles.md#see-what-you-ship).

`bundle.optimize` decides how hard a release build optimizes the wasm client, and `--optimize fast` or `--optimize smallest` overrides it for one build (see [release builds](09-small-bundles.md#release-builds)). The server keeps your own `release` profile either way.

`--platform server` compiles only the web server.

Features from `build.features`, and from any plugins you've turned on, reach both cargo builds. `app.render` adds each side's own features on top: `ssr` for the server and `hydrate` for the client, plus `leptoskit/islands` (or `leptoskit_web/hydrate`) for both in islands mode (see [render modes](03-configuration.md#render-modes)).

In a project created with `leptoskit new`, each build turns on exactly one platform feature in `<name>_app`: `web` for the browser, `web` and `ssr` for the server, or one native platform plus `native` for a native app. The browser and each native platform build into their own target directory under `.leptoskit/<platform>/`, so switching platforms doesn't throw away the other builds.

The server and the client can also be one package: a crate with both `src/main.rs` and a `cdylib` library. When the package `app.name` names has a `cdylib` target, it is the client too. The wasm build compiles only its library, so the server code never has to build for wasm. `build.rustflags` applies to the wasm client and merges with `[target.wasm32-unknown-unknown] rustflags` in `.cargo/config.toml`. Once it is set, cargo ignores a `[build] rustflags` table for the wasm build, so keep wasm flags under the target table.

### What gets cached

Cargo is already incremental, so leptoskit runs it every time and lets it decide what to recompile. leptoskit caches the step after it: wasm-bindgen and `wasm-opt` run again only when the compiled wasm, the build mode, the output directory, or the `wasm-opt` version has changed, or when their outputs are missing. Fingerprints live in `<target dir>/leptoskit/cache/`, one file per phase, so projects and builds sharing a target directory never overwrite each other.

Before binding, `build` checks that your `Cargo.lock` pins the same `wasm-bindgen` the CLI embeds. If it doesn't, the error includes the `cargo update --precise` command that fixes it.

> [!NOTE] `bundle.wasm_opt` is on by default, so a release build fails with an install hint when `wasm-opt` isn't on your `PATH`. Install binaryen, or set `wasm_opt = false` under `[bundle]`.

### Faster builds and rebuilds

As an app grows, link time and unnecessary crate recompilation are usually the biggest drags on edit-to-refresh speed.

**See where time goes.** Pass `--timings` to `leptoskit build` or `leptoskit dev` to print a per-phase breakdown (plugins and translations, server and client `cargo` compiles, `wasm-bindgen` / `wasm-opt`, assets, and precompression):

```bash
leptoskit build --timings
leptoskit dev --timings
```

**Fast host linkers on Linux.** Linking large Rust server binaries with GNU `ld` can take tens of seconds on every edit. On Linux, `leptoskit build` and `leptoskit dev` automatically detect `mold` (with `clang` or `gcc`) and then `lld` on `PATH` and pass them to Cargo for the host target through `--config`, without touching `RUSTFLAGS`, your `rust-analyzer` cache, or `wasm32-unknown-unknown` builds (which already use `rust-lld`). If your workspace `.cargo/config.toml` already sets a `linker` or `-fuse-ld`, leptoskit leaves it untouched. Set `LEPTOSKIT_LINKER=default` to opt out, or `LEPTOSKIT_LINKER=mold` / `LEPTOSKIT_LINKER=lld` to pick one explicitly. macOS already uses Apple's fast `ld-prime` linker by default, and Windows uses MSVC `link.exe` or `lld-link`.

**Keep crates split along change boundaries.** `leptoskit new` separates the workspace into the UI crate (`<name>_app`), the backend crate (`<name>_backend`), and the thin server binary. `leptoskit dev` inspects the dependency graph and only recompiles the side an edit touches:

- Editing files under `web/` or `assets/` copies them directly without invoking Cargo.
- Editing only `[theme]` in `leptoskit.toml` regenerates the theme and font stylesheets directly without invoking Cargo or restarting the server.
- Editing only string literals inside `.class("...")` calls compiles the updated Tailwind CSS in milliseconds into `dist/_leptoskit/hot-patch.css` and `hot-patch.json` while Cargo syncs the compiled binary in the background. Structural Rust edits fall straight back to a normal incremental rebuild.
- Editing `<name>_backend` recompiles only the server binary and leaves the Wasm client untouched.
- Editing `<name>_app` in CSR mode recompiles only the Wasm client; in SSR mode, both sides compile in parallel in separate target directories using the `leptoskit-dev` line-tables profile.
- For large apps, split stable design-system components and shared data models into their own workspace crates so screen edits only relink the leaf UI crate.

**Expected build times per platform.** Exact numbers depend on CPU cores and crate size; on a modern 8-core machine for a medium workspace app:

| Platform / edit kind                               | Cold build | Incremental rebuild |
| -------------------------------------------------- | ---------- | ------------------- |
| Web asset, `[theme]`, or `.class("...")` hot-patch | —          | < 100 ms            |
| Web dev (server-only edit, `mold`/`lld`)           | 45–90 s    | 1–3 s               |
| Web dev (UI crate edit, SSR parallel)              | 60–120 s   | 2–6 s               |
| Web release (`--release`, `wasm-opt`)              | 90–180 s   | 15–40 s             |
| Native guest rebuild (iOS / Android / desktop)     | 45–90 s    | 2–5 s (hot-swapped) |
| Native host wrapper (first `dev` start)            | 30–120 s   | Cached once booted  |

## `leptoskit serve`

```bash
leptoskit serve
leptoskit serve --dir dist --port 8080
```

| Flag            | Default      | Meaning                 |
| --------------- | ------------ | ----------------------- |
| `--dir <DIR>`   | `dist`       | The directory to serve. |
| `--port <PORT>` | `serve.port` | The port to serve on.   |

With `app.render = "ssr"` or `"islands"`, `serve` runs the server binary the last `leptoskit build` produced, with `LEPTOSKIT_ENV=PROD` and `LEPTOSKIT_SITE_ROOT` pointed at `--dir`. Your server renders the pages and serves the files; mount [`static_files`](https://docs.rs/leptoskit_axum/latest/leptoskit_axum/fn.static_files.html) from `leptoskit::server` to serve `dist/` with precompressed brotli and gzip copies.

With `app.render = "csr"`, `serve` runs the same Axum server your production deployment can use:

- **Static files**, with the precompressed `.br` or `.gz` copy when the browser accepts brotli or gzip, and `Vary: Accept-Encoding` so caches keep them apart.
- **SPA fallback**: `GET` and `HEAD` requests for a path whose last segment has no file extension get `index.html`. Anything else that doesn't exist, such as a missing `.wasm` file, gets a real 404.
- **A health check** at `/_leptoskit/health`.

To use the same server from your own binary, depend on `leptoskit` with its `server` feature, described next. Before either server answers the internet, read [security and scale](16-security-and-scale.md).

## One dependency for the server

A server that renders pages or answers RPCs needs `axum`, `tokio`, `tower`, `tower-http`, and `leptoskit_web`'s SSR router integration. Every leptoskit deployment links them, so `leptoskit` re-exports all of them under `leptoskit::server`, and a server package depends on `leptoskit` alone:

```toml
[dependencies]
leptoskit = { version = "0.6.0", features = ["server"] }
```

- **`leptoskit::server`** is the server toolkit (`serve`, `serve_router`, `serve_listener`, `serve_listener_with`, `GracefulShutdown`, `Readiness`, `static_files`, `dev_router`, `LeptoskitRoutes`) together with `axum`, `tokio`, `tower`, and `tower_http` at the exact versions leptoskit was built against. `tokio` carries the `macros` and `rt-multi-thread` features, so `use leptoskit::server::tokio;` is all `#[tokio::main]` needs; `tower` and `tower_http` carry the limit, load-shed, and timeout layers from [security and scale](16-security-and-scale.md).
- **`leptoskit::web`** provides `ShellOptions`, `SsrOptions`, `MetaContext`, `HtmlNode`, `html::*`, `render`, `mount_element_to_body`, `hydrate_element_body`, `hydrate_html_body`, and `hydrate_islands`, enabled by `web`, `csr`, `hydrate`, `islands`, or `ssr` (`server` implies `ssr`).
- **`leptoskit::codepush`** re-exports `ed25519_dalek` and `semver`, for code that signs or numbers releases itself rather than through the CLI.

This is the server `leptoskit new` generates:

```rust,ignore
use my_app_app::routes;
use my_app_app::shell;
use leptoskit::server::GracefulShutdown;
use leptoskit::server::LeptoskitRoutes as _;
use leptoskit::server::Readiness;
use leptoskit::server::tokio;
use leptoskit::web::ShellOptions;
use leptoskit::web::SsrOptions;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
	// Writes the published API and exits when `leptoskit rpc` asks for it.
	leptoskit::rpc::spec::export_if_requested();

	let mut shell_options = ShellOptions::from_env();
	if std::env::var_os("LEPTOSKIT_OUTPUT_NAME").is_none() {
		shell_options.output_name = "my_app_app".into();
	}

	let site_root = std::env::var("LEPTOSKIT_SITE_ROOT").unwrap_or_else(|_| "dist".to_owned());
	let address: std::net::SocketAddr = std::env::var("LEPTOSKIT_SITE_ADDR")
		.unwrap_or_else(|_| "127.0.0.1:3000".to_owned())
		.parse()?;
	let package_dir = format!("{site_root}/{}", shell_options.site_pkg_dir);
	let assets_dir = format!("{site_root}/assets");
	let ssr = SsrOptions::new(shell_options);
	let readiness = Readiness::new();
	let routes = leptoskit_router::ssr::route_listings(routes::axum_route_list());
	let app = my_app_backend::router()
		.nest_service("/pkg", leptoskit::server::static_files(package_dir.as_ref()))
		.nest_service("/assets", leptoskit::server::static_files(assets_dir.as_ref()))
		.leptoskit_routes(ssr, routes, shell)
		.merge(readiness.routes());
	let listener = tokio::net::TcpListener::bind(address).await?;

	println!("listening on http://{address}");
	let shutdown = GracefulShutdown::new().readiness(&readiness);
	leptoskit::server::serve_listener_with(listener, app, shutdown).await?;
	Ok(())
}
```

`serve_listener_with`, `serve_listener`, and `serve_router` fail `/readyz` and drain in-flight requests cleanly on Ctrl-C or `SIGTERM`, and `static_files` serves the precompressed `.br` and `.gz` copies a release build writes. It gives each file an `ETag` made from its contents, so after every deployment, a rollback too, a browser fetches the files that changed and keeps the rest.
