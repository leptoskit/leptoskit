# RPCs beside plain Axum routers

Many production servers expose two distinct HTTP surfaces from the same process:

- **Product RPCs (Class A):** UI-facing `#[api]` server functions, `#[rpc::query]`, and `#[rpc::mutation]` operations served under `/rpc` / `/api`, published in OpenAPI and generated clients, and authenticated with the app's user session (browser cookies or native bearer tokens via `Identify`).
- **Machine APIs (Class B):** webhooks (GitHub, Stripe), OIDC / workload token exchanges, embed endpoints, or raw streaming/CLI endpoints built as plain Axum routers that must **not** appear in `#[api]` / OpenAPI or use cookie auth.

Keep Class B endpoints as ordinary Axum handlers on a dedicated sub-router (never annotated with `#[api]` or `#[server]`), apply their own auth middleware with `.layer(...)`, and merge or nest them **before** `.leptoskit_routes(...)`:

```rust,ignore
use axum::Router;
use axum::routing::post;
use leptoskit::server::LeptoskitRoutes as _;

fn machine_api_router(state: MachineState) -> Router {
	Router::new()
		.route("/webhooks/github", post(handle_github_webhook))
		.route("/oidc/exchange", post(exchange_oidc_token))
		.route("/cli/tasks/{id}", post(ingest_cli_task))
		.layer(axum::middleware::from_fn_with_state(
			state.clone(),
			verify_machine_auth,
		))
		.with_state(state)
}

let app = Router::new()
	// 1. Machine APIs under dedicated prefixes with their own auth layer
	//    (invisible to `#[api]` / OpenAPI / generated SDKs).
	.nest("/machine", machine_api_router(machine_state))
	// 2. Product RPCs + live socket (cookie / first-party Identify auth).
	.merge(rpc_server.router())
	// 3. Static assets and SSR / file-router pages last so catch-all routes
	//    never shadow machine or RPC paths.
	.leptoskit_routes(ssr, routes, shell);
```

Key rules to avoid route or schema collisions:

1. **Mount order:** attach plain Axum machine routers and `rpc_server.router()` before `.leptoskit_routes(...)` so a root `+not-found.rs` catch-all never intercepts machine requests, and keep machine routes on a non-overlapping prefix (such as `/machine/*` or `/webhooks/*`) instead of `/rpc/*` or `/api/*`.
2. **OpenAPI / SDK isolation:** plain Axum routes are never discovered by `leptoskit_rpc::spec::export_if_requested()`. If you have internal `#[api]` server functions that should stay out of public SDKs, mark them `#[api(internal)]` or filter them with `[rpc] exclude = ["internal_*"]`.
3. **Separate auth boundaries:** scope webhook HMAC or OIDC bearer verification onto the machine `Router` itself via `.layer(...)`, and leave first-party session cookie / `Identify` middleware on the product RPC and SSR routers. Neither surface needs `leptoskit_idp` unless you opt into it.
