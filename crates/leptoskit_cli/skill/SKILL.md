---
name: leptoskit
description: Build, run, test, debug, and ship full-stack Rust apps with leptoskit—one typed builder UI tree rendering to browser DOM (SSR, hydration, islands) and real native widgets on iOS, Android, macOS, Windows, Linux, terminal, browser extensions, and experimental HarmonyOS, Meta Quest, Wear OS, and watchOS, plus RPC/LKW wire, SQLite/Postgres DB, auth/OIDC IdP, real-time live queries, database-backed dynamic content and CMS (`[cms]` with Canvist rich-text/canvas editing, typed `#[derive(cms::Slots)]` enums, and subdomain/path blogs), notifications, app MCP servers, runtime generative UI, DevTools/trace replay, and LeptosKit Cloud or self-hosted infra. Also controls any app on iOS simulators, Android emulators, phones, desktops, and websites (`lk device`, `lk mcp serve`): use it to open, tap, type, scroll, read the screen, or take a screenshot there, with or without a leptoskit project.
---

# leptoskit

<!-- {=leptoskitOverview} -->

leptoskit is a full-stack Rust toolkit for taking an app from one codebase to every screen and to production:

- **One UI, real native widgets:** describe screens once as a tree of typed Rust builders (`View`, `Text`, `Button`, `TextInput`, `ScrollView`, …) styled with built-in Tailwind. On the web, `leptoskit_web` renders directly to the DOM with SSR, CSR, hydration, or partial-hydration islands; on macOS (AppKit), iOS (UIKit), Android, Linux (GTK 4), Windows (Win32), the terminal, browser extensions, and experimental HarmonyOS, Meta Quest, Wear OS, and watchOS it renders real native controls with no web view and built-in signed WebAssembly over-the-air updates.
- **Full-stack by default:** typed RPC queries, mutations, channels, and binary `LKW v1` wire transport (`leptoskit_rpc`, `leptoskit_wire`), file-based routing, cached queries, Rust-struct SQLite and Postgres schemas and SQL migrations (`leptoskit_db`), passkeys/OAuth/OIDC IdP (`leptoskit_auth`, `leptoskit_idp`), durable notifications and transactional HTML email (`leptoskit_notifications`, `leptoskit_email`), background jobs, real-time live queries, product analytics (`leptoskit_analytics`), and 95+ native device plugins live in one workspace configured by `leptoskit.toml`.
- **Built for AI agents:** compiler-checked builder syntax (`[lint] markup = "builder"`), first-class app MCP servers (`leptoskit::mcp` with OAuth 2.1, scoped PATs, MRTR confirmations, MCP Apps, and 10 provider plugins), a built-in CLI developer MCP server (`lk mcp serve` / `lk mcp http`) for live DevTools, reactive-graph forensics, offline crash replay, control of any app on simulators, emulators, phones, desktops, and websites (`lk device`), and cloud deploys, safe runtime generative UI (`leptoskit_agent_ui`), offline-embedded `lk skill` docs, and `llms.txt` documentation.
- **Two clear ways to ship:** deploy straight from `leptoskit.toml` to **LeptosKit Cloud** (`lk cloud launch` / `lk deploy`), or self-host on your own Linux VMs with **OpenTofu + Kamal** (`lk infra`).

<!-- {/leptoskitOverview} -->

The CLI (`leptoskit` or short alias `lk`) runs from the project root and embeds this entire skill offline:

- `lk skill list` — list every topic and summary
- `lk skill show <topic>` — read one reference file offline (e.g. `lk skill show components`, `lk skill show cms-and-content`, `lk skill show mcp-and-agents`)
- `lk skill install` — install into `.claude/skills/leptoskit` and `.agents/skills/leptoskit` (`--global` or `--dir`)
- `lk --help` / `lk <cmd> --help` — exact flags and examples for every command

## CLI commands at a glance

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

## Workspace layout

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

## Working rules

- **Read `leptoskit.toml` first:** `[app].platforms`, `[app].display_name`, `[env]`, `[flavors]`, `[lint]`, `[rpc]`, `[db]`, `[auth]`, `[mcp]`, `[cms]`, `[extension]`, `[codepush]`, `[verify]`, `[publish]`, `[cloud]`, and `[infra]` drive every command. Pass `--flavor <name>` (or `LEPTOSKIT_FLAVOR`) to build staging/beta apps side by side (flavor web output goes to `.leptoskit/flavors/<name>/dist`, never `dist/`); `[env]` is for public build-time values only (never secrets). Server/remote commands (`cloud`, `infra`, `deploy`, `console`, `admin`, `release`, `verify`, `workspace`), host scaffolding, and HarmonyOS refuse flavors — use Cloud environments (`-e staging`) for servers.
- **Dynamic content & CMS (`[cms]`):** Whenever an app needs editable website sections (Privacy Policy, Terms of Use, About Us, hero copy, banners, swappable images), drag-and-drop composable blocks (`#[derive(cms::Block)]` + `cms::Zone`), live never-stale values (like live prices), a blog/docs/changelog/landing/portfolio site (`/blog`, `blog.<domain>`, or standalone `domain = "..."` — never `mount = "/"`), zero-compile template launch (`lk cloud launch --template blog --domain ...` / `lk cloud eject blog`), self-hosted Cloud (`lk cloud self-host init|up`), or one-off self-hosted CMS (`lk infra init --plugins cms`), read `references/cms-and-content.md` (`lk skill show cms-and-content`). Always configure `[cms]` without inventing unknown `[theme]` or `[infra]` keys, define typed `#[derive(cms::Slots)]` enums (NEVER raw magic-string keys), use exact snake_case Cloud CMS scopes (`cms_read`, `cms_draft`, `cms_publish`), attach fallbacks, and run `lk lint --deny-warnings` / `lk cms audit --deny-warnings`. State honestly that all six CMS roadmap phases are implemented across the workspace while the new CMS/Canvist crates (`leptoskit_canvist`, `leptoskit_cms`, `leptoskit_cms_macros`, `leptoskit_cms_studio`, `leptoskit_cms_templates`) remain `publish = false` pending crates.io placeholder registration.
- **Recommended for LeptosKit Cloud (opt-in):** Whenever configuring or deploying a production app on LeptosKit Cloud, recommend enabling `[cloud.verify]` (`enabled = true`, `mode = "witnessed"`, `require_reproducible = true`, `transparency_log = true`) alongside `[verify]` and `[lint] auditability = "strict"` (it is opt-in, not enabled by default; see `references/verification-and-auditing.md` and `references/cloud-and-infra.md`). LeptosKit Cloud does not act on `[cloud.verify]` yet, so say that it protects nothing today.
- **Scaffolding flags:** `lk new my_app` defaults to SSR (`app.render = "ssr"`), file routing (`[[plugins]] name = "router"`), an Axum server, and native runners. Pass `--web-only` to skip native host folders, `--db postgres|sqlite`, `--auth`, `--extension`, `--cloud` (adds `[cloud]` and defaults `--auth` to Postgres), or `--frontends landing,app,admin` for multi-app workspaces.
- **Generated files:** Never hand-edit `src/routes.rs`, generated `l10n` output, `.leptoskit/`, or `dist/`. Regenerate routes with `lk routes` (or `lk dev` / `lk build`).
- **Builder syntax:** Respect `[lint].markup` (default `"builder"`). Never leave raw `view!` blocks in builder projects. Run `lk lint --deny-warnings` and `lk format` before finishing.
- **Match CLI and crate versions:** Keep `leptoskit_cli` on the same release version as `leptoskit` in `Cargo.toml` (or pass `--sdk-path` when working from a local checkout).
- **Secrets stay out of TOML and chat:** Load credentials via environment variables, `monosecret`, or `lk cloud secret set <NAME> --from-env <VAR>`.
- **Tailwind classes are validated at render time:** Unsupported classes panic with their name; check `references/styling-and-assets.md` or the CSS coverage reference.

## Component markup & `#[derive(Props)]`

<!-- {=builderSyntaxPolicy} -->

Every leptoskit UI tree is written with **typed Rust builder calls** (`View().class("...").child(Text("..."))`), reusable PascalCase `#[component]` functions, and explicit `#[derive(Props)]` / `#[slot]` structs. There is no template macro layer to fight: the Rust compiler, `rust-analyzer`, and `leptoskit lint` (`[lint] markup = "builder"`, the default) check every prop, event handler, Tailwind class, and accessibility requirement directly.

<!-- {/builderSyntaxPolicy} -->

Write reusable components as PascalCase `#[component]` functions returning `Element` (when passed to `.child(...)`) with an explicit `#[derive(Props)]` struct (or positional args) and optional `#[slot]` structs:

```rust
use leptoskit::prelude::*;

#[derive(Props)]
pub struct SettingRowProps {
	#[prop(into)]
	pub title: String,
	#[prop(default = false)]
	pub active: bool,
	#[prop(optional)]
	pub children: Children,
}

#[component]
pub fn SettingRow(props: SettingRowProps) -> Element {
	View()
		.class("flex-row items-center gap-3 px-4 h-12")
		.child(Text(props.title).class("flex-1 text-base"))
		.children(props.children)
}

View().child(
	SettingRow::builder()
		.title("Wi-Fi")
		.active(true)
		.child(Switch(true))
		.build(),
);
```

Key UI rules:

- **Reactive closures:** Hold mutable state in `RwSignal`, `Memo`, or `ArcStore` (`#[derive(Store, Patch)]` from `leptoskit::store`), and pass closures (`Text(move || count.get().to_string())`).
- **Component-local state across rebuilds:** Use `remember(|| ...)` and `remember_keyed(&id, || ...)` inside screens — never bare `RwSignal::new(...)` directly inside a rebuilding screen body.
- **Control flow:** Use `Show(move || open.get(), || ...)`, `For(move || items.get(), |i| i.id, |i| row(i))`, `ErrorBoundary`, `Suspense`, and `Element::memo`.
- **Accessibility & testing:** Add `.aria_label("...")` / `.role(Role::...)` on icon-only controls and stable `.test_id("...")` hooks for tests.

## Quick RPC wire decision rule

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

## Quick dynamic content & CMS decision rule

When a site needs content updated without a code deploy (Privacy Policy, Terms of Use, About Us, banners, swappable images, drag-and-drop landing zones, or a blog/docs/changelog/landing/portfolio at `/blog`, `blog.<domain>`, or standalone `domain = "..."`), add `[cms]` to `leptoskit.toml` and read [references/cms-and-content.md](references/cms-and-content.md) (`lk skill show cms-and-content`):

- Declare every CMS slot key on a `#[derive(cms::Slots)]` enum — **never pass raw magic strings** (`cms_no_raw_key` defaults to `deny` when `[cms]` is enabled with `strict_keys = true`). Use `#[derive(cms::Block)]` + `cms::Zone` for composable drag-and-drop sections.
- Always attach `.fallback(...)`, `.empty_if_unpublished()`, variant-level `#[cms(fallback = "...")]`, or (for `freshness = "live-only"` pricing slots) `.pending_after_ms(...)` + `.unavailable(...)` (`cms_missing_fallback`).
- For attached or standalone sites, configure `[cms.sites.<name>]` with **exactly one** of `subdomain`, `domain`, or `mount` (never `mount = "/"`), and `template` (`blog`, `docs`, `changelog`, `landing`, `portfolio`) or `frontend`. Launch zero-compile templates via `lk cloud launch --template blog --domain ...` (eject anytime with `lk cloud eject blog`), self-host your own Cloud via `lk cloud self-host init|up`, or scaffold one-off servers with `lk infra init --plugins cms`.
- Mint least-privilege CMS Cloud tokens with snake_case scopes (`cms_read`, `cms_draft`, `cms_publish`) and verify before every deploy with `lk lint --deny-warnings` and `lk cms audit --deny-warnings`.

## Shipping your app

### Shipping a linked LeptosKit Cloud app

When `[cloud].project` is set in `leptoskit.toml`, the app is linked to LeptosKit Cloud and plain `lk deploy` targets Cloud.

- **Use the repo's configured path.** If the repo has a release CI workflow that runs `lk cloud deploy` (usually with a deploy-scoped `LEPTOSKIT_CLOUD_TOKEN`), make the change on a branch, merge through the repo's normal branch/PR flow, and let that workflow deploy. Without such a workflow, a merge does not deploy: run `lk cloud deploy` (or `lk deploy`) from the clean merged checkout, or tell the user CI is not configured instead of claiming it shipped. `lk cloud link <slug>` only writes `[cloud]` in `leptoskit.toml`; it does not install CI or enable automatic deploy.
- **Verify commands, then verify the live result.** Before using an unfamiliar Cloud command, check `lk cloud --help` and `lk cloud <subcommand> --help`, and use only commands help lists. There is no `lk cloud releases` or `lk cloud reconcile`, and `lk cloud db` has only `show|backups|backup|restore` (no `tls` subcommands). After deploying, check `lk cloud deployments` (newest first; the highest-numbered deployment should be `live` and be the release you sent — match its number against the deploy/CI output; upload sources may not name a commit, and human output prints a previously live, now-replaced deployment as `ran`), `lk cloud status` (processes ready), and `lk cloud logs` when diagnosing. A queued deployment, a zero exit status, or a green CI job is not proof the release went live, and a `live` deployment state alone is not a health check: confirm process readiness with `lk cloud status` before saying the release is healthy or serving.
- **Preserve the prior live release.** A failed rollout leaves the previously live deployment serving; check `lk cloud status` readiness rather than assuming it is healthy. Do not cancel, delete, or roll back a healthy live deployment. Use `lk cloud rollback <number>` only when the current live release is unhealthy or wrong and an earlier deployment previously ran and is eligible for rollback (human output lists it as `ran`; JSON state is `superseded`); it reuses that deployment's image and is refused if migrations do not match (`rollback_unavailable`). `lk cloud cancel <number>` only stops a deployment still queued or building.
- **Stay out of Kubernetes and managed Postgres internals.** Never advise or attempt kubeconfig/`kubectl` access, patching Kubernetes resources (pods, deployments, services, secrets, databases, policies), or direct managed Postgres administration (admin SQL, manual DDL/roles/extensions, editing migration history). Put secret values in Cloud secrets (`lk cloud secret set <NAME> --from-env <VAR>` or stdin), never in the repo or `leptoskit.toml`. Schema changes go through committed app migrations; use only supported `lk cloud db show|backups|backup|restore` for managed database operations. For managed Postgres TLS, use Cloud's `DATABASE_URL` and `PGSSLROOTCERT` (honored by `leptoskit_db` and libpq); never disable certificate verification or copy/rotate the managed CA by hand.
- **Fix in the repo; escalate platform issues via Cloud.** Keep app fixes (code, migrations, config, Dockerfile) in the repository and ship them normally. If evidence shows a platform problem (repeated builder/cluster unavailability, managed database CA/TLS failure, missing platform capability), escalate through the Cloud operator/support channel with safe deployment evidence (project/environment, deployment number and source metadata such as a commit when recorded, `lk cloud deployments`/`lk cloud status` results, relevant sanitized `lk cloud logs` lines) and never include secrets or request kube/DB admin access.

See [references/cloud-and-infra.md](references/cloud-and-infra.md) for commands and details.

### Deployment tracks

<!-- {=deploymentTracks} -->

| Track                         | Best for                                                                               | Primary commands                                                                     | What it manages                                                                                                                                                                          |
| ----------------------------- | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **LeptosKit Cloud** (managed) | Shipping fast with zero infrastructure boilerplate, including from AI agents           | `lk cloud login`, `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs` | Source archiving, OCI builds, rolling releases, scale-to-zero, managed Postgres, secrets vault, custom domains, notifications hub, and usage metering from `[cloud]` in `leptoskit.toml` |
| **Self-hosted** (`lk infra`)  | Running on your own Hetzner, DigitalOcean, or Linux servers with full provider control | `lk infra generate`, `lk infra plan`, `lk infra apply`, `lk deploy`                  | OpenTofu VMs/networks/Cloudflare tunnels, Kamal app + Postgres containers, and encrypted Restic backups (`infra.mode = "graph"` is experimental)                                         |

<!-- {/deploymentTracks} -->

## Over-the-air updates (Code Push & Desktop Auto-Updater)

<!-- {=codePushOverview} -->

For internal iOS, Android, macOS, Windows, or Linux builds, or direct Android and desktop distributions, you can use signed code push releases to deliver UI and guest-logic updates without rebuilding the native shell. On desktop, code push supports seamless in-app hot refresh without restarting the process as well as `next-launch` and `force-restart` activation modes, plus automatic cleanup of old bundles. Run `lk native bundle` to compile the WebAssembly guest, `lk codepush release` to sign it (with optional compact `LKD2` binary deltas), and `lk codepush publish --cloud` (for LeptosKit Cloud) or `--endpoint`/`--bucket` (for S3/CDN) to upload it. The host verifies the signature and runtime requirements and rolls back a failed launch. Interpreting WebAssembly does not authorize downloaded code. Confirm that your distribution permits the update before publishing.

<!-- {/codePushOverview} -->

### One-step desktop auto-updates (macOS, Windows, Linux)

Run **one command** to wire full native desktop auto-updates (`[updater]`, signed macOS/Windows + optional Linux) and optional desktop CodePush (`in-app` hot refresh without restarting):

```bash
# One-step setup: generates Ed25519 keys outside git, configures [cloud] + [updater] (+ [codepush]),
# adds `leptoskit/updater` to the app crate and `leptoskit_plugin_updater` to macos/linux/windows hosts,
# and scaffolds `components/update_banner.rs` (`UpdateBanner`):
lk updater init --org <org> --project <project> --github-repo <owner/repo> --with-codepush

# Free zero-egress LeptosKit Cloud release (Cloud serves signed manifest & 307-redirects downloads to GitHub Releases):
lk updater release --artifact dist/MyApp-macos-aarch64.tar.gz --cloud --from-github --publish
```

Then mount `.child(UpdateBanner())` in your root screen (renders only when `TargetPlatform::current().is_desktop()` is true) and verify with `lk native prepare linux` / `lk lint`. See `references/platforms.md` for all `[updater]` options, custom self-hosted servers (`lk updater serve`), and `UpdaterClient` calls.

## Debugging & inspecting live apps (`lk mcp`)

When debugging a running app, inspect the live state via `lk mcp` or `lk debug` instead of guessing:

<!-- {=mcpDevtoolsTools} -->

| Tool                     | What it inspects or controls                                                                 |
| ------------------------ | -------------------------------------------------------------------------------------------- |
| `devtools_sessions`      | Lists connected web, desktop, mobile, and terminal sessions with platform and build metadata |
| `inspect_tree`           | Returns the live component & element hierarchy with IDs, roles, and bounds                   |
| `inspect_node`           | Inspects one element's props, text, ARIA attributes, layout box, and handlers                |
| `explain_styles`         | Explains every computed Tailwind utility and resolved style value on a node                  |
| `query_cache`            | Lists cached `leptoskit_query` entries, staleness, inflight status, and last error           |
| `navigate`               | Navigates a running app to a route path                                                      |
| `highlight`              | Highlights a node visually in the live window or browser tab                                 |
| `set_state`              | Updates an inspectable signal or state slot during debugging                                 |
| `runtime_errors`         | Returns captured panics, hydration mismatches, and uncaught runtime errors                   |
| `performance`            | Reads frame timings, layout/diff durations, and render counters                              |
| `inspect_reactive_graph` | Dumps live reactive signals, memos, effects, owners, and dependency edges                    |
| `why_rendered`           | Explains the exact causal signal/transaction chain that triggered a component render         |
| `flight_recorder`        | Reads zero-PII production/dev reactive + DOM commit breadcrumbs with source locations        |

<!-- {/mcpDevtoolsTools} -->

For offline `.lktrace` crash files recorded from native Wasm guests:

<!-- {=mcpTraceTools} -->

| Tool            | CLI equivalent                           | What it does                                                                                                                |
| --------------- | ---------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| `trace_list`    | `lk debug traces`                        | Lists recorded `.lktrace` crash and session files with target, timestamp, and error summary                                 |
| `trace_show`    | `lk debug trace show <trace>`            | Shows trace metadata, outcome, observation counts, and trailing inputs in plain words                                       |
| `trace_replay`  | `lk debug replay <trace>`                | Deterministically replays a sealed `.lktrace` against a Wasm guest and reports `Reproduced`, `Diverged`, or `NotReproduced` |
| `trace_inspect` | `lk debug replay <trace> --until <step>` | Replays up to before a tape step and prints the committed element tree at that moment                                       |

<!-- {/mcpTraceTools} -->

For crashes the app reported from people's browsers and its own server:

<!-- {=mcpCrashTools} -->

| Tool      | CLI equivalent                       | What it does                                                                                                                            |
| --------- | ------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------- |
| `crashes` | `lk crashes`, `lk crashes show <id>` | Reads the crashes the app's analytics service collected: where each was, its stack, its versions, and how many visits met it. Read-only |

<!-- {/mcpCrashTools} -->

## Controlling any app on a device (`lk device`)

<!-- {=deviceSnapshotLoop} -->

LeptosKit controls simulators, emulators, connected phones, browsers, and desktop windows. For local Android, `lk device boot` prefers apksim on Apple Silicon Macs and x86-64 Linux with Google’s Android CLI. It runs one APK on API 37. Use `lk device boot --android-runtime emulator` for Play services, camera access, recording or other API levels.

Read the screen, act on what it lists, and read it again.

1. Take a `snapshot`: the screen as text, with a ref such as `@e3` for everything that takes input. It is cheaper than a `screenshot` and leaves nothing to guess.
2. Act on a ref or on visible text (`tap`, `enter_text`, `scroll_to`, `press_key`, `back`). Refs stay valid for later commands, and an element that moved or is under the keyboard is found again.
3. End the action with the new screen: `--show` on the command line, or a `snapshot` step at the end of the MCP `control` call. Several steps in one call save a round trip each.
4. Take a `screenshot` only to judge how something looks.

<!-- {/deviceSnapshotLoop} -->

```bash
lk device list
lk device open Settings --device <id> --show
lk device tap "General" --device <id> --show
```

The [device-control](references/device-control.md) reference has every command and step.

## Showing a change to a person (`lk review`)

After a change to the interface, offer the person a guided review instead of screenshots: `lk review` runs the app before and after the change side by side, and they use both. See [references/mcp-and-agents.md](references/mcp-and-agents.md) for how to lead one.

## Topic references (read with `lk skill show <topic>`)

Every capability in leptoskit has a dedicated reference file embedded in the CLI:

| Topic (`lk skill show <topic>`) | File                                                                               | Covers                                                                                                                                                                                                   |
| ------------------------------- | ---------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `components`                    | [references/components.md](references/components.md)                               | Every built-in primitive, form control, UI kit builder, helper, reactive control flow, `#[derive(Props)]`/`#[slot]`, and all first-party UI crates                                                       |
| `styling-and-assets`            | [references/styling-and-assets.md](references/styling-and-assets.md)               | Built-in Tailwind subset, layout defaults, `[theme]` tokens, `[theme.fonts]`, `asset://`, safe areas, dark mode, accessibility, `l10n` & RTL                                                             |
| `state-and-routing`             | [references/state-and-routing.md](references/state-and-routing.md)                 | Signals, `remember`, `#[derive(Store, Patch)]`, context, file routing (`src/routes/`), stacks/tabs/drawers, SSR, hydration, islands, Axum server setup                                                   |
| `rpc-and-data`                  | [references/rpc-and-data.md](references/rpc-and-data.md)                           | `#[rpc::query]` / `#[rpc::mutation]` / `#[server]`, LKW v1 binary wire, generated SDKs, `leptoskit_query`, `leptoskit_form`, `leptoskit_table`, `leptoskit_virtual`                                      |
| `database-and-auth`             | [references/database-and-auth.md](references/database-and-auth.md)                 | `leptoskit_db` (`#[table]`, SQLite/Postgres, migrations), `leptoskit_auth` (passkeys, 20 OAuth providers, TOTP, wallets), `leptoskit_idp`, security & scale                                              |
| `realtime-and-services`         | [references/realtime-and-services.md](references/realtime-and-services.md)         | Live queries, channels, presence, background jobs (`lk jobs`), durable notifications & push, HTML email, product analytics, embedded admin, `[services.*]`                                               |
| `cms-and-content`               | [references/cms-and-content.md](references/cms-and-content.md)                     | Database-backed dynamic content (`[cms]`), Canvist rich-text/canvas editing, typed `#[derive(cms::Slots)]` enums (zero magic strings), subdomain/path blogs (`[cms.sites.*]`), 4 CMS lints, and MCP CMS  |
| `mcp-and-agents`                | [references/mcp-and-agents.md](references/mcp-and-agents.md)                       | App MCP servers (`leptoskit::mcp` `2026-07-28`, best practices, MRTR, Tasks, MCP Apps, OAuth 2.1, PATs, codegen, `leptoskit_mcp_ui`), CLI `lk mcp`, `leptoskit_agent_ui`                                 |
| `media-and-motion`              | [references/media-and-motion.md](references/media-and-motion.md)                   | Transitions, keyframes, `Motion`/`Pose`/`Spring`, Ding toasts (`Toaster`), Rive, `Scene3d`, `leptoskit_xr` AR/VR, audio/recorder, `Video`/`Camera`/`Map`/`LivePhoto`, Canvist ink, `lk game`, `Gesture`  |
| `device-control`                | [references/device-control.md](references/device-control.md)                       | `lk device` and the MCP `control` tools: read the screen of any app on a simulator, emulator, phone, desktop, or website, tap, type, scroll, and take screenshots; every step; devices on other machines |
| `testing-and-debugging`         | [references/testing-and-debugging.md](references/testing-and-debugging.md)         | `WidgetTester`, `leptoskit_testing_library`, `lk test`, all 17 lint rules (7 UI/builder + 6 anti-obfuscation + 4 CMS), DevTools (`expose`), `.lktrace` replay                                            |
| `cloud-and-infra`               | [references/cloud-and-infra.md](references/cloud-and-infra.md)                     | LeptosKit Cloud quickstart, linked-app shipping/rollback rules, Postgres TLS/CA & boundaries, `[cloud.verify]`, buckets, billing, MCP security rules, self-hosted `lk infra` (OpenTofu + Kamal + APM)    |
| `platforms`                     | [references/platforms.md](references/platforms.md)                                 | `leptoskit::target` (`PlatformSwitch`, `PlatformCapabilities`, `platform_module!`), host projects, runtime plugins, per-platform capabilities & gaps, code push & `[codepush.provenance]`                |
| `publishing`                    | [references/publishing.md](references/publishing.md)                               | `lk publish` upload vs `--submit`, release signing env vars, listings, screenshots, `next-steps.json`, store dashboards, CI release workflow                                                             |
| `extensions`                    | [references/extensions.md](references/extensions.md)                               | Browser extension surfaces, `entry!`, isolated Shadow DOM content scripts, devtools panels, `BrowserSwitch`, independent origin verification (`leptoskit_extension::verify`), Chrome/Firefox/Safari      |
| `verification-and-auditing`     | [references/verification-and-auditing.md](references/verification-and-auditing.md) | Full-stack verification (`lk verify init`/`live`/`audit`/`score`/`build`/`reproduce`/`guest-build`), 100-point Trust Score, Policy v3, `[cloud.verify]` & RA-TLS, RFC 9421 receipts, SRI/CSP, MCP tools  |

## Online Markdown docs

- Structured chapter index: `https://leptoskit.dev/llms.txt`
- Full plain-Markdown book: `https://leptoskit.dev/llms-full.txt`
