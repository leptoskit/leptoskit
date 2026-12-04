---
"leptoskit": major
"leptoskit_web": minor
"leptoskit_reactive": minor
"leptoskit_native": major
"leptoskit_rpc": major
"leptoskit_rpc_macros": minor
"leptoskit_query": major
"leptoskit_router": major
"leptoskit_axum": minor
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
"leptoskit_idp": minor
"leptoskit_db": minor
"leptoskit_docs": major
"leptoskit_admin": minor
"leptoskit_admin_pages": minor
"leptoskit_deploy_console": minor
"leptoskit_devtools": minor
"leptoskit_extension": minor
"leptoskit_testing_library": minor
"leptoskit_cli": minor
"leptoskit_log": patch
---

# Drop external Leptos stack in favor of owned runtime

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.
