# Small bundles

Every byte of wasm is a byte the browser downloads, compiles, and runs before your page responds, and in a native app it is a byte that travels over the air with each update.

leptoskit gives you two big levers for shipping less: render on the server so the client only hydrates, and hydrate only the islands that are interactive. Each one is a line in `leptoskit.toml`; leptoskit compiles the result as small as it goes and tells you what you shipped.

## Pick a render mode

```toml
[app]
render = "islands"
```

| `render`    | What renders where                                              | What the wasm carries           |
| ----------- | --------------------------------------------------------------- | ------------------------------- |
| `"csr"`     | the browser renders everything                                  | the whole app                   |
| `"ssr"`     | the server renders every page, the browser hydrates all of it   | every component                 |
| `"islands"` | the server renders every page, the browser hydrates the islands | only the `#[island]` components |

When `render` is omitted from `leptoskit.toml`, the config default is `"csr"`. New projects from `leptoskit new` set `"ssr"` explicitly; leave that alone unless you intend a client-only build. In server-rendering modes, leptoskit builds the server package with its `ssr` feature and the wasm client with its `hydrate` feature, and in islands mode turns on `leptoskit/islands` (or `leptoskit_web/hydrate`) for both. Since the mode is set in one place, the server and the client can't disagree about it.

## An islands app

The [`islands` example](https://github.com/leptoskit/leptoskit/tree/main/examples/islands) is a complete app in one crate: the library is the wasm client and the binary is the server.

```toml
[lib]
crate-type = ["cdylib", "rlib"]

[[bin]]
name = "my_app"
path = "src/main.rs"
required-features = ["ssr"]

[dependencies]
leptoskit = "0.6.0"
leptoskit_web = "0.6.0"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
wasm-bindgen = { version = "=0.2.129", optional = true }
console_error_panic_hook = { version = "0.1", optional = true }

[features]
ssr = ["leptoskit/server", "leptoskit_web/axum"]
hydrate = [
	"dep:console_error_panic_hook",
	"dep:wasm-bindgen",
	"leptoskit/hydrate",
	"leptoskit/islands",
	"leptoskit_web/hydrate",
]
```

`render = "islands"` turns `leptoskit/islands` on for leptoskit's builds whatever the manifest says. Keep it in `Cargo.toml` too, so `cargo check` and rust-analyzer resolve islands identically. Island props cross from the server to the client as JSON, so the crate depends on `serde` and `serde_json`.

The server side comes through one dependency: `leptoskit`'s `server` feature re-exports `axum`, `tokio`, `tower`, `tower-http`, and `LeptoskitRoutes` under `leptoskit::server`, at the exact versions leptoskit was built against (see [one dependency for the server](04-building.md#one-dependency-for-the-server)).

The client entry point registers and hydrates the islands, and nothing else:

```rust,ignore
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate_islands() {
	console_error_panic_hook::set_once();
	app::register_islands();
	leptoskit::web::hydrate_islands();
}
```

On the server, `ShellOptions::from_env().islands(true)` tells `leptoskit_web`'s SSR shell to emit the selective islands loader script rather than full-page hydration. The server mounts routes with `LeptoskitRoutes`, serves the built site behind them with [`static_files`](https://docs.rs/leptoskit_axum/latest/leptoskit_axum/fn.static_files.html), and hands the router to [`serve_listener`](https://docs.rs/leptoskit_axum/latest/leptoskit_axum/fn.serve_listener.html), which stops cleanly on Ctrl-C or `SIGTERM`:

```rust,ignore
use leptoskit::server::LeptoskitRoutes as _;
use leptoskit::server::axum::Router;
use leptoskit::server::tokio;
use leptoskit::web::ShellOptions;
use leptoskit::web::SsrOptions;

let shell = ShellOptions::from_env().islands(true);
let ssr = SsrOptions::new(shell);
let app = Router::new()
	.leptoskit_routes(ssr.clone(), ["/"], crate::app::notes_page)
	.leptoskit_routes(ssr, ["/lab"], crate::app::lab_page)
	.fallback_service(leptoskit::server::static_files(&site_root));
let listener = tokio::net::TcpListener::bind(address).await?;
leptoskit::server::serve_listener(listener, app).await?;
```

`leptoskit dev` and `leptoskit serve` start that binary with `LEPTOSKIT_OUTPUT_NAME`, `LEPTOSKIT_SITE_ROOT`, `LEPTOSKIT_SITE_PKG_DIR`, `LEPTOSKIT_SITE_ADDR`, and `LEPTOSKIT_ENV` set, so `ShellOptions::from_env()` finds the built site automatically. To run it yourself in production, set `LEPTOSKIT_SITE_ROOT` to the `--out` directory and `LEPTOSKIT_OUTPUT_NAME` to the client's library name.

Mark a component `#[island]` only when it needs to run in the browser. Everything else, including the components that wrap islands, renders on the server and never reaches the wasm.

## Release builds

Everything about what a release build ships lives in one table:

```toml
[bundle]
optimize = "smallest" # or "fast", the default
precompress = true
budget_kib = 80
```

`leptoskit build --release` always does the cheap things that make the client smaller:

- **`wasm-opt -Oz`**, binaryen's most aggressive size optimization, when `bundle.wasm_opt` is on (the default).
- **Minified JavaScript.** The same release builds run `esbuild --minify` over the glue, its snippets, and the chunk loader. Export names and `import.meta` stay, so the page's imports keep working. `esbuild` has to be on `PATH` (the development environment includes it). Turn both this and `wasm-opt` off with `bundle.wasm_opt = false`.
- **No debugging sections.** The name and producers sections are dropped from release wasm.
- **Precompressed output.** Every compressible file (wasm, JavaScript, CSS, HTML, SVG, JSON) gets a brotli `.br` and a gzip `.gz` copy, compressed once at the highest settings instead of on every request. `leptoskit serve`, `leptoskit_axum::static_files`, and most CDNs send them to browsers that accept them. Turn it off with `bundle.precompress = false`. Dev builds remove the copies, so a server never sends a stale one.

`bundle.optimize` decides how much further to go. The trade-off is real, so it's your call:

| `optimize`         | The wasm client compiles with                                                      | Initial load (islands example) | Release rebuild (benchmark app) |
| ------------------ | ---------------------------------------------------------------------------------- | ------------------------------ | ------------------------------- |
| `"fast"` (default) | your `release` profile                                                             | 78.7 KiB                       | ~1.3 s                          |
| `"smallest"`       | `release` plus fat LTO, one codegen unit, `opt-level = "z"`, and `panic = "abort"` | 71.3 KiB (9% less)             | ~4 s                            |

Nearly all of `"smallest"`'s saving comes from fat LTO with a single codegen unit: the optimizer sees the whole program and drops what nothing reaches, but every release rebuild after a client change pays for it. Turn it on where the bytes matter, such as the deploy job, with `--optimize smallest`, or for every release build in `leptoskit.toml`. leptoskit defines the profile on cargo's command line, so your `Cargo.toml` doesn't change, and the server keeps your own `release` profile either way.

For full control, compile the client with a profile from your own `Cargo.toml` instead: `bundle.cargo_profile = "wasm-release"`.

## Native applications

A native app carries three things: the platform shell, the Rust runtime linked in as a static library — wasmi, the view layer, the layout engine, your plugins, and code push's TLS — and the wasm guest as an asset. Bytes cost more here than on the web: they ride the app-store download, the over-the-air update, and the device's storage.

`leptoskit native build --release` makes the cheap wins automatic:

- **`wasm-opt -O3` over the guest**, dropping the producers section nothing on a device reads (`bundle.wasm_opt`, on by default). The guest gets binaryen's speed level rather than the web client's `-Oz`, and no function is inlined into its only caller just for having one: the interpreter translates a function the first time it is called, so a large inlined body that the first frames never run would still cost the first showing of a screen. On leptoskit's screen benchmark that showing costs 14% less than with `-Oz`, and the module compresses no larger. Unlike the web client, a machine without binaryen still builds: the guest ships unoptimized with a warning instead of failing the build.
- **Stripped host code.** The generated Xcode project dead-strips and fully strips release apps; the macOS app is dead-stripped at link and stripped before signing; the Android app shrinks its Kotlin through R8 with keep rules for the classes the JNI library calls by name, which takes the dex of the scaffold from 3.1 MiB to under 150 KiB.
- **A size report.** Every platform build ends by walking the artifact it produced, so a size change surfaces in the build that caused it:

```text
application size (macos/App.app):
  Contents/MacOS/App                     3063.9 KiB
  Contents/Resources/app.wasm             116.1 KiB
  Contents/_CodeSignature/CodeResources     2.4 KiB
  Contents/Info.plist                       0.6 KiB
  total                                  3183.0 KiB
```

`bundle.optimize = "smallest"` shrinks the host library too, with a profile like the web client's that keeps unwinding, because the bridge turns plugin panics into native errors through `catch_unwind`, and `panic = "abort"` would take the whole app down instead. As on the web, the trade for the last kilobytes is runtime speed and rebuild time.

The guest is the exception. wasmi interprets it, and an interpreter runs size-optimized code far slower, so a release build compiles the guest with `opt-level = 3`, fat LTO, and one codegen unit whatever `bundle.optimize` says. On leptoskit's screen benchmark, `opt-level = "z"` made scrolling a list 56% to 59% more expensive than plain `release`, while the guest profile made it 5% to 7% cheaper and the module 5% smaller. `bundle.cargo_profile` still picks your own profile for both the guest and the host.

iOS and Android apps carry the guest once, gzipped inside the `app.lkb` code push baseline that updates are diffed against; macOS carries it as the raw `app.wasm`. [The size benchmark](../benchmarks.md#app-size) tracks the total for a minimal app on every platform.

## See what you ship

Every release build ends with the client bundle report. Here's the `islands` example, which builds with `optimize = "smallest"` and splits its lazy island off:

```text
client bundle (optimize = "smallest"):
                                                                 raw        gzip      brotli
  pkg/__wasm_split.______________________.js                 2.2 KiB     0.8 KiB     0.7 KiB
  pkg/islands_example.js                                    31.0 KiB     6.4 KiB     5.5 KiB
  pkg/islands_example_bg.wasm                              176.8 KiB    76.9 KiB    65.0 KiB
  pkg/split_mixer_loader_6820627641992162583.wasm (lazy)    44.2 KiB    27.5 KiB    24.8 KiB
  initial load                                             209.9 KiB    84.1 KiB    71.3 KiB  within the 80 KiB budget
```

The **initial load** is everything the page downloads before it can respond. Chunks marked `(lazy)` load later, only on pages that need them, so they don't count toward it. Set a budget for it and the build holds the line:

```toml
[bundle]
budget_kib = 80
```

A release build whose initial load is heavier than 80 KiB brotli-compressed fails, after writing its output, with the size it reached. Run `leptoskit build --release` in CI and a pull request that bloats the bundle can't merge unnoticed.

## Load code on demand

Islands keep static content out of the wasm. Code splitting goes further: an island, a route, or any function you mark lazy moves into a wasm chunk of its own, and the browser downloads it the first time a page needs it.

Splitting is enabled by default. Mark the code that can wait; no build switch or extra CLI is needed. Clients without lazy code skip the splitting phase and generate no chunk loader or manifest.

leptoskit has three ways to mark code lazy:

- **`#[island(lazy)]`**: the island's code loads when a page that renders it hydrates.
- **`#[leptoskit::lazy]`** on a function: its code loads the first time it's called.
- **Lazy file routes**: `#[lazy]` (or `pub async fn page`) on a route page loads its view when you navigate to it (see [Lazy routes and code splitting](10-file-routes.md#lazy-routes-and-code-splitting)).

With `split` on, leptoskit links the client with `-Clink-args=--emit-relocs`, runs [wasm-split](https://github.com/WorldSEnder/wasm-split-prototype) over it in process, writes the chunks, their loader, and `__wasm_split_manifest.json` into `pkg/`, and only then runs wasm-bindgen. Release builds run `wasm-opt -Oz` over every chunk too. When the server renders a route or calls a `#[lazy]` function, `leptoskit_web`'s SSR shell reads the manifest and emits preload links for its chunks in the document `<head>`. A lazy island's chunk loads while the island hydrates.

In the `islands` example, the colour mixer on `/lab` is a lazy island. With the default `optimize = "fast"`, building it as an ordinary island puts the initial load at 86.8 KiB brotli-compressed on every page. Split, the notes page loads 78.7 KiB and never fetches the mixer's 25.5 KiB chunk. That's 9% less on every page that doesn't use the mixer.

Lazy code needs splitting to run: without wasm-split, the client imports a chunk loader that doesn't exist, and the page fails to load. So a build with `#[lazy]` code and `split = false` stops and tells you to turn it on, rather than shipping a broken page.

> [!NOTE] `split` links the client with `-Clink-args=--emit-relocs` through cargo's configuration, which cargo ignores while the `RUSTFLAGS` environment variable is set. With `RUSTFLAGS` set, a split build fails unless the variable already includes `--emit-relocs`.

`CARGO_ENCODED_RUSTFLAGS` takes precedence over `RUSTFLAGS` and has the same requirement. Clients without lazy code still build with either variable set. Set `[bundle] split = false` to disable splitting explicitly; lazy code then produces an actionable build error.

Choose boundaries around optional screens and expensive interactions, rather than every small component. Keep the first screen's essential code eager, and start route data loading alongside code loading so a chunk download does not delay the start of the data request. A smaller initial transfer is useful evidence, but measure first interaction and navigation latency in the browser before claiming a faster load.

### Native apps and code push

`bundle.split` only affects web builds. A native app loads its whole guest at launch: `leptoskit native bundle` produces one Wasm module, and code that a web build would split into chunks is part of it. Lazy loading on native is not supported yet.
