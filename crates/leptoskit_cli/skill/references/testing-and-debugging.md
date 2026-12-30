# Testing, Linting, Formatting, DevTools & Trace Replay

## Component & integration testing (`leptoskit_testing`)

Write semantic, user-centric widget tests using `WidgetTester` (headless layout engine, fast on any OS) or `leptoskit_testing_library::render` (real browser DOM)—both implement the shared `Queries` trait:

```rust
use leptoskit_testing::{Finder, Queries, WidgetTester};

let mut tester = WidgetTester::new(counter_screen, 390.0, 844.0)?;
tester.tap(&Finder::text("Add one"))?;
tester.get_by_text("Count: 1")?;
assert!(tester.query_by_text("Count: 0")?.is_none());
```

`tester.set_text_scale(2.0)` lays the screen out for someone who doubled the text size on their device; give boxes that hold text `min-h-*`, not `h-*`.

Run tests with the CLI:

```bash
lk test run                         # component & configured device journeys (retains failure artifacts)
lk test web                         # headless browser tests
lk test extension                   # Chrome for Testing (--browser firefox for Firefox)
```

## Linting & formatting (`lk lint`, `lk format`)

```bash
lk lint --deny-warnings             # runs leptoskit's 17 rules (7 UI + 6 opt-in auditability + 4 CMS) + clippy side by side
lk lint --workspaces --deny-warnings # from a multi-app monorepo root
lk format                           # rustfmt + layout formatting (--check in CI)
```

### Built-in lint rules (`[lint.rules]` in `leptoskit.toml`)

UI & builder rules (default `"warn"` except `color_literal`, which defaults to `"allow"`):

1. `component_attribute` — requires `#[component]` on PascalCase component functions returning views
2. `markup_style` — enforces `[lint].markup = "builder"` (default), `"view"`, or `"any"`
3. `redundant_view` — flags a plain `View()` with no classes, props, or handlers wrapping a single child
4. `spacer_view` — flags an empty sized `View` used only as whitespace (use `gap-*` or `Spacer()`)
5. `children_last` — enforces setting builder props before `.child(...)` / `.children(...)`
6. `image_label` — requires `.aria_label(...)` / `.accessibility_label(...)` or `.aria_hidden(true)` on `Image`
7. `color_literal` — flags hand-written hex/RGB colors outside theme tokens (off by default)

Anti-obfuscation & verification rules (default `"allow"`; enable all six at once with `[lint] auditability = "standard"` or `"strict"`, and always evaluated strictly by `lk verify audit`):

8. `no_dynamic_eval` — catches `js_sys::eval`, `Function::new_*`, and `.eval(...)`
9. `no_opaque_inline_js` — catches `#[wasm_bindgen(inline_js = ...)]` and `RawHtml::trusted` containing `<script>` or `javascript:`
10. `no_unpinned_external_assets` — catches external `<script>` or `.js`/`.wasm` URLs without `integrity=`
11. `no_raw_env_secret` — catches direct `std::env::var` reads of secret-looking env vars outside `[verify.capabilities.secrets]`
12. `no_response_cloaking` — catches branching on `User-Agent`/forwarded IP/client-hint headers with bot/verifier identifiers
13. `no_opaque_build_script` — catches `build.rs` invoking network clients or opaque shells (`curl`, `wget`, `sh`, `bash`, `python`, `node`)

CMS content-safety rules (default `"warn"`; `[cms]` with `strict_keys = true` automatically elevates `cms_no_raw_key` to `"deny"`):

14. `cms_no_raw_key` — forbids raw string literals in `cms::Slot`, `cms::ImageSlot`, `cms::Region`, and `cms::Zone`; require a `#[derive(cms::Slots)]` enum variant
15. `cms_unused_slot` — cross-file check flagging declared `#[derive(cms::Slots)]` variants never referenced anywhere in source
16. `cms_deprecated_slot` — flags references to `#[derive(cms::Slots)]` variants marked `#[cms(deprecated = "...")]` or `#[deprecated]`
17. `cms_missing_fallback` — requires `.fallback(...)`, `.empty_if_unpublished()`, or variant `#[cms(fallback = "...")]` on CMS slot/image/region/zone/document views

`lk lint` skips Clippy on host crates not listed in `[app].platforms`, so `--web-only` or non-Linux hosts pass cleanly without unrelated SDKs.

## Live DevTools (`lk debug` & `lk mcp`)

Start `lk dev` (which runs the DevTools hub on port `7340` by default; `lk devtools fetch` pre-caches the UI offline). Expose custom app state for inspection/mutation with `leptoskit::devtools::expose("key", signal)`.

```bash
lk debug tree --depth 4             # print live element tree, frames, classes, and source lines
lk debug errors                     # print failed plugin calls and server errors
lk debug performance                # print render commit timings
lk debug open                       # print the DevTools web inspector URL
```

Over MCP (`lk mcp serve` / `lk mcp http`):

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

## Driving simulators, emulators & devices (`lk device`)

`lk device` reads and controls whatever is on a simulator, an emulator, a phone, a desktop, or a website. It has its own reference: [device-control.md](device-control.md) (`lk skill show device-control`).

## Offline crash debugging & trace replay (`.lktrace`)

Native Wasm guests record deterministic `.lktrace` files under `.leptoskit/traces/`.

<!-- {=mcpTraceTools} -->

| Tool            | CLI equivalent                           | What it does                                                                                                                |
| --------------- | ---------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| `trace_list`    | `lk debug traces`                        | Lists recorded `.lktrace` crash and session files with target, timestamp, and error summary                                 |
| `trace_show`    | `lk debug trace show <trace>`            | Shows trace metadata, outcome, observation counts, and trailing inputs in plain words                                       |
| `trace_replay`  | `lk debug replay <trace>`                | Deterministically replays a sealed `.lktrace` against a Wasm guest and reports `Reproduced`, `Diverged`, or `NotReproduced` |
| `trace_inspect` | `lk debug replay <trace> --until <step>` | Replays up to before a tape step and prints the committed element tree at that moment                                       |

<!-- {/mcpTraceTools} -->

### 5-step crash replay workflow

1. **Inspect:** `lk debug trace show <id>` (or MCP `trace_show`) to read the panic message, `file:line:column`, and plain-English trailing inputs.
2. **Reproduce:** `lk debug replay <id>` (or MCP `trace_replay`) to confirm `Reproduced` deterministically against the cached guest `.wasm`.
3. **Time-travel:** `lk debug replay <id> --until <step> --depth 4` (or MCP `trace_inspect`) to print the exact element tree right before the crash.
4. **Fix & rebuild:** patch your Rust component or handler and rebuild the native guest.
5. **Verify fix:** `lk debug replay <id> --guest <new_app.wasm>` to confirm the crash is `NotReproduced`.

## Cloud UAT & Test Seeding MCP (`lk cloud test`)

For deployed staging, preview, or bounded production canary environments on LeptosKit Cloud, use the environment's dedicated Test & Seeding MCP (`/api/{org}/{project}/{env}/test-mcp`) instead of mutating databases manually or touching real accounts:

1. **Discover policy & fixtures:** `initialize` (`2026-07-28`), read `test://guide`, and call `tools/list` / `test_policy`.
2. **Create a synthetic user:** call `test_create_user` with a unique `run_id` and an allowed synthetic email domain (`*.invalid` / `*.example`).
3. **Seed historical data:** call `fixture_<name>` (built with `#[mcp::fixture]`, `FixtureCx::backdate_days`, `Id::at(ts)`, and `cx.insert_rows(...)`).
4. **Reproduce & verify:** call `test_call_rpc` under real RLS as the synthetic user, mint a one-time browser login link or bearer token with `test_sign_in_user`, and inspect intercepted verification emails/OTPs via `test_inbox`.
5. **Clean up:** always call `test_cleanup_run` with your `run_id` and verify `test_list_users` has zero remaining accounts for the run.

See `references/mcp-and-agents.md` and `references/cloud-and-infra.md` for `#[mcp::fixture]`, `TestHarness`, `lk cloud test`, and three-key production Canary/Window controls.
