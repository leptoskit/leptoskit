<p align="center">
  <a href="https://leptoskit.dev/">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/src/assets/logo-dark.svg">
      <img src="docs/src/assets/logo-light.svg" alt="leptoskit" width="360">
    </picture>
  </a>
</p>

<p align="center">
  <strong>One Rust codebase. Browser DOM, real native widgets, full-stack backend, and zero-boilerplate cloud.</strong>
</p>

<p align="center">
  <a href="https://leptoskit.dev/docs/">Documentation</a> ·
  <a href="https://leptoskit.dev/docs/components/">Components</a> ·
  <a href="https://leptoskit.dev/docs/examples.html">Live Examples</a> ·
  <a href="https://leptoskit.dev/llms.txt">llms.txt</a> ·
  <a href="https://crates.io/crates/leptoskit">crates.io</a> ·
  <a href="https://docs.rs/leptoskit">docs.rs</a> ·
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml">CI</a>
</p>

---

<!-- {=leptoskitOverview} -->

leptoskit is a full-stack Rust toolkit for taking an app from one codebase to every screen and to production:

- **One UI, real native widgets:** describe screens once as a tree of typed Rust builders (`View`, `Text`, `Button`, `TextInput`, `ScrollView`, …) styled with built-in Tailwind. On the web, `leptoskit_web` renders directly to the DOM with SSR, CSR, hydration, or partial-hydration islands; on macOS (AppKit), iOS (UIKit), Android, Linux (GTK 4), Windows (Win32), the terminal, browser extensions, and experimental HarmonyOS, Meta Quest, Wear OS, and watchOS it renders real native controls with no web view and built-in signed WebAssembly over-the-air updates.
- **Full-stack by default:** typed RPC queries, mutations, channels, and binary `LKW v1` wire transport (`leptoskit_rpc`, `leptoskit_wire`), file-based routing, cached queries, Rust-struct SQLite and Postgres schemas and SQL migrations (`leptoskit_db`), passkeys/OAuth/OIDC IdP (`leptoskit_auth`, `leptoskit_idp`), durable notifications and transactional HTML email (`leptoskit_notifications`, `leptoskit_email`), background jobs, real-time live queries, product analytics (`leptoskit_analytics`), and 95+ native device plugins live in one workspace configured by `leptoskit.toml`.
- **Built for AI agents:** compiler-checked builder syntax (`[lint] markup = "builder"`), first-class app MCP servers (`leptoskit::mcp` with OAuth 2.1, scoped PATs, MRTR confirmations, MCP Apps, and 10 provider plugins), a built-in CLI developer MCP server (`lk mcp serve` / `lk mcp http`) for live DevTools, reactive-graph forensics, offline crash replay, control of any app on simulators, emulators, phones, desktops, and websites (`lk device`), and cloud deploys, safe runtime generative UI (`leptoskit_agent_ui`), offline-embedded `lk skill` docs, and `llms.txt` documentation.
- **Two clear ways to ship:** deploy straight from `leptoskit.toml` to **LeptosKit Cloud** (`lk cloud launch` / `lk deploy`), or self-host on your own Linux VMs with **OpenTofu + Kamal** (`lk infra`).

<!-- {/leptoskitOverview} -->

## Write a screen once

Every screen is plain Rust returning an `Element`, styled with built-in Tailwind utilities—no Node.js, no WebView, and no template-macro layer to fight:

```rust
use leptoskit::prelude::*;

#[component]
pub fn Welcome(name: &str) -> Element {
	let count = remember(|| 0_u32);

	View()
		.class("gap-4 rounded-2xl bg-white p-6 dark:bg-slate-900")
		.child(Text(format!("Hello, {name}")).class("text-2xl font-bold"))
		.child(Text(move || format!("Taps: {}", count.get())).class("text-slate-500"))
		.child(
			Button("Tap me")
				.class("rounded-lg bg-rose-500 px-4 py-2 text-white")
				.on_press(move || count.update(|n| *n += 1)),
		)
}
```

<!-- {=builderSyntaxPolicy} -->

Every leptoskit UI tree is written with **typed Rust builder calls** (`View().class("...").child(Text("..."))`), reusable PascalCase `#[component]` functions, and explicit `#[derive(Props)]` / `#[slot]` structs. There is no template macro layer to fight: the Rust compiler, `rust-analyzer`, and `leptoskit lint` (`[lint] markup = "builder"`, the default) check every prop, event handler, Tailwind class, and accessibility requirement directly.

<!-- {/builderSyntaxPolicy} -->

The same function renders directly to HTML and the DOM in browsers, and to real `NSView`s, `UIView`s, Android views, GTK 4 widgets, Win32 controls, terminal cells, or ArkUI components natively.

<p align="center">
  <a href="https://leptoskit.dev/docs/examples.html#lk-play-profile"><img src="https://f002.backblazeb2.com/file/leptoskit/examples/macos/profile.png" alt="Profile screen rendered with real AppKit views" width="200"></a>
  <a href="https://leptoskit.dev/docs/examples.html#lk-play-settings"><img src="https://f002.backblazeb2.com/file/leptoskit/examples/macos/settings.png" alt="Settings screen rendered with real AppKit views" width="200"></a>
  <a href="https://leptoskit.dev/docs/examples.html#lk-play-chat"><img src="https://f002.backblazeb2.com/file/leptoskit/examples/macos/chat.png" alt="Chat screen rendered with real AppKit views" width="200"></a>
</p>

<p align="center">
  <em>Real AppKit views rendered offscreen at 2× from shared Rust components. Click any screenshot to interact with the live web build.</em>
</p>

## Why leptoskit

Shipping a product across web, phones, desktops, and a backend usually means maintaining four or five separate stacks—React or Next.js for the web, Swift/Kotlin or React Native for mobile, Electron for desktop, a separate auth/database/API layer, and hand-rolled Terraform to deploy it.

leptoskit unifies the entire product stack in one Cargo workspace and one `leptoskit.toml`:

- **Real native widgets without WebView or engine bloat:** your UI compiles to WebAssembly, runs inside a lightweight non-JIT interpreter (`wasmi`), computes Flexbox and CSS Grid layout in Rust (`leptoskit_yoga`), and commits mutations straight to native OS controls.
- **Small binaries and fast frames:** measured in [`benchmarks.md`](docs/src/benchmarks.md), minimal apps weigh ~5.0 MB on iOS, ~5.75 MB on Android, and ~3.3 MB on macOS (compared to 18–20 MB for React Native and 13.6–36.9 MB for Flutter). On a physical Android device, mounting 1,000 cards takes 108 ms (vs. 253 ms Flutter, 443 ms Lynx, 745 ms React Native) and the 60 Hz ticker wall runs at 5.0 ms/s hitch time (vs. 129.8 ms/s Lynx, 478.0 ms/s React Native, 578.6 ms/s Flutter). On the web, the keyed-table fixture transfers 64.2 KB gzipped with a 5.29 MB heap.
- **Built-in over-the-air updates & 95+ device plugins:** signed, content-hashed WebAssembly bundles with binary deltas and automatic trial-launch rollback (`leptoskit_codepush`), paired with `leptoskit_plugin_*` crates for camera, audio, video, BLE, NFC, health, location, passkeys, secure store, SQLite, tray/menus, Live Activities, home widgets, and notifications.
- **One type system from Postgres column to iOS button:** declare SQLite/Postgres tables as Rust structs (`leptoskit_db`), serve typed RPC over JSON and columnar `LKW v1` binary wire (`leptoskit_rpc`, `leptoskit_wire`), wire passkeys and 20 OAuth providers (`leptoskit_auth`, `leptoskit_idp`), publish to app and extension stores (`lk publish`), and deploy to LeptosKit Cloud or your own Linux VMs under the public-domain [Unlicense](license).

## Quick start

```bash
cargo install leptoskit_cli --locked

lk new my_app                            # universal web + native app (add --web-only --db --auth --cloud)
cd my_app
lk doctor                                # verify required toolchains & SDKs
lk dev                                   # run web + native targets with live reload & DevTools
```

Installing `leptoskit_cli` provides both `leptoskit` and the short alias `lk`.

### Workspace layout

<!-- {=workspaceLayout} -->

```text
my_app/
├── leptoskit.toml        # Platforms, routing, database, auth, RPC, MCP, and deployment
├── Cargo.toml            # One Cargo workspace and lockfile
├── src/main.rs           # Axum server binary (SSR, static files, RPC, auth, MCP)
├── web/index.html        # Web HTML shell template
├── my_app_app/           # Shared UI components, routes, and platform overrides
├── my_app_backend/       # Typed RPC handlers, database schemas, auth, MCP server
├── my_app_shared/        # Types and contracts shared between app and backend
├── ios/                  # UIKit host (App.swift, Info.plist, Cargo.toml)
├── android/              # Android host (Gradle, MainActivity.kt, Cargo.toml)
├── macos/                # AppKit host (App.swift, Info.plist, Cargo.toml)
├── windows/              # Win32 Rust runner
├── linux/                # GTK 4 Rust runner
├── tui/                  # Terminal Rust runner
└── .leptoskit/           # Generated host projects, build artifacts, and caches (gitignored)
```

<!-- {/workspaceLayout} -->

### Essential CLI commands

<!-- {=cliCommandTable} -->

| Command                                       | What it does                                                                                                                                                                                                                                       |
| --------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `lk new <name>`                               | Scaffold a full-stack universal app (`--web-only`, `--db`, `--auth`, `--cloud`, `--extension`, `--frontends`)                                                                                                                                      |
| `lk dev`                                      | Run the development server, live-reload web client, local services, and native guest watcher                                                                                                                                                       |
| `lk build --platform <p>`                     | Compile for `web`, `ios`, `android`, `macos`, `windows`, `linux`, `tui`, `extension`, `quest`, `harmonyos`, `watchos`, or `wearos`                                                                                                                 |
| `lk doctor`                                   | Check required toolchains, SDKs, targets, and project configuration (`--all` for all local targets)                                                                                                                                                |
| `lk lint` / `lk format`                       | Enforce builder/accessibility/component rules and format Rust sources                                                                                                                                                                              |
| `lk routes` / `lk l10n`                       | Generate or check (`--check`) file-based routes and typed ARB translations                                                                                                                                                                         |
| `lk db ...`                                   | Check schemas, create/apply/rollback SQL migrations, open DB studio                                                                                                                                                                                |
| `lk rpc ...`                                  | Export RPC contract specs and generate TypeScript, Python, Dart, Go, Rust, OpenAPI, or CLI clients                                                                                                                                                 |
| `lk mcp ...`                                  | Run the CLI developer MCP server (`serve`/`http`) or manage your app's MCP server (`enable`, `spec`, `list`, `doctor`, `plugin`, `install`, `call`)                                                                                                |
| `lk skill [list\|show\|install]`              | Read or install the offline-embedded LeptosKit agent skill (all domains & references)                                                                                                                                                              |
| `lk device ...`                               | Control any app on simulators, emulators, phones, desktops, and websites: read the screen, tap, type, scroll, take screenshots                                                                                                                     |
| `lk debug ...` / `lk test`                    | Run component/device tests, inspect live DevTools, or replay `.lktrace` crashes                                                                                                                                                                    |
| `lk codepush ...`                             | Keygen, bundle, Ed25519-sign, independently approve (`approve`/`attach`), roll out, prune, and publish native Wasm updates (`--cloud` or S3/CDN)                                                                                                   |
| `lk updater ...`                              | One-step desktop auto-updater setup (`init`), Ed25519 keygen/release/publish (free LeptosKit Cloud GitHub Releases forwarding with `--from-github`/`--github-release`, or Cloud/self-hosted storage), rollouts, and cleanup                        |
| `lk publish ...`                              | Build, sign, and upload to App Store Connect, Google Play, Meta Horizon, Solana dApp Store, and browser extension stores                                                                                                                           |
| `lk cloud ...` / `lk infra ...` / `lk deploy` | Deploy to managed LeptosKit Cloud (verifiable via `[cloud.verify]`) or self-host on your own VMs with OpenTofu + Kamal                                                                                                                             |
| `lk verify ...`                               | Initialize `[verify]`, build/reproduce hermetic backend/website/Wasm guest bundles (`build`, `reproduce`, `guest-build`), audit source safety (`audit`), compute a 0–100 Trust Score (`score`), and verify live deployments (`live`, `deployment`) |

<!-- {/cliCommandTable} -->

## Built for AI agents

leptoskit is engineered both for **coding agents building and operating your app** and for **apps that expose tools or generative UI to AI assistants**:

- **100% offline CLI documentation & agent skill:** even without network access or pre-installed skills, an agent with `lk` can explore every capability directly from the binary (`lk skill list`, `lk skill show <topic>`, `lk skill install`), or read the plain-Markdown book at [https://leptoskit.dev/llms.txt](https://leptoskit.dev/llms.txt) and [https://leptoskit.dev/llms-full.txt](https://leptoskit.dev/llms-full.txt).
- **First-class app MCP servers ([`leptoskit_mcp`](crates/leptoskit_mcp)):** turn typed Rust RPC functions into a spec-compliant `2026-07-28` MCP server with hierarchical access levels, single-source `Guide` instructions, stateless MRTR confirmations, MCP Tasks, interactive MCP Apps (`ui://`), OAuth 2.1 + scoped PATs, zero-drift provider plugin generation (`lk mcp plugin generate`), and builder connection/consent UI (`leptoskit_mcp_ui`). See [MCP servers](docs/src/guide/43-mcp.md).
- **Developer CLI MCP server (`lk mcp serve` / `lk mcp http`):** connect Claude Code, Cursor, VS Code, Codex, or Gemini CLI to inspect live element trees, computed Tailwind styles, reactive graphs (`inspect_reactive_graph`, `why_rendered`), flight-recorder traces (`trace_list`, `trace_show`, `trace_replay`, `trace_inspect`), simulators/devices (`snapshot`, `@eN` locator refs), and LeptosKit Cloud deployments without scraping shell output or exposing secrets.
- **Safe runtime generative UI ([`leptoskit_agent_ui`](crates/leptoskit_agent_ui)):** render streaming Markdown + typed component interfaces (stats, charts, formulas, tables, sliders, and allowlisted actions) natively on every platform with zero arbitrary code execution. See [interfaces from agents](docs/src/guide/31-agent-interfaces.md).
- **Headless verification & reproducible builds:** verify UI trees in milliseconds with `WidgetTester` ([`leptoskit_testing`](crates/leptoskit_testing)), enforce builder & accessibility rules with `lk lint --deny-warnings`, and independently reproduce backend binaries with `lk verify`.

## Platforms & native hosts

Every platform has a dedicated guide in [the documentation](https://leptoskit.dev/docs/platforms/): [Web](docs/src/platforms/web.md), [Browser extensions](docs/src/platforms/extension.md), [iOS](docs/src/platforms/ios.md), [Android](docs/src/platforms/android.md), [macOS](docs/src/platforms/macos.md), [Windows & Linux](docs/src/platforms/windows-linux.md), [Electron desktop APIs](docs/src/platforms/electron.md), [Terminal](docs/src/platforms/tui.md), [HarmonyOS](docs/src/platforms/harmonyos.md), [Meta Quest](docs/src/platforms/quest.md), [Watch UIs](docs/src/platforms/watch.md), and the [plugin support matrix](docs/src/platforms/plugin-inventory.md).

<!-- {=generatedHostLimits} -->

Generated macOS, iOS, and Android apps use the Swift or Kotlin renderers in `leptoskit_bridge_ffi`. They support all built-in widget kinds, including layout, text, rich text, forms, inputs, pickers, controls, modals, popovers, scroll views, images, vectors, Rive, and media surfaces. Names, descriptions, roles, states, and live regions reach each platform's screen reader; a labelled `Vector` is an accessible image and `Rive` can be decorative. Generated Linux, Windows, and terminal apps use the full Rust backends and automatically register Rust runtime plugins (`Sync`, `Worker`, and `Async` flavours, including the desktop `updater` plugin when `[updater].enabled = true` on macOS, Windows, and Linux); app-owned `Service` plugins still require explicit registration in a custom host. Automatic code push update checks, staging, rollback, and old-version cleanup run across generated iOS, Android, macOS, Linux, and Windows hosts (supporting in-app hot refresh without restarting on desktop, plus `next-launch` and `force-restart` modes). Generated Linux, Windows, and terminal runners also support `[codepush.provenance]` verification, pinning the host provenance constants and enforcing `WasmHost::set_plugin_policy` from `[native].plugins` (with a host-owned verification bar provided by `leptoskit_gtk::verification` on Linux GTK 4).

<!-- {/generatedHostLimits} -->

## Over-the-air updates

<!-- {=codePushOverview} -->

For internal iOS, Android, macOS, Windows, or Linux builds, or direct Android and desktop distributions, you can use signed code push releases to deliver UI and guest-logic updates without rebuilding the native shell. On desktop, code push supports seamless in-app hot refresh without restarting the process as well as `next-launch` and `force-restart` activation modes, plus automatic cleanup of old bundles. Run `lk native bundle` to compile the WebAssembly guest, `lk codepush release` to sign it (with optional compact `LKD2` binary deltas), and `lk codepush publish --cloud` (for LeptosKit Cloud) or `--endpoint`/`--bucket` (for S3/CDN) to upload it. The host verifies the signature and runtime requirements and rolls back a failed launch. Interpreting WebAssembly does not authorize downloaded code. Confirm that your distribution permits the update before publishing.

<!-- {/codePushOverview} -->

See [Code push](docs/src/guide/05-code-push.md) for Ed25519 signing keys, channels, S3/R2/B2 hosting, provenance approvals, and rollback.

## Typed RPC & `LKW v1` binary wire

Define `#[rpc::query]` and `#[rpc::mutation]` functions once in your backend crate; web CSR, SSR, native Wasm guests, and generated multi-language SDKs (`lk rpc generate` for TypeScript, Python, Go, Dart, Rust, OpenAPI, and CLI) all call the same endpoints.

<!-- {=rpcWireQuickConfig} -->

```toml
[rpc]
transports = ["json", "wire"]
default_transport = "wire"
```

- `transports = ["json", "wire"]` enables both JSON (`application/json`) and **LKW v1 binary columnar wire** (`application/vnd.leptoskit.wire.v1`) on the same `POST /rpc/<op>` routes, negotiated per request via `Content-Type` and `Accept`.
- `default_transport = "wire"` makes first-party Rust apps and newly generated SDKs prefer LKW v1 automatically (default is `"json"`).
- **Smart Auto-LZ4:** frames smaller than **384 bytes** skip compression so small single-row RPCs pay zero framing overhead; larger frames compress with LZ4 when it wins, shrinking typical structured tables **50x–600x** compared to JSON.
- Optional overrides: `"wire+raw"` (`; compress=none`, e.g. behind a Brotli/zstd proxy) and `"wire+deflate"` (`; compress=deflate`, maximum compression over slow links).

<!-- {/rpcWireQuickConfig} -->

## Shipping your app

<!-- {=deploymentTracks} -->

| Track                         | Best for                                                                               | Primary commands                                                                     | What it manages                                                                                                                                                                          |
| ----------------------------- | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **LeptosKit Cloud** (managed) | Shipping fast with zero infrastructure boilerplate, including from AI agents           | `lk cloud login`, `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs` | Source archiving, OCI builds, rolling releases, scale-to-zero, managed Postgres, secrets vault, custom domains, notifications hub, and usage metering from `[cloud]` in `leptoskit.toml` |
| **Self-hosted** (`lk infra`)  | Running on your own Hetzner, DigitalOcean, or Linux servers with full provider control | `lk infra generate`, `lk infra plan`, `lk infra apply`, `lk deploy`                  | OpenTofu VMs/networks/Cloudflare tunnels, Kamal app + Postgres containers, and encrypted Restic backups (`infra.mode = "graph"` is experimental)                                         |

<!-- {/deploymentTracks} -->

See [LeptosKit Cloud](docs/src/guide/41-leptoskit-cloud.md) for managed hosting or [Deploying a server](docs/src/guide/24-deploying.md) for self-hosted infrastructure.

## Architecture at a glance

| Crate                                                                                                                                                                              | Role                                                                                                                                                           |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [`leptoskit`](crates/leptoskit)                                                                                                                                                    | Meta crate your app depends on; re-exports UI, reactivity, routing, RPC, DB, auth, MCP, and runtime features behind feature flags                              |
| [`leptoskit_cli`](crates/leptoskit_cli)                                                                                                                                            | The `leptoskit` / `lk` CLI: scaffolding, dev server, builds, offline `lk skill`, developer `lk mcp`, code push, store publishing, and cloud/infra deploys      |
| [`leptoskit_reactive`](crates/leptoskit_reactive)                                                                                                                                  | Owned fine-grained reactive graph, field stores (`#[derive(Store, Patch)]`), scoped async executor, and zero-PII causal flight recorder                        |
| [`leptoskit_web`](crates/leptoskit_web)                                                                                                                                            | Direct browser DOM renderer, keyed LIS reconciler, Async SSR, single-pass hydration, partial-hydration islands, and lightweight HTML builder                   |
| [`leptoskit_native`](crates/leptoskit_native)                                                                                                                                      | Shared UI components, built-in Tailwind compiler, and element-tree differ emitting mutation batches for native backends                                        |
| [`leptoskit_yoga`](crates/leptoskit_yoga)                                                                                                                                          | Pure-Rust Flexbox and CSS Grid layout engine (`fr`, `minmax`, spans, gaps, `aspect_ratio`, RTL, `display: contents`)                                           |
| [`leptoskit_{appkit,uikit,android,gtk,windows}`](crates/leptoskit_appkit)                                                                                                          | Native platform widget backends (AppKit, UIKit, Android views, GTK 4, Win32) plus [`leptoskit_bridge_ffi`](crates/leptoskit_bridge_ffi) Swift/Kotlin renderers |
| [`leptoskit_wasm`](crates/leptoskit_wasm)                                                                                                                                          | Fuel-metered, non-JIT WebAssembly guest runtime (`wasmi`) and plugin bridge host                                                                               |
| [`leptoskit_codepush`](crates/leptoskit_codepush)                                                                                                                                  | Ed25519-signed, content-hashed over-the-air releases, binary deltas, and trial-launch rollback                                                                 |
| [`leptoskit_router`](crates/leptoskit_router)                                                                                                                                      | File-based routing (`src/routes/` -> typed `Route` enum, stacks, tabs, drawers, deep links, system Back)                                                       |
| [`leptoskit_rpc`](crates/leptoskit_rpc) & [`leptoskit_wire`](crates/leptoskit_wire)                                                                                                | Typed queries, mutations, live queries, channels, presence, `LKW v1` binary wire, and multi-language SDK generation                                            |
| [`leptoskit_query`](crates/leptoskit_query)                                                                                                                                        | Cached, deduplicated, retrying async queries and mutations synced across tabs and windows                                                                      |
| [`leptoskit_db`](crates/leptoskit_db)                                                                                                                                              | Rust-struct SQLite and Postgres tables, migrations, `Public*` projections, PostGIS, and pgvector                                                               |
| [`leptoskit_auth`](crates/leptoskit_auth) & [`leptoskit_idp`](crates/leptoskit_idp)                                                                                                | Passkeys, email codes, TOTP, passwords, 20 OAuth providers, Solana wallets, first-party OIDC IdP, and drop-in/ejectable `leptoskit_auth_ui`                    |
| [`leptoskit_notifications`](crates/leptoskit_notifications) & [`leptoskit_email`](crates/leptoskit_email)                                                                          | Durable live inbox, audience campaigns, APNs/FCM/Web Push delivery, and transactional HTML email                                                               |
| [`leptoskit_mcp`](crates/leptoskit_mcp) & [`leptoskit_agent_ui`](crates/leptoskit_agent_ui)                                                                                        | App MCP servers (`2026-07-28`), provider plugin codegen, connection/consent UI, and safe runtime generative UI                                                 |
| [`leptoskit_3d`](crates/leptoskit_3d), [`leptoskit_xr`](crates/leptoskit_xr), [`leptoskit_game`](crates/leptoskit_game)                                                            | GPU glTF 3D (`Scene3d`), ARKit/ARCore/OpenXR/WebXR + on-device depth estimation, GPU canvas, and fixed-step `wgpu` game host                                   |
| [`leptoskit_aria`](crates/leptoskit_aria), [`leptoskit_table`](crates/leptoskit_table), [`leptoskit_virtual`](crates/leptoskit_virtual), [`leptoskit_form`](crates/leptoskit_form) | Headless accessible behaviors, sortable/filterable tables, virtualized lists, typed forms, toasts, motion, charts, and ARB `l10n`                              |
| [`leptoskit_cloud`](crates/leptoskit_cloud) & [`leptoskit_axum`](crates/leptoskit_axum)                                                                                            | LeptosKit Cloud control plane/runtime/worker/platform crates and production Axum server toolkit                                                                |
| [`leptoskit_testing`](crates/leptoskit_testing), [`leptoskit_lint`](crates/leptoskit_lint), [`leptoskit_docs`](crates/leptoskit_docs)                                              | Headless & browser Testing Library runners, builder/a11y linter, and the MDX-style Rust documentation generator                                                |

## Contributing

[`devenv`](https://devenv.sh/) provides the reproducible development environment:

```bash
devenv shell install:all   # tools and dependencies
devenv shell test:all      # nextest + doctests
devenv shell lint:all      # clippy -D warnings, leptoskit format, dprint, mdt, cargo-deny
devenv shell fix:all       # autofix formatting and MDT blocks
devenv shell docs:serve    # run the documentation site with live reload
```

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for coverage, snapshots, configuration schemas, and release workflow, and [`AGENTS.md`](AGENTS.md) for coding-agent orientation.

## License

[Unlicense](license)
