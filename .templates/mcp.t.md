# Shared MCP, DevTools, trace replay, and device-control blocks

Edit these blocks, then run `mdt update` (`devenv shell docs:update`).

<!-- {@mcpDevtoolsTools} -->
| Tool | What it inspects or controls |
| --- | --- |
| `devtools_sessions` | Lists connected web, desktop, mobile, and terminal sessions with platform and build metadata |
| `inspect_tree` | Returns the live component & element hierarchy with IDs, roles, and bounds |
| `inspect_node` | Inspects one element's props, text, ARIA attributes, layout box, and handlers |
| `explain_styles` | Explains every computed Tailwind utility and resolved style value on a node |
| `query_cache` | Lists cached `leptoskit_query` entries, staleness, inflight status, and last error |
| `navigate` | Navigates a running app to a route path |
| `highlight` | Highlights a node visually in the live window or browser tab |
| `set_state` | Updates an inspectable signal or state slot during debugging |
| `runtime_errors` | Returns captured panics, hydration mismatches, and uncaught runtime errors |
| `performance` | Reads frame timings, layout/diff durations, and render counters |
| `inspect_reactive_graph` | Dumps live reactive signals, memos, effects, owners, and dependency edges |
| `why_rendered` | Explains the exact causal signal/transaction chain that triggered a component render |
| `flight_recorder` | Reads zero-PII production/dev reactive + DOM commit breadcrumbs with source locations |
<!-- {/mcpDevtoolsTools} -->

<!-- {@mcpTraceTools} -->
| Tool | CLI equivalent | What it does |
| --- | --- | --- |
| `trace_list` | `lk debug traces` | Lists recorded `.lktrace` crash and session files with target, timestamp, and error summary |
| `trace_show` | `lk debug trace show <trace>` | Shows trace metadata, outcome, observation counts, and trailing inputs in plain words |
| `trace_replay` | `lk debug replay <trace>` | Deterministically replays a sealed `.lktrace` against a Wasm guest and reports `Reproduced`, `Diverged`, or `NotReproduced` |
| `trace_inspect` | `lk debug replay <trace> --until <step>` | Replays up to before a tape step and prints the committed element tree at that moment |
<!-- {/mcpTraceTools} -->

<!-- {@mcpCrashTools} -->
| Tool | CLI equivalent | What it does |
| --- | --- | --- |
| `crashes` | `lk crashes`, `lk crashes show <id>` | Reads the crashes the app's analytics service collected: where each was, its stack, its versions, and how many visits met it. Read-only |
<!-- {/mcpCrashTools} -->

<!-- {@mcpReviewTools} -->
| Tool | CLI equivalent | What it does |
| --- | --- | --- |
| `review_plan` | `lk review plan <file>` | Writes the tour the reviewer follows, or replaces it |
| `review_status` | `lk review status` | Says where the review stands: both builds, the screen the reviewer is on, what is different there, and what they asked for |
| `review_wait` | `lk review wait --after <entry>` | Waits until the reviewer comments, marks a step, or gives a verdict, and says what they did |
| `review_act` | `lk review say`, `go`, `show`, and `answer` | Speaks to the reviewer, takes them to a step or a version, or answers a comment |
<!-- {/mcpReviewTools} -->

<!-- {@mcpCloudTools} -->
| Tool | What it does |
| --- | --- |
| `cloud_estimate` | Estimates monthly cost from `[cloud]` in `leptoskit.toml` without deploying |
| `cloud_deploy` | Archives source and triggers a rolling deployment to LeptosKit Cloud |
| `cloud_status` | Reads environment state, readiness, live URL, and replica health |
| `cloud_logs` | Fetches recent runtime logs for an environment |
| `cloud_secrets_list` | Lists secret **names** only (never reveals secret values) |
| `cloud_test_status` | Reads an environment's Test & Seeding MCP policy, limits, and endpoint URL (read-only) |
| `cloud_invite_redeem` | Redeems an operator invite code for invite-only clouds |
| `cloud_env_wake` | Wakes a hibernated preview or scale-to-zero environment |
| `cloud_billing_status` | Checks current plan, usage metering, and payment status |
| `cloud_billing_solana_prepare` | Builds an unsigned Solana Subscriptions transaction for wallet approval |
| `cloud_billing_solana_verify` | Verifies a signed Solana billing transaction on-chain |
| `cloud_billing_solana_cancel_prepare` | Builds an unsigned Solana subscription cancellation transaction |
| `cloud_billing_solana_resume_prepare` | Builds an unsigned Solana subscription resume transaction |
| `db_check` | Validates Rust database schemas and migration drift before deploying |
<!-- {/mcpCloudTools} -->

<!-- {@mcpVerifyTools} -->
| Tool | CLI equivalent | What it does |
| --- | --- | --- |
| `verify_live_site` | `lk verify live <origin>` | Verifies a live origin end-to-end (DSSE policy, RFC 6962 transparency proofs, live asset SHA-256/SRI, HTML CSP/SRI, capabilities, signed HTTP receipts) |
| `verify_deployment_policy` | `lk verify deployment` | Authenticates a signed DSSE `deployment.json` against pinned Ed25519 public keys and returns the `VerificationMachine` report |
| `audit_project_safety` | `lk verify audit [path]` | Runs `AuditMachine` over a local repository to detect `Cargo.lock` tracking contradictions, 6 anti-obfuscation violations, `build.rs` scripts, and `unsafe` usage |
| `verify_receipt` | `lk verify live --receipt-path` | Verifies an RFC 9530 `Content-Digest` + RFC 9421 Ed25519 signed HTTP response receipt through `ReceiptMachine` |
| `verify_trust_score` | `lk verify score [path]` | Computes a deterministic 0–100 Trust Score across 4 pillars with anti-gaming caps, remote `trust-score.json` inflation detection, and prioritized upgrade steps |
<!-- {/mcpVerifyTools} -->

<!-- {@mcpCloudSecurityRules} -->
- **No secret exfiltration:** `cloud_secrets_list` returns key names only; secret values are never exposed over MCP.
- **No private keys:** Solana billing tools return unsigned transactions for an external wallet to sign — private keys never touch the CLI or MCP server.
- **Explicit URLs only:** Cloud tools never follow untrusted redirects or accept arbitrary override URLs outside configured `api_url` / `rpc_url` endpoints.
- **Authenticated HTTP transport:** `lk mcp http` binds to loopback (`127.0.0.1:7331` by default), requires a `0o600` bearer token from `$XDG_CONFIG_HOME/leptoskit/mcp-http.token` (or `~/.config/leptoskit/mcp-http.token`), enforces `application/json`, validates `Host`, and rejects browser `Origin` / `Sec-Fetch-Site` headers.
<!-- {/mcpCloudSecurityRules} -->

<!-- {@deviceSnapshotLoop} -->
LeptosKit controls simulators, emulators, connected phones, browsers, and desktop windows. For local Android, `lk device boot` prefers apksim on Apple Silicon Macs and x86-64 Linux with Google’s Android CLI. It runs one APK on API 37. Use `lk device boot --android-runtime emulator` for Play services, camera access, recording or other API levels.

Read the screen, act on what it lists, and read it again.

1. Take a `snapshot`: the screen as text, with a ref such as `@e3` for everything that takes input. It is cheaper than a `screenshot` and leaves nothing to guess.
2. Act on a ref or on visible text (`tap`, `enter_text`, `scroll_to`, `press_key`, `back`). Refs stay valid for later commands, and an element that moved or is under the keyboard is found again.
3. End the action with the new screen: `--show` on the command line, or a `snapshot` step at the end of the MCP `control` call. Several steps in one call save a round trip each.
4. Take a `screenshot` only to judge how something looks.
<!-- {/deviceSnapshotLoop} -->

<!-- {@mcpAppBestPractices} -->
1. **Default to least privilege:** Keep `expose = "annotated"` and `scope_visibility = "filtered"` in `[mcp]`, define cumulative scopes with `mcp::levels!`, and set `#[default_cap = ...]` to a safe non-destructive tier. Never ship `expose = "public"` (`lk mcp doctor --release` blocks it).
2. **Attribute order & crate path:** Always place `#[mcp::tool]` and `#[mcp::hidden]` **above** `#[api]` or `#[rpc::*]`. If your crate depends only on `leptoskit = { features = ["mcp", ...] }` without a direct `leptoskit_mcp` dependency, pass `crate = "leptoskit::mcp"` on each proc-macro attribute (or add `leptoskit_mcp` directly).
3. **Never rely on confirmation alone for older clients:** A declarative `confirm = "..."` and `cx.confirm(...)` trigger stateless MRTR confirmations on MCP `2026-07-28`, but pass through on older protocol versions (`< 2026-07-28`) that lack MRTR elicitation. Put destructive operations in a higher `mcp::levels!` scope so older clients still require explicit higher-tier OAuth consent.
4. **Configure shared secrets & durable tasks for multi-replica production:** The default `ElicitationSealer::ephemeral()` uses a random per-process key and `InMemoryTaskBackend` stores task state in process memory. In multi-replica deployments, pass a shared `.elicitation_secret(...)` from your secrets vault and back long-running work with a persistent `TaskBackend` or `#[rpc::job]`.
5. **Single source of truth for agent instructions:** Define workflows, safety rules, and per-level instructions once in `mcp::Guide` (keeping `.prompt_injection_guard(true)` enabled). That single guide feeds `initialize`/`server/discover` `instructions`, `prompts/get`, `resources/read`, `skills/list` + `skills/get` (SEP-2640), and generated provider plugin files (`SKILL.md`, `GEMINI.md`).
6. **Prevent provider plugin drift in CI:** Call `server.export_manifest_if_requested()` before binding your HTTP listener, then gate CI on `lk mcp plugin generate --check` and `lk mcp doctor --release --from <spec.json>`.
7. **Scoped PAT hygiene:** When using `auth = "pat"` or `"idp_and_pat"`, register the `leptoskit_mcp` schema pack (`leptoskit::db::packs!(leptoskit_auth, leptoskit_idp, leptoskit_mcp)`), scope PATs to the minimum required `AccessLevels` tier, and attach an `AuditSink` (which is guaranteed secret-free and payload-free).
<!-- {/mcpAppBestPractices} -->
