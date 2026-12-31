# Shared architecture, builder syntax, workspace layout, and CLI command templates

Edit these blocks, then run `mdt update` (`devenv shell docs:update`).

<!-- {@builderSyntaxPolicy} -->
Every leptoskit UI tree is written with **typed Rust builder calls** (`View().class("...").child(Text("..."))`), reusable PascalCase `#[component]` functions, and explicit `#[derive(Props)]` / `#[slot]` structs. There is no template macro layer to fight: the Rust compiler, `rust-analyzer`, and `leptoskit lint` (`[lint] markup = "builder"`, the default) check every prop, event handler, Tailwind class, and accessibility requirement directly.
<!-- {/builderSyntaxPolicy} -->

<!-- {@workspaceLayout} -->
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

<!-- {@cliCommandTable} -->
| Command | What it does |
| --- | --- |
| `lk new <name>` | Scaffold a full-stack universal app (`--web-only`, `--db`, `--auth`, `--cloud`, `--extension`, `--frontends`) |
| `lk dev` | Run the development server, live-reload web client, local services, and native guest watcher |
| `lk build --platform <p>` | Compile for `web`, `ios`, `android`, `macos`, `windows`, `linux`, `tui`, `extension`, `quest`, `harmonyos`, `watchos`, or `wearos` |
| `lk doctor` | Check required toolchains, SDKs, targets, and project configuration (`--all` for all local targets) |
| `lk lint` / `lk format` | Enforce builder/accessibility/component rules and format Rust sources |
| `lk routes` / `lk l10n` | Generate or check (`--check`) file-based routes and typed ARB translations |
| `lk db ...` | Check schemas, create/apply/rollback SQL migrations, open DB studio |
| `lk rpc ...` | Export RPC contract specs and generate TypeScript, Python, Dart, Go, Rust, OpenAPI, or CLI clients |
| `lk mcp ...` | Run the CLI developer MCP server (`serve`/`http`) or manage your app's MCP server (`enable`, `spec`, `list`, `doctor`, `plugin`, `install`, `call`) |
| `lk skill [list\|show\|install]` | Read or install the offline-embedded LeptosKit agent skill (all domains & references) |
| `lk device ...`                              | Control any app on simulators, emulators, phones, desktops, and websites: read the screen, tap, type, scroll, take screenshots |
| `lk debug ...` / `lk test`                   | Run component/device tests, inspect live DevTools, or replay `.lktrace` crashes                  |
| `lk codepush ...` | Keygen, bundle, Ed25519-sign, independently approve (`approve`/`attach`), roll out, prune, and publish native Wasm updates (`--cloud` or S3/CDN) |
| `lk updater ...` | One-step desktop auto-updater setup (`init`), Ed25519 keygen/release/publish (free LeptosKit Cloud GitHub Releases forwarding with `--from-github`/`--github-release`, or Cloud/self-hosted storage), rollouts, and cleanup |
| `lk publish ...` | Build, sign, and upload to App Store Connect, Google Play, Meta Horizon, Solana dApp Store, and browser extension stores |
| `lk cloud ...` / `lk infra ...` / `lk deploy` | Deploy to managed LeptosKit Cloud (verifiable via `[cloud.verify]`) or self-host on your own VMs with OpenTofu + Kamal |
| `lk verify ...` | Initialize `[verify]`, build/reproduce hermetic backend/website/Wasm guest bundles (`build`, `reproduce`, `guest-build`), audit source safety (`audit`), compute a 0–100 Trust Score (`score`), and verify live deployments (`live`, `deployment`) |
<!-- {/cliCommandTable} -->
