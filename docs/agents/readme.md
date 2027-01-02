# Agent and maintainer notes

Notes for people and coding agents working on leptoskit itself. The public site in `docs/src` is for app authors; anything about how this repository is built, tested, operated, or designed lives here or in [`CONTRIBUTING.md`](../../CONTRIBUTING.md). Start with [`AGENTS.md`](../../AGENTS.md).

## Contributor workflow, docs, and CI

| File                                                 | What it covers                                                                                                                |
| ---------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| [docs-site.md](docs-site.md)                         | Who the public docs are for, how to write a page, and what the strict docs build rejects.                                     |
| [website-design.md](website-design.md)               | Paper-and-ink design system and Skribble asset notes for `leptoskit.dev`.                                                     |
| [playground.md](playground.md)                       | Architecture and deployment notes for the `/play/` browser playground.                                                        |
| [public-demo.md](public-demo.md)                     | Architecture and synthetic dataset notes for the public admin demo.                                                           |
| [images.md](images.md)                               | The no-committed-images rule: Backblaze and GitHub attachment commands, URL checks, and the allowlist.                        |
| [platform-validation.md](platform-validation.md)     | What CI runs per platform, the platform probe, the widget journey, and the native fixtures.                                   |
| [performance.md](performance.md)                     | Fast-lane (`verify`, `rpc`, `reactive-query`) and rendering PR benchmarks, advisory regression alerts, and local commands.    |
| [ci-gate.md](ci-gate.md)                             | How the `monochange ci` gate skips heavy jobs on pull requests, how `ci-verify` learns on `main`, and how to add a gated job. |
| [cli-compatibility.md](cli-compatibility.md)         | How to capture the `lk` baseline and review MonoChange findings on pull requests.                                             |
| [testing.md](testing.md)                             | What `leptoskit_testing` borrowed from other frameworks, and why.                                                             |
| [mutation-testing.md](mutation-testing.md)           | How to find the changes that no test notices, what is left out, and what runs on GitHub.                                      |
| [solana-wallet-release.md](solana-wallet-release.md) | Lockstep release notes for `solana_kit_leptoskit`.                                                                            |

## Native hosts, renderers, and plugins

| File                                                             | What it covers                                                                                                        |
| ---------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| [platform-capability-matrix.md](platform-capability-matrix.md)   | Generated destination support matrix checked against the registry's host model.                                       |
| [native-capability-contracts.md](native-capability-contracts.md) | The versioned host descriptor, required vs optional capabilities, code push binding, and remaining per-platform gaps. |
| [guest-thread.md](guest-thread.md)                               | Running iOS and Android guests off the UI thread: ownership handoff, frames, plugin calls, and Rive.                  |
| [harmonyos.md](harmonyos.md)                                     | HarmonyOS checks that need no device and the dedicated SDK workflow.                                                  |
| [tui.md](tui.md)                                                 | The terminal backend's cell model, input ownership, runners, and coverage floor.                                      |
| [native-logging.md](native-logging.md)                           | Where the runtime's records go, the rules that keep failures visible, and the tests covering each path.               |
| [plugin-internals.md](plugin-internals.md)                       | Plugin bridge ownership, resource limits, copies, and the plugin test suites.                                         |
| [plugin-port-inventory.md](plugin-port-inventory.md)             | The Expo, Tauri, and Electron plugin port ledger, verification status, and completion gates.                          |
| [plugin-platforms-plan.md](plugin-platforms-plan.md)             | Architecture for running runtime plugins across desktop, mobile, and HarmonyOS hosts.                                 |
| [css-coverage.md](css-coverage.md)                               | Which tests back each row of the CSS coverage reference, and how to run them.                                         |
| [rive.md](rive.md)                                               | Native Rive ownership, raster limits, image formats, frame scheduling, and verification.                              |
| [3d.md](3d.md)                                                   | 3D scenes in `leptoskit_3d`: scene ownership, loader and renderer, and native/web hosts.                              |
| [xr.md](xr.md)                                                   | `leptoskit_xr`: frame stream, backends, Meta Quest target, and remaining device work.                                 |
| [gpu-canvas.md](gpu-canvas.md)                                   | The GPU canvas in `leptoskit_canvas`: `Canvas` element, retained `LK2D` ops, and surface hosting.                     |
| [code-splitting.md](code-splitting.md)                           | Web and native code-splitting investigation and shared API notes.                                                     |
| [arena-findings.md](arena-findings.md)                           | Gaps and slow paths surfaced by the cross-framework arena benchmarks.                                                 |

## Full-stack runtime, data, auth, and MCP

| File                                                                     | What it covers                                                                                                       |
| ------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------- |
| [mcp-spec-tracking.md](mcp-spec-tracking.md)                             | Pinned MCP specification revision (`2026-07-28`), `rmcp` baseline, wire invariants, and vendor OAuth/plugin notes.   |
| [database-plan.md](database-plan.md)                                     | Architecture for `leptoskit_db`: schemas as Rust structs, migrations, RLS policies, shapes, geospatial, and vectors. |
| [schema-consolidation.md](schema-consolidation.md)                       | Schema consolidation and release-aware migration compaction design.                                                  |
| [migration-window-fixture/readme.md](migration-window-fixture/readme.md) | Fixture workspace for online schema rollout windows (`MigrationWindow` / `MigrationContract`).                       |
| [auth-plan.md](auth-plan.md)                                             | Architecture for `leptoskit_auth` and `leptoskit_idp`: passkeys, MFA, OAuth, account linking, and OIDC IdP.          |
| [auth-best-in-class.md](auth-best-in-class.md)                           | Accepted authentication quality benchmarks and remaining work.                                                       |
| [auth-threat-model.md](auth-threat-model.md)                             | Security threat model for `leptoskit_auth` and `leptoskit_idp`: controls, tests, and gaps.                           |
| [idp-certification.md](idp-certification.md)                             | OpenID Connect certification profile tracking for `leptoskit_idp`.                                                   |
| [saml-review.md](saml-review.md)                                         | External security review packet for SAML single sign-on.                                                             |
| [realtime-plan.md](realtime-plan.md)                                     | Architecture for live queries, mutations, channels, presence, durable jobs, and change capture in `leptoskit_rpc`.   |
| [lk-pod-evaluation.md](lk-pod-evaluation.md)                             | Evaluation of binary TLV wire alternatives versus the shipped JSON / LKW v1 RPC wire.                                |
| [notifications-service.md](notifications-service.md)                     | Architecture contract for `leptoskit_notifications`.                                                                 |
| [services.md](services.md)                                               | Separate processes declared in `leptoskit.toml`, isolation boundaries, and scaling notes.                            |
| [analytics-service.md](analytics-service.md)                             | Architecture for the embedded/service analytics engine, storage tiers, flags, replay, and admin UI.                  |
| [analytics-and-infra-plugins.md](analytics-and-infra-plugins.md)         | Analytics and infrastructure plugin contract notes.                                                                  |
| [admin-design.md](admin-design.md)                                       | Design direction for `leptoskit_admin`: layout, tokens, chart palette, components, and screens.                      |

## Tooling, debugging, publishing, and cloud

| File                                                               | What it covers                                                                                                          |
| ------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------- |
| [devtools-plan.md](devtools-plan.md)                               | Architecture for the LeptosKit debugger hub, panel, reactive graph inspection, and MCP tools.                           |
| [guided-reviews.md](guided-reviews.md)                             | How `leptoskit review` runs two versions, the shared room, what `compare` reports, and what comes next.                 |
| [debug-replay-plan.md](debug-replay-plan.md)                       | Deterministic Wasm guest trace recording, redaction, sealing, and headless replay.                                      |
| [device-control-best-in-class.md](device-control-best-in-class.md) | Agent device-control survey, SSH remote execution, and locator snapshot design.                                         |
| [extension-plan.md](extension-plan.md)                             | Browser extension platform architecture across Chromium, Firefox, and Safari.                                           |
| [publishing-plan.md](publishing-plan.md)                           | Architecture for `leptoskit publish` and `leptoskit skill` across extension stores, App Store Connect, and Google Play. |
| [preview-sandbox.md](preview-sandbox.md)                           | Multi-platform preview sandbox design notes.                                                                            |
| [verification-plan.md](verification-plan.md)                       | Backend bundle integrity, reproducible builds, attested execution, and signed receipts.                                 |
| [cloud.md](cloud.md)                                               | LeptosKit Cloud: crates, `[cloud]` config, deployment lifecycle, worker protocol, pricing, and status.                  |
| [cloud-agent-evals.md](cloud-agent-evals.md)                       | Blind-agent eval scenarios for linked Cloud shipping, rollback safety, Postgres TLS/CA, and escalation.                 |
| [cloud-design.md](cloud-design.md)                                 | Design direction for the LeptosKit Cloud console across web and mobile.                                                 |
| [cloud-platform.md](cloud-platform.md)                             | Generated k3s infrastructure, add-ons, secret references, node growth, and recovery checks.                             |
| [cloud-release-secrets.md](cloud-release-secrets.md)               | Dedicated 1Password vault and release credential resolution.                                                            |
| [cloud-apple-push-key.md](cloud-apple-push-key.md)                 | How the owner's Apple push key reaches LeptosKit Cloud.                                                                 |
| [cloud-release-rollouts.md](cloud-release-rollouts.md)             | Kubernetes release rollout adapter, RBAC manifests, migration Job cloning, and preflight checks.                        |
| [cloud-hosted-auth.md](cloud-hosted-auth.md)                       | Hosted authentication setup for LeptosKit Cloud apps.                                                                   |
| [cloud-notifications.md](cloud-notifications.md)                   | Managed notification service integration in LeptosKit Cloud.                                                            |

The Flutter widget audit behind the component catalog lives at [`.audit/component-catalog/flutter-widgets.tsv`](../../.audit/component-catalog/flutter-widgets.tsv).
