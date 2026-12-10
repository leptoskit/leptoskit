# The leptoskit DevTools interface

The page `leptoskit dev`'s DevTools hub serves at `/`, the browser DevTools panel frames with `?embed=panel`, and the standalone desktop debugger for Linux and macOS. It is a leptoskit app, written with leptoskit's own components and Tailwind classes, and built for the web, browser extensions, and native desktop hosts.

- `src/model.rs`: what the interface shows, desktop connection state, and how hub updates change it.
- `src/view.rs`: the inspector screens and the desktop connect screen.
- `src/style.rs`: the interface's colour tokens (`--dt-*`, light and dark) and shared class lists, in the "Working" register of the project's design language. The lettering is in `assets/fonts` (TTF subsets, named in `leptoskit.toml`'s `[theme.fonts]`).
- `src/store.rs`: the actions the controls run.
- `src/hub.rs`: the browser hub transport (`fetch`, `EventSource`, panel `postMessage`) and the native desktop transport (`leptoskit_plugin_http` polling and `leptoskit_plugin_store` address persistence).
- `src/panel.rs`: the browser DevTools panel, which this app becomes when it's built as an extension. It is a small shell: it frames the hub's interface at `http://127.0.0.1:<port>/?embed=panel` rather than bundling it, and passes it the inspected tab's session.
- `linux/` and `macos/`: the native desktop host runners.

Build the web bundle, then run any app's `leptoskit dev` with the build:

```sh
devenv shell devtools:build
LEPTOSKIT_DEVTOOLS_UI=$PWD/target/devtools/ui leptoskit dev
```

Run the standalone desktop debugger against a running hub (`http://127.0.0.1:7340` by default):

```sh
cd devtools
leptoskit dev --platform linux --no-devtools   # or --platform macos on macOS
# or build a standalone binary:
leptoskit build --platform linux
./.leptoskit/linux/app/leptoskit-devtools
```

Build the panel for Chromium and Firefox, and check it in Chrome for Testing:

```sh
cd devtools
cargo run --manifest-path ../Cargo.toml --package leptoskit_cli --bin leptoskit -- build --platform extension
cargo run --manifest-path ../Cargo.toml --package leptoskit_cli --bin leptoskit -- test extension
```

Load `.leptoskit/extension/chromium` unpacked at `chrome://extensions`, or `.leptoskit/extension/firefox/manifest.json` from `about:debugging`, then open the developer tools on a page `leptoskit dev` serves and choose the **leptoskit** panel.

The tests render every screen on the headless backend and drive its controls:

```sh
cargo test --manifest-path devtools/Cargo.toml
```

Releases build it once, upload `leptoskit-devtools-<version>.tar.gz`, and compile its SHA-256 into the CLI, which downloads it on first use. See [the plan](../docs/agents/devtools-plan.md#distributing-the-interface).
