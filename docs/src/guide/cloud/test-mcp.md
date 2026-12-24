# Test & Seeding MCP for Cloud Environments

Testing a deployed staging, preview, or production app usually hits the same wall: you need synthetic users, realistic multi-day history (for charts, billing cycles, or pagination bugs), a way to sign in as those users without touching real accounts, and a way to read verification emails or OTP codes without sending mail to real addresses.

**LeptosKit Cloud Test & Seeding MCP** exposes a dedicated, per-environment Streamable HTTP MCP (`2026-07-28`) server on the Cloud control plane (`/api/{org}/{project}/{env}/test-mcp`). Coding agents and QA teams can create short-lived synthetic users, run typed Rust seeding fixtures (including backdated `Id::at(ts)` rows), call your app's RPCs under real row-level security, read intercepted verification emails, mint one-time browser sign-in links, and clean up every trace of a test run—without exposing any public backdoor on your app and without ever touching real customer accounts.

The MCP server runs on LeptosKit Cloud's control plane (Linux/macOS/Windows clients can connect via HTTP), and the synthetic users and fixtures work for apps deployed to Cloud serving web, iOS, Android, macOS, Windows, Linux, terminal, browser extensions, HarmonyOS (experimental), Meta Quest (experimental), and Wear OS / watchOS (experimental) clients.

## Quickstart (staging or preview)

### 1. Write typed seeding and canary fixtures

Add a `#[mcp::fixture]` function in your server crate. Use `#[db(on_delete = cascade)]` on foreign keys referencing `Account` so deleting a synthetic user sweeps all of its seeded rows automatically, `cx.require_synthetic(account_id)` before writing rows, `cx.backdate_days(n)` with `Id::at(ts)` for historical time-series data, and `cx.insert_rows(...)` to insert rows with explicit backdated IDs:

```rust
use leptoskit::auth::Account;
use leptoskit::db::{Id, Timestamp, table};
use leptoskit::mcp::{self, CreateTestAccountRequest, FixtureCx, McpError};
use serde::{Deserialize, Serialize};

#[table(name = "notes", index(owner_id))]
pub struct Note {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub owner_id: Id<Account>,
	pub title: String,
	pub recorded_at: Timestamp,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SeededNotes {
	pub count: u32,
}

/// Seeds `days` days of backdated notes for a synthetic test user (non-production only).
#[mcp::fixture(crate = "leptoskit::mcp", title = "Seed historical notes")]
pub async fn seed_historical_notes(
	cx: &FixtureCx,
	account_id: Id<Account>,
	days: u32,
) -> mcp::Result<SeededNotes> {
	if days == 0 || days > 90 {
		return Err(McpError::invalid_params("days must be between 1 and 90"));
	}
	cx.require_synthetic(account_id).await?;

	let mut rows = Vec::with_capacity(days as usize);
	for offset in (0..days).rev() {
		let ts = cx.backdate_days(i64::from(offset));
		rows.push(Note {
			id: Id::at(ts),
			owner_id: account_id,
			title: format!("Day -{offset} entry"),
			recorded_at: ts,
		});
	}
	cx.insert_rows(rows).await?;
	Ok(SeededNotes { count: days })
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CanaryOut {
	pub account_id: Id<Account>,
	pub email: String,
}

/// Safe production canary fixture (exposed in production only when `allow_canary = true`).
#[mcp::fixture(
	crate = "leptoskit::mcp",
	canary = true,
	title = "Canary smoke check"
)]
pub async fn canary_check(cx: &FixtureCx) -> mcp::Result<CanaryOut> {
	let created = cx
		.create_user(CreateTestAccountRequest {
			tag: Some("canary".to_owned()),
			..CreateTestAccountRequest::default()
		})
		.await?;
	Ok(CanaryOut {
		account_id: created.account.account_id,
		email: created.account.email,
	})
}
```

If your server crate depends directly on `leptoskit_mcp`, you can write `#[leptoskit_mcp::fixture(...)]` without `crate = "leptoskit::mcp"`.

Mount `TestHarness` alongside your `Auth` and `RpcServer` routers:

```rust
use leptoskit::mcp::TestHarness;

let harness = TestHarness::builder(auth.clone())
	.rpc(rpc.clone())
	.build()?;

let router = axum::Router::new()
	.merge(rpc.router())
	.merge(auth.router())
	.merge(harness.router())
	.layer(auth.layer());
```

`Auth::from_config` automatically configures synthetic test accounts from `[cloud.test_mcp]` in `leptoskit.toml` and intercepts outbound mail addressed to synthetic accounts so verification emails never leave to your real mail provider.

### 2. Enable Test MCP on staging and mint a scoped token

All deployed environments start **disabled** by default (`403 test_mcp_disabled`). Enable Test & Seeding MCP on a non-production environment (either in the Cloud Console's environment overview or with `lk cloud test`), mint an environment-bound token, and print a ready-to-paste MCP client config:

```sh
# 1. Enable on staging (developers, admins, and owners)
lk cloud test enable -e staging

# 2. Mint a short-lived token bound strictly to staging's Test MCP
lk cloud test token create uat-agent -e staging --expires-hours 24
export LEPTOSKIT_CLOUD_TEST_TOKEN="lkc_..."

# 3. Print ready-to-paste MCP client JSON (uses ${LEPTOSKIT_CLOUD_TEST_TOKEN})
lk cloud test mcp-config -e staging
```

You can also opt a non-production environment in declaratively in `leptoskit.toml`:

```toml
[cloud.test_mcp]
allowed_domains = ["test.invalid"]
max_active_users = 200
max_ttl_minutes = 4320
allow_rpc_bridge = true

[cloud.environments.staging]
test_mcp = true
```

<Callout kind="note" title="Environment kind, not environment name">

LeptosKit Cloud classifies every environment structurally as `production`, `staging`, or `preview` and injects `LEPTOSKIT_ENVIRONMENT_KIND` into every release. Even if your main production environment is named `live` or `main`, its kind is still `production`, so declarative `test_mcp = true` and always-on `enable` are refused on it.

</Callout>

## Built-in MCP tools and resources

When an agent connects to `/api/{org}/{project}/{env}/test-mcp`, the server exposes:

| Tool / Resource                 | What it does                                                                                                                     |
| ------------------------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| `test://guide` / `test://policy` | Live workflow instructions, available fixtures, active limits, and cleanup rules                                                |
| `test_policy`                   | Inspects the effective intersection of Cloud and App caps, allowed domains, and fixture list                                     |
| `test_create_user`              | Creates a synthetic account in `auth.test_accounts` under an allowed `*.invalid` / `*.example` domain with a `run_id` and TTL    |
| `test_sign_in_user`             | Mints a one-time 2-minute browser sign-in link (`/auth/test-sign-in?token=...`) and/or a short-lived bearer token                |
| `test_list_users`               | Lists active synthetic accounts (optionally filtered by `run_id` or `tag`); never lists real accounts                            |
| `test_inbox`                    | Reads intercepted verification emails and OTP codes sent to a synthetic account                                                  |
| `fixture_<name>`                | Runs each registered `#[mcp::fixture]` allowed in the current environment                                                        |
| `test_call_rpc`                 | Calls an app RPC operation as a synthetic user under real RLS (when enabled by both Cloud and App; disabled in Canary Mode)      |
| `test_delete_user`              | Deletes one synthetic account and cascades its rows                                                                              |
| `test_cleanup_run`              | Runs optional `on_cleanup_run` hooks and deletes every synthetic account tagged with `run_id`                                    |

## Safe verification in production

Production environments can **never** be set to always-on `enabled` and can **never** be unlocked from `leptoskit.toml`. Running synthetic checks in production requires **three independent locks**:

1. **App opt-in:** Enable `[cloud.test_mcp.production] allow_canary = true` in `leptoskit.toml` and explicitly mark only safe synthetic fixtures with `#[mcp::fixture(canary = true)]`. Every other fixture is hidden and rejected on production.
2. **Owner/Admin fresh-MFA activation:** An organisation owner/admin or project admin with a fresh sign-in (last 5 minutes) activates either:
   - a **time-boxed break-glass window** (auto-closes after up to 4 hours, returning `403 test_mcp_window_expired` once elapsed; mandatory `--reason`):
     ```sh
     lk cloud test enable -e production --window 60m --reason "Verify checkout bugfix INC-412"
     ```
   - or **bounded Canary Mode** (strict caps: `<= 25` active synthetic users, `<= 24h` TTL, `canary.invalid` domain, `test_call_rpc` disabled, mandatory `--reason`):
     ```sh
     lk cloud test enable -e production --canary --reason "Post-deploy synthetic login check"
     lk cloud test token create prod-canary -e production --expires-hours 12
     ```
3. **Runtime isolation and kill switch:** Every operation verifies membership in `auth.test_accounts`—real customer accounts cannot be listed, signed into, read, modified, or deleted (refused with `403 not_synthetic_account`, surfaced over MCP as `isError: true` with `test_refused: not_synthetic_account`). At any time, run the kill switch to immediately close the endpoint and sweep every active synthetic account:
   ```sh
   lk cloud test disable -e production --cleanup --reason "Verification complete"
   ```

## Limitations and security guarantees

- **Zero public test routes:** Deployed apps only accept `/auth/test/*` and `/_leptoskit/test/*` requests carrying a single-use, 2-minute Ed25519 `lk-platform+jwt` minted by the Cloud control plane for that exact environment.
- **One-time browser links without token oracles:** Redeeming a `/auth/test-sign-in?token=...` link consumes it atomically and sets a bounded `HttpOnly` session cookie. Unknown, expired, and already-consumed links all return the same `400 sign_in_expired` response so unauthenticated callers cannot probe link state.
- **Strict token isolation:** `test_data` (non-prod) and `test_canary` (production) tokens are bound to one `(project, environment)` and cannot read Cloud projects, variables, secrets, or logs, and cannot reach any other environment's Test MCP (`404 project_not_found` or `404 environment_not_found`).
- **No external mail leakage:** Verification emails and OTPs for synthetic users are intercepted in memory before reaching your mail provider. Because `TestMailbox` is in-memory per app instance, multi-replica apps should keep synthetic inbox checks within the same short test flow.
- **No privileged synthetic roles:** Synthetic users are denied `operator` and `superadmin` roles regardless of caller input.
