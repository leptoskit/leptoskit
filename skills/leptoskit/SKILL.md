---
name: leptoskit
description: Build, run, test, and release apps made with leptoskit, the Rust toolkit that renders one tree of components on the web, as native widgets on iOS, Android, macOS, Windows, and Linux, in the terminal, and as a browser extension. Use it when writing or changing components, screens, leptoskit.toml, tests, or lint configuration in a leptoskit project, or when asked to release one to an app or extension store.
---

# leptoskit

A leptoskit app is one tree of components (`View`, `Text`, `Button`, …) styled with built-in Tailwind classes. The same screens render directly to the DOM on the web (with Async SSR, single-pass hydration, and partial-hydration islands), as native widgets on iOS, Android, macOS, Windows, and Linux, in the terminal, and as a browser extension. `leptoskit.toml` at the project root says which platforms the app targets.

The `leptoskit` command (or `lk`) does the work. Run it from the project root. `leptoskit --help` and `leptoskit <command> --help` describe every flag.

| Task                        | Command                                                                                                                            |
| --------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| Start a project             | `lk new my_app` (`--web-only`, `--cloud`, `--db postgres` / `sqlite`, `--extension`, `--auth`, `--frontends` [=landing,app,admin]) |
| Check the machine           | `lk doctor` (per-platform tools; `--all` for every platform this machine can build)                                                |
| Run every platform, live    | `lk dev` (`--platform web`, `ios`, `extension`, …)                                                                                 |
| Build one platform          | `lk build --platform <platform> [--release]`                                                                                       |
| Test a browser extension    | `lk test extension`                                                                                                                |
| Database migrations         | `lk db migration create <name>`, `lk db check`                                                                                     |
| Ship to LeptosKit Cloud     | `lk cloud login`, `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs --follow`                                      |
| Self-host on your own VMs   | `lk infra generate`, `lk infra plan`, `lk infra apply`, `lk deploy`                                                                |
| Release to the stores       | `lk publish [stores] [--dry-run] [--submit]` (or `lk cloud publish` on a configured build worker)                                  |
| Update screens over the air | `lk codepush release --platform ios`                                                                                               |

## Working rules

- Read `leptoskit.toml` first: `[app].platforms`, `[cloud]`, `[infra]`, `[extension]`, `[publish]`, and `[db]` decide what the commands do.
- `lk new` writes a full-stack app: SSR by default (`app.render = "ssr"`), the file router (`[[plugins]] name = "router"`), a web server, and native app runners (iOS, Android, macOS, Windows, Linux, terminal). Pass `--web-only` to scaffold `app.platforms = ["web"]` without mobile/desktop host folders, and `--cloud` to emit a starter `[cloud]` table and default `--auth` without `--db` to Postgres instead of SQLite.
- For separate marketing / product / admin deployments in one repository, use `lk new shop --frontends landing,app,admin` — it combines cleanly with `--db`, `--auth`, `--web-only`, and `--cloud` (wiring database and sign-in onto `apps/app`, or the first frontend when `app` is omitted).
- `lk lint` skips clippy on host crates that are not in `app.platforms`, so you do not need GTK or native prepare for a green `--deny-warnings` run. Keep Cargo `default-features = false` until you need a feature; leave the router plugin on unless the app truly has no screens.
- Default screens live under the app crate's `src/routes/` (`index.rs`, `_layout.rs`, …). The router plugin regenerates `src/routes.rs` on `lk dev` / `build` (or `lk plugin:router routes`); do not edit that generated module by hand. For non-route modules that need a different file per platform, use `leptoskit::platform_module!`.
- New projects pin a `rust-toolchain.toml` so `edition = "2024"` builds even when rustup's default toolchain is older. Prefer that pin (or the matching SDK channel when using `--sdk-path`) over a stale global default.
- Tailwind classes are checked when a screen renders: an unsupported class panics with its name. Use the ones the project already uses, or check the CSS coverage page of the docs.
- Generated output lives in `.leptoskit/` and `dist/`; never edit it.
- Secrets never go in `leptoskit.toml`. Credentials come from the environment, `lk cloud secret set` (stdin / `--from-env`), or a file outside the project. If `monosecret` is not installed locally, `lk dev` warns and continues using process environment variables.

## Shipping to LeptosKit Cloud

<!-- {=deploymentTracks} -->

| Track                         | Best for                                                                               | Primary commands                                                                     | What it manages                                                                                                                                                       |
| ----------------------------- | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **LeptosKit Cloud** (managed) | Shipping fast with zero infrastructure boilerplate, including from AI agents           | `lk cloud login`, `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs` | Source archiving, OCI builds, rolling releases, scale-to-zero, managed Postgres, secrets vault, custom domains, and usage metering from `[cloud]` in `leptoskit.toml` |
| **Self-hosted** (`lk infra`)  | Running on your own Hetzner, DigitalOcean, or Linux servers with full provider control | `lk infra generate`, `lk infra plan`, `lk infra apply`, `lk deploy`                  | OpenTofu VMs/networks/Cloudflare tunnels, Kamal app + Postgres containers, and encrypted Restic backups (`infra.mode = "graph"` is experimental)                      |

`lk console` is the legacy operator-enrolled deployment dashboard and agent API; new projects should pick either **LeptosKit Cloud** (`lk cloud`) or **Self-hosted** (`lk infra`).

<!-- {/deploymentTracks} -->

<!-- {=cloudLimits} -->

- **Live cluster validation:** end-to-end provisioning on live Hetzner, Cloudflare, S3/R2, and Stripe accounts is still gated on operator acceptance runs (live gVisor isolation, sleep/wake traffic, live cluster backups, and Stripe checkout verification); Solana Subscriptions RPC compatibility has been exercised against live Solana devnet, while mainnet production collections await operator launch.
- The Solana collector needs an operator-configured conversion between catalogue currency and token mint. It collects the catalogue base and any enabled metered usage within the signed period allowance.
- Shared Postgres supports on-demand backups and restores when the worker has a backup store. Dedicated sizes `s`, `m`, and `l` run in the environment namespace on clusters with CloudNativePG. Keep idle hibernation disabled for workloads with dedicated Postgres or SQLite volumes because hibernation removes that namespace.
- **Object storage & store publishing:** `[cloud.storage.buckets.<name>]` schema validation and static web-asset offloading are in place, while automatic per-bucket provisioning and live macOS App Store worker pools are still in progress.

<!-- {/cloudLimits} -->

Use a running control plane with a registered cluster and workers. Replace `https://cloud.example.com` with the origin your operator gives you. The managed service is currently unavailable at the default origin `https://cloud.leptoskit.dev`.

<!-- {=cloudQuickstart} -->

```sh
# 1. Create a cloud-ready app (add --web-only to skip mobile/desktop runners)
lk new notes --cloud --auth --web-only
cd notes

# 2. Set your operator's control-plane URL and approve the device code
export LEPTOSKIT_CLOUD_URL=https://cloud.example.com
lk cloud login

# 3. Create and link the project, then ship the first release
lk cloud launch

# 4. Ship subsequent changes, check readiness, and stream logs
lk deploy
lk cloud status
lk cloud logs --follow
```

<!-- {/cloudQuickstart} -->

- When `[cloud].project` is set, plain `lk deploy` ships directly to LeptosKit Cloud (pack → upload → build → rollout).
- On invite-only clouds, sign in with `lk cloud login` and redeem an operator invite code via `lk cloud invite redeem <code>` (or the web console `/invitations`) before creating projects.
- Use `lk cloud estimate` before deploying to preview the resolved plan and monthly cost.
- Manage configuration with `lk cloud var set|list|unset`, `lk cloud secret set <NAME> --from-env <VAR>` (never pass secret values as positional CLI arguments), `lk cloud domain add|verify|list|remove`, `lk cloud env create|update|wake|list|delete`, `lk cloud db show|backups|backup|restore` (`[cloud.database]` supports `shared` and dedicated `s`/`m`/`l` tiers, and the worker takes and restores on-demand backups on shared Postgres), `lk cloud rollback <n>`, and `lk cloud usage`.
- Inspect billing or self-fund paid plans with `lk cloud billing status` and `lk cloud billing solana prepare|verify|cancel|resume` (autonomous agents holding an organization `billing`-scoped token can pass `--keypair <path> --submit` on the CLI, or prepare unsigned instructions over MCP and sign externally).
- Wake an idle-hibernated environment using `lk cloud env wake [name]`.
- Declare application object-storage buckets under `[cloud.storage.buckets.<name>]` (`public`, `max_size_gb`) in `leptoskit.toml`.
- Every `lk cloud` command supports `--json`, `--org`, `--project`, and `-e / --environment`.
- Operator binaries installed beside `lk` or on `PATH` dispatch Cargo-style via `lk cloud <name>` (`lk cloud platform`, `lk cloud worker`, `lk cloud control`, plus built-in `lk cloud operator invite|plan|waitlist|solana`).

## Self-hosted infrastructure and analytics (`lk infra`)

Use `lk infra` when the owner explicitly wants to host on their own Hetzner, DigitalOcean, or Linux servers (`infra.mode = "graph"` is experimental):

- `.tf`/`.tofu` files are Terraform/OpenTofu infrastructure configuration. Keep app-owned resource additions next to the generated configuration; never silently overwrite edited generated files. Review `lk infra plan` before applying. Preserve remote-state locks and protected data resources.
- `lk infra plugins` returns a versioned built-in capability catalog with app features, runtime bindings, secret names and data ownership. Native runtime bridge plugins are a separate extension mechanism.
- To add embedded observability, enable the app's `apm` and `server` features and configure `[infra.plugins.apm]`. Managed server entrypoints mount it from deployment bindings. Install the browser module explicitly after the app's consent decision, using allowlisted route templates.
- `lk infra apm` returns read-only JSON evidence from one running instance. Read the release/instance identity, time coverage, collection loss and limitations before drawing conclusions. Browser reports are untrusted; HTTP latency alone does not establish host or database saturation. Request correlation is not a complete distributed trace, and snapshots reset on restart.
- Use static operation/route names. Never include raw URLs, SQL, request bodies, exception messages or user identifiers. The APM read key stays out of browser code, source control, logs and agent reports. APM findings never authorize provider writes; propose changes with their evidence and cost.

## Component markup style (respect `[lint].markup`)

Always check `[lint].markup` in `leptoskit.toml` before writing or refactoring UI code:

- **Default / `markup = "builder"` (and all new projects):** write leptoskit component trees with builder calls (`View().class(…).child(Text(…))`).
  - **The compiler sees them directly.** Errors point at the call that is wrong, rust-analyzer completes every method, and there is no macro expansion between your code and the diagnostic.
  - **They build faster.** There is no `rstml` or `view!` proc macro to run over every tree.
  - **They are just Rust.** Loops, conditionals, and helper functions compose the way any Rust does: `.children(items.iter().map(row))`, `.children(error.map(Alert))`.
- **Human-maintained `markup = "view"` projects:** keep writing `view! { <…/> }` markup and `#[component]` functions to match the project's existing style. Do **not** flip `[lint].markup` to `"builder"` or rewrite existing `view!` screens into builder calls unless explicitly asked.

### Enforce the project's configured style

`leptoskit lint` defaults to builder style (`markup = "builder"` in `[lint]` of `leptoskit.toml`). `leptoskit new` writes builder lint explicitly for new apps (the starter file-router screens are builders, with `#[component]` on each `Page` / `Layout`):

```toml
[lint]
markup = "builder"

[lint.rules]
markup_style = "deny"
component_attribute = "deny"
```

In a human-maintained `view!` project that sets `markup = "view"` and `markup_style = "deny"`, keep that setting intact and write `view!` trees. Keep `leptoskit lint --deny-warnings` passing (use `leptoskit lint --workspaces --deny-warnings` from a monorepo root).

### Match the CLI to the crates

`leptoskit new` writes templates for **this** CLI version. Depend on the same leptoskit release in Cargo.toml (`cargo install leptoskit_cli --version …` matching the crate), or pass `--sdk-path` to a local checkout when the CLI itself was built from that checkout. Mixing a checkout CLI with crates.io crates (or the reverse) leaves scaffolds that do not compile.

`--sdk-path` puts the SDK outside the app workspace. `lk infra generate` and `leptoskit generate deploy` need every path dependency inside the workspace for the container build context—use a released (non-path) dependency before generating deploy/infra Dockerfiles, or keep OpenTofu output and use a documented deploy path that does not need those path crates.

## Components

A component is a capitalized function that returns a view, marked `#[component]`. Pass an explicit `#[derive(Props)]` struct (with optional `#[slot]` structs for structured children) or positional parameters; `#[component]` keeps the function callable directly and generates `Component::builder()`, and `leptoskit lint` checks for it (`component_attribute`):

```rust
use leptoskit::prelude::*;

#[derive(Props)]
pub struct SettingRowProps {
	#[prop(into)]
	pub title: String,
	#[prop(default)]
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
		.children(Fragment::new().with(Switch(true)))
		.build(),
);
```

Return `Element` when the caller will pass the component into `.child(…)`. `impl IntoView` is fine for fragments; `.child` on a leptoskit `View` needs an `Element`.

- `View`, `ScrollView`, `Row`, `Column`, `Card`, … take no arguments; `Text(content)`, `Button(label)`, `Image(source)`, `Switch(checked)`, `Status(text)`, and `Alert(text)` take their content.
- Style with Tailwind through `.class("…")`; it compiles to native layout and styles on every platform.
- Animate with Tailwind (`transition duration-300`, `translate-y-4`, `animate-spin`, `starting:opacity-0`) or with `.transition(…)`, `.entering(…)`, `.exiting(…)`, and `.layout_transition(…)` from `leptoskit::native::animation`. Change the value once; the platform animates it, so never step an animation from a timer in the guest.
- Handlers: `.on_press(|| …)`, `.on_change(|text: &str| …)`, `.on_toggle(|checked| …)`, `.on_value_change(|value| …)`.
- State that changes in place: hold it in a `RwSignal` and pass a closure, `Text(move || count.get().to_string())` or `.background(move || phase.get().colour())`. Writing the signal updates that node, including from an event handler. A list is `For(move || items.get(), |item| item.id, |item| row(item))` and a condition is `Show(move || open.get(), || panel())`; either one rebuilds its own children. `leptoskit::guest::spawn` runs a task, and the runtime polls it.
- State a screen keeps for itself, such as a chosen filter or a typed field: `let filter = remember(|| Filter::All);`, never `RwSignal::new` in the screen body, which a rebuild runs again and resets. Rows that move use `remember_keyed(&row.id, || …)`. In the browser, mount with `leptoskit::web::mount_element_to_body(move || app()).forget()` (or `hydrate_element_body`) so the values survive rebuilds there too. A query read on a screen fetches once even though the rebuild its data causes runs `use_query` again.
- State with many fields: `#[derive(Store)]` on the struct plus `ArcStore` from `leptoskit::store` (built right into `leptoskit` — no extra crate needed). Each field is its own signal — `store.title().get()` subscribes to that field only — and with `#[derive(Patch)]`, `store.patch(next)` notifies only the fields that changed. Handles that must never notify stay in a `StoredValue`.
- Accessibility: `.accessibility_label("…")`, `.role(Role::…)`. Give anything a test needs to find a stable `.test_id("…")`.

## RPC wire transport (JSON vs LKW binary wire)

RPC handlers (`#[query]`, `#[mutation]`, `#[action]`) and Rust types do not change when you enable binary wire — `leptoskit_rpc` negotiates JSON (`application/json`) and LKW v1 columnar binary (`application/vnd.leptoskit.wire.v1`) **simultaneously on the exact same `/rpc/<name>` routes** via HTTP `Content-Type` / `Accept` headers.

**Decision rule for agents (pick the simplest winning option — do not over-configure):**

1. **Keep JSON-only (default)** for small CRUD APIs, external webhook/curl integrations, or apps where payloads are tiny and bandwidth is not a bottleneck.
2. **Enable JSON + LKW Wire together** whenever an app returns tables/lists/feeds/telemetry, transfers binary blobs (`Vec<u8>`), or targets mobile/edge latency:
   ```toml
   [rpc]
   transports = ["json", "wire"]
   default_transport = "wire" # optional: makes first-party apps & newly generated SDKs default to binary wire
   ```
   Public/curl/third-party callers keep working on JSON, while first-party apps and generated SDKs speak binary wire (either via `default_transport = "wire"` or per-client opt-in):
   - Rust (`leptoskit_rpc::ClientConfig` or generated Rust SDK): `.wire()` / `.with_wire()`
   - TypeScript / Python SDK: `transport: "wire"` / `transport="wire"`
   - Go / Dart SDK: `TransportWire` / `WireTransport.wire`
3. **Always pick plain `"wire"` (Smart Auto-LZ4)** — never agonize over compression modes. Plain `"wire"` automatically skips LZ4 on small payloads (`< 384 B`, zero penalty on single-row RPCs) and skips incompressible data (encrypted bytes, JPEG/PNG), while compressing tables/feeds/logs **50x–640x smaller than JSON** and **4x–30x smaller than JSON+Gzip**.
   - Only override to `"wire+raw"` (`compress=none`) if the service sits exclusively behind an edge Brotli/zstd proxy on a fast LAN, or `"wire+deflate"` on severely bandwidth-constrained links (2G/satellite).
4. **Stay self-describing over stateless HTTP.** Only use `leptoskit_wire::SchemaCache` (compiled schema-ID mode, saving ~25–60 B per tiny message) inside persistent stateful streams (WebSockets, internal IPC/actor pipes) where both endpoints keep a live schema table.
5. **Prefer generated zero-dep SDK codecs (`TypeScript`, `Python`, `Go`, `Dart`, `Rust`)** over WASM — `wire.ts` is ~11.3 KB brotli (12.9 KB gzip) and decodes up to 8x faster than V8's `JSON.parse`. Reach for the universal `#![no_std]` Rust WASM bundle (~28.3 KB brotli / ~32.8 KB gzip / ~88 KiB raw) only as a fallback for languages without a native generated codec.

## Check your work

```bash
leptoskit lint --deny-warnings    # leptoskit's rules and clippy, side by side
leptoskit format                  # rustfmt, plus layout for any markup
leptoskit test run                # component and device tests
```

Test components with the shared Testing Library queries. `WidgetTester` renders headlessly with the real layout engine; `leptoskit_testing_library::render` renders in a real browser. Both implement `Queries`:

```rust
use leptoskit_testing::Finder;
use leptoskit_testing::Queries;
use leptoskit_testing::WidgetTester;

let mut tester = WidgetTester::new(counter, 390.0, 844.0)?;
tester.tap(&Finder::text("Add one"))?;
tester.get_by_text("Count: 1")?;
assert!(tester.query_by_text("Count: 0")?.is_none());
```

## Debug and ship via `lk mcp`

When something looks wrong in an app running under `leptoskit dev`, read the app instead of guessing from the code. The `leptoskit mcp` (`lk mcp`) server exposes both local DevTools/device tools and LeptosKit Cloud tools:

### Local DevTools and devices (talks to `leptoskit dev`)

1. `devtools_sessions` lists the running apps and their platforms.
2. `inspect_tree` (with `depth`, and `root` to look inside one node) shows each node's kind, text, classes, frame, and the source line that built it. Use the frame and the source line to find the code to change. `leptoskit debug` prints the same tree.
3. `inspect_node` and `explain_styles` give one node's details and the Tailwind classes styling it.
4. `query_cache` shows what data the screen has; `navigate` opens a route; `set_state` changes named state the app exposes to the devtools (with `leptoskit::devtools::expose`, which reports from web and native apps alike); `highlight` with `all_sessions` marks the same node on every platform.
5. `runtime_errors` lists failed plugin calls and server attempts. `performance` lists render commits. `snapshot` returns a compact accessibility tree with `@eN` refs (no Appium needed on Android) so follow-up `tap` and `enter_text` calls can target `{"by":"ref","value":"e1"}` (or pinned `"e1@<hash>"`); pass `unchanged_since` with the header's `hash` to poll cheaply. `read_logs` reads Android or iOS simulator logs, and `screenshot` returns an inline capture scaled to `max_edge` (default 1568 px, `0` for original) with its full-resolution path, dimensions, and per-axis coordinate scale factors (`scale_x` and `scale_y`).

### Offline trace debugging (native Wasm guests)

6. `trace_list` lists recorded `.lktrace` files in `.leptoskit/traces/`, newest first, with app, platform, outcome summary, and whether the matching guest binary is cached.
7. `trace_show` prints a trace's outcome (including panic message and `file:line:column`), header metadata, observation counts, and the last N inputs described in plain words (resolving event targets to widget kind, text/label, component, and source location when the cached guest allows).
8. `trace_replay` replays a trace deterministically against its matching guest `.wasm` and reports `Reproduced`, `Diverged`, or `NotReproduced`.
9. `trace_inspect` replays up to before a tape step and prints the committed element tree at that moment (bounded by `depth`).

### Debug a crash from a trace

1. **Show** the trace to read the failure and the steps leading up to it: `trace_show` (or `lk debug trace show <trace>`).
2. **Replay** to confirm the failure is deterministic: `trace_replay` (or `lk debug replay <trace>`). Confirm the output says `Reproduced` at the recorded step and panic location.
3. **Inspect** the element tree right before the failing or triggering steps: `trace_inspect` with `step` (or `lk debug replay <trace> --until <step> --depth 4`).
4. **Fix** the bug in your Rust component or handler and rebuild the native guest.
5. **Replay again** against the newly built guest (`lk debug replay <trace> --guest <path/to/app.wasm>` or after recording a new trace) to verify the original failure no longer reproduces (or where behavior changed).

### LeptosKit Cloud and database tools

6. `db_check` validates migrations and database configuration before shipping.
7. `cloud_estimate` previews the resolved release plan and monthly cost without deploying.
8. `cloud_deploy` packs, uploads, and deploys the current project (supports `environment`, `detach`, `org`, `project`).
9. `cloud_status` reads an environment's live HTTPS hostname and process readiness.
10. `cloud_logs` reads recent runtime logs (`process`, `since_minutes`, `contains`, `limit`).
11. `cloud_secrets_list` returns configured secret names and version metadata only — never secret values.
12. `cloud_invite_redeem` redeems an invite code (`code`, optional `org`) on an invite-only cloud (requires a signed-in person via `lk cloud login`).
13. `cloud_env_wake` wakes an idle-hibernated environment (`environment`, `org`, `project`) while preserving its database, secrets, and domains.
14. `cloud_billing_status` inspects the organization's plan, billing provider (Stripe or Solana), renewal status, and Solana subscription details (`org`).
15. `cloud_billing_solana_prepare` prepares unsigned on-chain Solana Subscriptions instructions (`plan`, `wallet`, optional `payer`, `org`); never accepts keypair paths or private keys — sign externally and confirm with `cloud_billing_solana_verify`.
16. `cloud_billing_solana_verify` verifies a signed and submitted Solana subscription delegation on-chain (`plan`, `wallet`, optional `tx_signature`, `org`) and activates/syncs the plan.
17. `cloud_billing_solana_cancel_prepare` prepares an unsigned Solana `CancelSubscription` transaction (`org`) to stop renewing at period end.
18. `cloud_billing_solana_resume_prepare` prepares an unsigned Solana `ResumeSubscription` transaction (`org`) to resume renewal before period end.

Cloud MCP tools never accept `url` or `rpc_url` (cloud origin comes only from `LEPTOSKIT_CLOUD_URL` or `[cloud].url`), never return secret values, and never accept private keys or keypair files.

To read and drive a phone or simulator without taking full-resolution screenshots on every step, loop on `snapshot` and `--locator-ref`: run `leptoskit device snapshot --device <id>` (add `--interactive` for actionable elements only, `--depth <n>` to limit nesting, or `--unchanged-since <hash>` when polling), act with `leptoskit device tap --device <id> --locator-ref e1` (or pin the hash with `e1@<hash>`) or `leptoskit device enter-text --device <id> --locator-ref e2 --text "..."` (which taps and types at the cursor without clearing existing text; `\n` sends Enter), and take a fresh `snapshot` after the screen changes (refs are saved positions from the last snapshot, not live handles). On Android, `adb` snapshot refs persist across CLI commands; driver snapshot refs (iOS, macOS, and Android `--driver`) live only in memory for one run, so put `snapshot` and its follow-up ref actions in a single `device run` document. Use `leptoskit device open-url`, `leptoskit device appearance --mode light|dark`, and `leptoskit device clear-app-data` for quick device actions, and `wait` inside `device run` documents. `leptoskit device sanity` installs and opens a native app, then injects tap, long press, pan, and pinch where that target can. `leptoskit device install` and `leptoskit device open` do the two steps on their own. To reach phones or simulators attached to another machine, register it with `leptoskit device remote add <name> ssh://[user@]host[:port]` (or `adb://host[:port]`, or `leptoskit device remote scan --add`), check it with `leptoskit device remote check`, and target it by unique `--device <id>` or explicit `--remote <name>` (and `target.remote` / `remote` over MCP).

Pass `session` (an id, `web`, `ios`, … or the app name) when more than one app is running. "No hub is running" means start `leptoskit dev` first.

## References

Read the one the task needs:

- [Platform-specific features](references/platforms.md): `leptoskit::target` capability checks and iOS, Android, desktop, watch, and extension APIs (including Live Activities, home/lock/Control Center widgets, menus, auto-updates, and current gaps).
- [Releasing to the stores](references/publishing.md): `leptoskit publish`, the steps it leaves, and how to finish them in each store's dashboard with computer use.
- [Browser extensions](references/extensions.md): the extension's surfaces, building, developing, and testing it.

## More

- LLM docs index (plain Markdown for every chapter): https://leptoskit.dev/llms.txt
- Full plain-Markdown docs in one file: https://leptoskit.dev/llms-full.txt
- LeptosKit Cloud guide: https://leptoskit.dev/docs/guide/41-leptoskit-cloud.html
- Linting rules and configuration: https://leptoskit.dev/docs/guide/23-linting.html
- How markup maps to builder calls: https://leptoskit.dev/docs/reference/view.html
- The components: https://leptoskit.dev/docs/reference/components.html
- Replaying crashes with traces: https://leptoskit.dev/docs/guide/43-trace-replay.html

## Legacy operator-enrolled console (`lk console`)

`lk console` (`lk console serve`, `lk console connect`, `lk console worker`, `infra.control_url`, `infra.hosted_state = true`) is the legacy operator-enrolled deployment dashboard for self-hosted `lk infra` installations. For new projects, use **LeptosKit Cloud** (`lk cloud`) or **Self-hosted** (`lk infra`). When maintaining an existing `lk console` installation, keep account/scoped keys outside TOML, push commits to the registered origin before deploying, preserve returned operation/plan IDs, and reconcile interrupted operations before retrying.
