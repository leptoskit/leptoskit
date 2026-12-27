# LeptosKit Cloud Test & Seeding MCP

Engineering reference and security architecture for LeptosKit Cloud's per-environment Test & Seeding MCP (`POST /api/{org}/{project}/{env}/test-mcp`).

## Architecture

The feature spans five crates so the app never exposes a public testing surface and real customer accounts can never be touched by test tooling:

1. **Historical seeding (`leptoskit_db`):** `Id::at(Timestamp)` constructs backdated UUIDv7 primary keys for realistic time-series and keyset-pagination fixtures; `insert_row` / `insert_rows` insert full rows with explicit `Id`s (still subject to RLS and `on_delete = cascade` foreign keys).
2. **Configuration (`leptoskit_config`):** `[cloud.test_mcp]` (`enabled`, `allowed_domains`, `max_active_users`, `max_ttl_minutes`, `allow_rpc_bridge`, `production.allow_canary`, `production.max_active_users`, `production.max_ttl_minutes`, `production.allowed_domains`) and `[cloud.environments.<name>].test_mcp` (non-production only; Cloud rejects `test_mcp = true` on `EnvironmentKind::Production`).
3. **Synthetic identity isolation (`leptoskit_auth`):**
   - `auth.test_accounts` table (`account_id` PK with `on_delete = cascade`, `run_id`, `tag`, `created_by`, `created_at`, `expires_at`).
   - `Purpose::TestSignIn` one-time browser sign-in tokens (`GET /auth/test-sign-in?token=...`, single-use, 2-minute TTL, `Cache-Control: no-store`, relative `return_to` only).
   - `TestInterceptMailer` wraps the app's configured mailer whenever `test_accounts` is configured: mail addressed to any synthetic account is captured into the in-memory bounded `TestMailbox` and **never** leaves to external SMTP/API providers.
   - Structural environment classification via `TestEnvironmentKind::{Production, Staging, Preview}` read from `LEPTOSKIT_ENVIRONMENT_KIND` (injected by Cloud releases and cross-checked against the `env_kind` claim in `lk-platform+jwt`), failing closed to `Production` in release builds when unset or unrecognized.
   - Internal platform routes under `/auth/test/*` require a single-use, 2-minute Ed25519 `lk-platform+jwt` signed by the Cloud Control Plane and carrying a `PlatformOperation::Test*` operation claim.
   - Every `/auth/test/*` handler checks `auth.test_accounts` first and refuses any non-synthetic account with `403 not_synthetic_account`.
4. **App fixtures & RPC bridge (`leptoskit_mcp_macros`, `leptoskit_mcp`):**
   - `#[mcp::fixture]` registers typed async fixture handlers via `inventory`, with optional `name`, `title`, `canary = true` (default `false`), and `environments = [...]`. Naming `"production"` in `environments` without `canary = true` is a compile-time macro error.
   - `FixtureCx` gives fixture authors `create_user`, `require_synthetic`, `backdate_days`/`backdate_hours`, `id_at`, `insert_row`/`insert_rows`, `db()` (system connection for backdated seeding), and `as_synthetic(account_id)` (RLS-enforced handle scoped strictly to a verified synthetic user).
   - `TestHarness` mounts `/_leptoskit/test/capabilities`, `/_leptoskit/test/fixtures/{name}`, `/_leptoskit/test/rpc/{op}`, and `/_leptoskit/test/cleanup/{run_id}`, all protected by `lk-platform+jwt` verification and `env_kind` attestation.
5. **Cloud Control Plane, CLI & Console (`leptoskit_cloud`, `leptoskit_cli`, `leptoskit_cloud_app`):**
   - `ApiToken.environment_id` binds `TokenScope::TestData` (non-prod) and `TokenScope::TestCanary` (production) tokens to a single `(project, environment)`. Neither scope grants any regular Cloud RPC permission (`ViewOrganization`, `ViewMembers`, `ViewProjects`, secrets, deploys, etc.).
   - `EnvironmentTestPolicy` stores per-environment policy (`Disabled`, `Enabled`, `Window`, `Canary`) with `window_expires_at`, `allowed_domains`, `max_active_users`, `max_ttl_minutes`, `allow_rpc_bridge`, and `reason`. All environments default to `Disabled`.
   - Control Plane serves Streamable HTTP MCP `2026-07-28` at `/api/{organization}/{project}/{environment}/test-mcp` with `Origin` validation, policy + expiry enforcement, capability intersection (minimum of Cloud and App caps, intersection of allowed domains), and structured audit events on every control and tool call.

## Three-Key Production Defense

Production (`EnvironmentKind::Production`, independent of environment name) requires **three independent keys** to be turned simultaneously:

1. **App opt-in (code & release):** `[cloud.test_mcp.production] allow_canary = true` in `leptoskit.toml` AND explicit `#[mcp::fixture(canary = true)]` on any fixture allowed to run in production. Without app opt-in, production rejects every synthetic write even if Cloud opens a window.
2. **Cloud Owner/Admin fresh-MFA activation:** Only an organisation owner/admin or project admin with a fresh 5-minute sign-in / MFA step-up can open a time-boxed `Window` (up to 4 hours, auto-closing on expiry) or bounded `Canary` mode (hard caps: `<= 25` active synthetic users, `<= 24h` TTL, `allow_rpc_bridge = false` in Canary mode, mandatory `reason`). Always-on `Enabled` and `leptoskit.toml` `test_mcp = true` are rejected on `Production`.
3. **Runtime synthetic-only isolation & kill switch:** Every auth, inbox, fixture, RPC, and cleanup operation enforces membership in `auth.test_accounts`, denies `operator`/`superadmin` roles, blocks real email domains (`*.invalid` / `*.example` only), writes both Cloud and App audit logs, and supports `lk cloud test disable --cleanup` as an immediate kill switch.

## Security Invariants

- No unauthenticated or public `/_leptoskit/test/*` or `/auth/test/*` endpoint exists; all calls require a fresh single-use Cloud `lk-platform+jwt` matching `issuer`, `audience = environment.id`, `operation`, and `env_kind`.
- `TokenScope::TestData` and `TokenScope::TestCanary` tokens cannot call any standard Cloud RPC (`projects`, `variables`, `secrets`, `deploy`, etc.) and cannot cross to another environment (`404 environment_not_found`).
- Standard Cloud API tokens (`admin`, `deploy`, `users`, etc.) cannot reach `/api/{org}/{project}/{env}/test-mcp` (`404`).
- `lk mcp serve` exposes only read-only `cloud_test_status` — it never enables Test MCP or mints test tokens.
- `audit_log` writes remain strictly encapsulated inside `crates/leptoskit_cloud/src/server/audit.rs`.
