# LeptosKit Cloud, Self-Hosted Infrastructure (`lk infra`) & Verifiable Builds

<!-- {=deploymentTracks} -->

| Track                         | Best for                                                                               | Primary commands                                                                     | What it manages                                                                                                                                                                          |
| ----------------------------- | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **LeptosKit Cloud** (managed) | Shipping fast with zero infrastructure boilerplate, including from AI agents           | `lk cloud login`, `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs` | Source archiving, OCI builds, rolling releases, scale-to-zero, managed Postgres, secrets vault, custom domains, notifications hub, and usage metering from `[cloud]` in `leptoskit.toml` |
| **Self-hosted** (`lk infra`)  | Running on your own Hetzner, DigitalOcean, or Linux servers with full provider control | `lk infra generate`, `lk infra plan`, `lk infra apply`, `lk deploy`                  | OpenTofu VMs/networks/Cloudflare tunnels, Kamal app + Postgres containers, and encrypted Restic backups (`infra.mode = "graph"` is experimental)                                         |

<!-- {/deploymentTracks} -->

## Track 1: LeptosKit Cloud (`lk cloud`)

<!-- {=cloudQuickstart} -->

> [!NOTE] LeptosKit Cloud is an invite-only pilot. `lk cloud login` needs no URL: commands use the hosted control plane at `https://cloud.leptoskit.dev` unless `--url`, `LEPTOSKIT_CLOUD_URL`, or `[cloud].url` (in that order) names a self-hosted one.

```sh
# 1. Create a cloud-ready app (add --web-only to skip mobile/desktop runners)
lk new notes --cloud --auth --web-only
cd notes

# 2. Approve the device code (no URL is needed for the hosted cloud)
lk cloud login

# 3. Create and link the project, then ship the first release
lk cloud launch

# 4. Ship subsequent changes, check readiness, and stream logs
lk deploy
lk cloud status
lk cloud logs --follow
```

<!-- {/cloudQuickstart} -->

### Cloud CLI reference

<!-- {=cloudCommands} -->

| Command                                                         | What it does                                                                                                  |
| --------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| `lk cloud login` / `logout` / `whoami`                          | Authenticate with the control plane (device code) and inspect current identity and organizations              |
| `lk cloud launch`                                               | Create, link, preview cost, and ship the first deployment in one step                                         |
| `lk cloud project ...` / `lk cloud link <slug>`                 | Manage projects or bind `leptoskit.toml` to an existing cloud project                                         |
| `lk deploy` / `lk cloud deploy` / `status` / `logs --follow`    | Ship a release, inspect readiness/URL/metrics, and stream runtime logs                                        |
| `lk cloud deployments` / `rollback` / `cancel`                  | List recent deployments, roll back to an earlier one, or stop one that is still queued or building            |
| `lk cloud env ...`                                              | Manage production and preview environments (`create`, `update`, `wake`, `list`, `delete`)                     |
| `lk cloud preview ...`                                          | Run each pull request's version of the app at its own address (`setup`, `deploy`, `remove`)                   |
| `lk cloud var ...` / `lk cloud secret ...`                      | Manage plaintext environment variables and envelope-encrypted secrets (`set --from-env`, `list`, `unset`)     |
| `lk cloud domain ...`                                           | Bind custom domains (`add`, `verify`, `list`, `remove`) with automated TLS                                    |
| `lk cloud db ...`                                               | Inspect managed Postgres and run on-demand backups or restores (`show`, `backups`, `backup`, `restore`)       |
| `lk cloud notifications` / `lk cloud users ...`                 | Inspect hosted notifications and manage hosted app users                                                      |
| `lk cloud test ...`                                             | Configure per-environment Test & Seeding MCP, mint environment-bound test tokens, and print MCP client config |
| `lk cloud publish` / `lk cloud publications`                    | Build and upload store artifacts on a remote build worker using environment secrets                           |
| `lk cloud billing ...` / `lk cloud usage` / `lk cloud estimate` | Preview plan cost, inspect monthly usage, and manage Stripe or Solana Subscriptions billing                   |
| `lk cloud invite redeem <code>` / `lk cloud waitlist join`      | Redeem an operator invite code or join an invite-only cloud's waitlist                                        |
| `lk cloud token ...` / `lk cloud org ...` / `lk cloud open`     | Create scoped CI tokens, manage organizations, or open the live HTTPS URL in a browser                        |

<!-- {/cloudCommands} -->

Every `lk cloud` command accepts `--json`, `--url`, `--org`, `--project`, and `-e / --environment` (alias `--env`). Operator binaries installed on `PATH` (`leptoskit-cloud-<name>`) dispatch Cargo-style via `lk cloud <name>`.

### Configuration (`[cloud]` in `leptoskit.toml`)

```toml
[cloud]
organization = "acme" # optional; omit to use your personal organization
project = "notes"
region = "eu-central"

[cloud.database]
size = "shared" # "shared" or dedicated "s" | "m" | "l" (disable idle hibernation for dedicated Postgres/SQLite)
backups = "daily" # "daily" or "continuous"

[cloud.storage.buckets.uploads]
public = false
max_size_gb = 10

[cloud.test_mcp]
allowed_domains = ["test.invalid"]
max_active_users = 200
max_ttl_minutes = 4320
rpc_bridge = true

[cloud.test_mcp.production]
allow_canary = false # set true ONLY if this app intentionally exposes `#[mcp::fixture(canary = true)]` checks in production

# Recommended production setup on LeptosKit Cloud (opt-in; enabled = false by default)
[cloud.verify]
enabled = true
mode = "witnessed" # "standard" | "witnessed" | "confidential"
repository = "https://github.com/owner/repo"
require_reproducible = true
egress_allowlist = [
	"203.0.113.0/24",
] # public CIDRs enforced via Kubernetes NetworkPolicy
transparency_log = true

[cloud.environments.staging]
test_mcp = true # non-production environments only; refused on any EnvironmentKind::Production environment
```

- When `[cloud].project` is configured, plain `lk deploy` deploys directly to LeptosKit Cloud.
- **Free desktop auto-updates & CodePush on LeptosKit Cloud:** run `lk updater init --org <org> --project <project> --github-repo <owner/repo> --with-codepush` for one-step setup, then ship releases with `lk updater release --artifact <FILE> --cloud --from-github --publish`. Cloud serves the signed manifest and `307`-redirects downloads straight to your GitHub Releases assets (zero Cloud storage or egress), while keeping staged rollouts (`lk updater rollout`), retention/cleanup (`lk updater retention`), and full Ed25519 + OS signature verification.
- Set secrets only via stdin or `--from-env`: `lk cloud secret set DATABASE_KEY --from-env DATABASE_KEY` (never pass secret values as positional arguments).
- Autonomous billing: `lk cloud billing status` and `lk cloud billing solana prepare|verify|cancel|resume`. Over MCP, Solana tools return unsigned instructions for external signing; on CLI with a `billing`-scoped token you can pass `--keypair <path> --submit`.

### Recommended production setup: Verifiable Cloud deployments (`[cloud.verify]`)

**Not active yet:** LeptosKit Cloud accepts `[cloud.verify]` but a deploy ignores it: no egress allowlist, no witness attestation, nothing served from the edge. Tell people so, and never report these protections as in place from `leptoskit.toml` or from the points `lk verify score` gives for the settings; only a live attestation proves them.

`[cloud.verify]` is **opt-in** (`enabled = false` by default), and is the **expected and recommended setup** when deploying production apps to LeptosKit Cloud:

- **`mode = "witnessed"` (Level 2 — Platform-Witnessed):** the Cloud build worker builds from your public `repository` (with deterministic double-builds when `require_reproducible = true`), signs DSSE in-toto SLSA v1 provenance and a `CloudAttestation`, serves `/.well-known/leptoskit/cloud-attestation.json`, `/.well-known/leptoskit/trust-score.json` (tagged `platform_witnessed`), and RFC 6962 Merkle transparency proofs from the platform edge outside app code, pins pod admission to exact image digests, and replaces open internet egress with public CIDRs in `egress_allowlist`.
- **`mode = "confidential"` (Level 3 — Hardware-Attested):** schedules pods on TEE nodes (`kata-cc-snp` for AMD SEV-SNP, `kata-cc-tdx` for Intel TDX, or `contrast`) behind Traefik TCP TLS pass-through (`IngressRouteTCP`), blocks `pods/exec`/`attach`/`portforward`, and pairs with RA-TLS (`AttestedSessionMachine`) on provisioned TEE clusters.
- **Trust Score impact:** `[cloud.verify]` unlocks up to **+22 points** (witnessed) or **+30 points** (confidential + live RA-TLS) on Pillar 4 of `lk verify score`, versus at most 4 points self-hosted. Pair `[cloud.verify]` with `[verify]`, `[verify.capabilities]`, and `[lint] auditability = "strict"` (see `references/verification-and-auditing.md`), and run `lk verify audit . --fail-on-dubious` and `lk verify score . --min-score 80` before `lk deploy`.

### Per-environment Test & Seeding MCP (`lk cloud test`)

Every environment defaults to **disabled** (`403 test_mcp_disabled`). Environment classification is structural (`EnvironmentKind::Production | Staging | Preview` via `LEPTOSKIT_ENVIRONMENT_KIND` + JWT `env_kind`), never inferred from environment name.

```sh
# Non-production (staging / preview): developers, admins, and owners
lk cloud test enable -e staging
lk cloud test token create uat-agent -e staging --expires-hours 24
lk cloud test mcp-config -e staging

# Production (Owner/Admin + fresh 5-minute sign-in/MFA + mandatory --reason)
lk cloud test enable -e production --window 60m --reason "Verify fix INC-412"
lk cloud test enable -e production --canary --reason "Post-deploy synthetic check"
lk cloud test token create prod-canary -e production --expires-hours 12

# Kill switch (immediately disables endpoint; --cleanup sweeps all active synthetic accounts)
lk cloud test disable -e staging --cleanup
lk cloud test disable -e production --cleanup --reason "Done"
```

- `test_data` (non-prod) and `test_canary` (prod) tokens are bound to one `(project, environment)` and grant **zero** regular Cloud RPC permissions.
- Production requires **three independent locks**: (1) app opt-in (`[cloud.test_mcp.production] allow_canary = true` + `#[mcp::fixture(canary = true)]`), (2) Owner/Admin fresh-MFA `Window` (<= 4h) or `Canary` activation with `--reason`, and (3) runtime `auth.test_accounts` isolation (real customer accounts are always refused with `403 not_synthetic_account`).

### Cloud MCP tools & security rules

<!-- {=mcpCloudTools} -->

| Tool                                  | What it does                                                                           |
| ------------------------------------- | -------------------------------------------------------------------------------------- |
| `cloud_estimate`                      | Estimates monthly cost from `[cloud]` in `leptoskit.toml` without deploying            |
| `cloud_deploy`                        | Archives source and triggers a rolling deployment to LeptosKit Cloud                   |
| `cloud_status`                        | Reads environment state, readiness, live URL, and replica health                       |
| `cloud_logs`                          | Fetches recent runtime logs for an environment                                         |
| `cloud_secrets_list`                  | Lists secret **names** only (never reveals secret values)                              |
| `cloud_test_status`                   | Reads an environment's Test & Seeding MCP policy, limits, and endpoint URL (read-only) |
| `cloud_invite_redeem`                 | Redeems an operator invite code for invite-only clouds                                 |
| `cloud_env_wake`                      | Wakes a hibernated preview or scale-to-zero environment                                |
| `cloud_billing_status`                | Checks current plan, usage metering, and payment status                                |
| `cloud_billing_solana_prepare`        | Builds an unsigned Solana Subscriptions transaction for wallet approval                |
| `cloud_billing_solana_verify`         | Verifies a signed Solana billing transaction on-chain                                  |
| `cloud_billing_solana_cancel_prepare` | Builds an unsigned Solana subscription cancellation transaction                        |
| `cloud_billing_solana_resume_prepare` | Builds an unsigned Solana subscription resume transaction                              |
| `db_check`                            | Validates Rust database schemas and migration drift before deploying                   |

<!-- {/mcpCloudTools} -->

<!-- {=mcpCloudSecurityRules} -->

- **No secret exfiltration:** `cloud_secrets_list` returns key names only; secret values are never exposed over MCP.
- **No private keys:** Solana billing tools return unsigned transactions for an external wallet to sign — private keys never touch the CLI or MCP server.
- **Explicit URLs only:** Cloud tools never follow untrusted redirects or accept arbitrary override URLs outside configured `api_url` / `rpc_url` endpoints.
- **Authenticated HTTP transport:** `lk mcp http` binds to loopback (`127.0.0.1:7331` by default), requires a `0o600` bearer token from `$XDG_CONFIG_HOME/leptoskit/mcp-http.token` (or `~/.config/leptoskit/mcp-http.token`), enforces `application/json`, validates `Host`, and rejects browser `Origin` / `Sec-Fetch-Site` headers.

<!-- {/mcpCloudSecurityRules} -->

### Current LeptosKit Cloud status

<!-- {=cloudLimits} -->

- **Live cluster validation:** end-to-end provisioning on live Hetzner, Cloudflare, S3/R2, and Stripe accounts is gated on operator acceptance runs (live gVisor isolation, sleep/wake traffic, live cluster backups, and Stripe checkout verification); Solana Subscriptions RPC compatibility is exercised against live Solana devnet, while mainnet production collections await operator launch.
- The Solana collector needs an operator-configured conversion between catalogue currency and token mint. It collects the catalogue base and any enabled metered usage within the signed period allowance.
- Shared Postgres supports on-demand backups and restores when the worker has a backup store. Dedicated sizes `s`, `m`, and `l` run in the environment namespace on clusters with CloudNativePG. Keep idle hibernation disabled for workloads with dedicated Postgres or SQLite volumes because hibernation removes that namespace.
- **Object storage & store publishing:** `[cloud.storage.buckets.<name>]` schema validation and static web-asset offloading are in place, while automatic per-bucket provisioning and live macOS App Store worker pools are still in progress.

<!-- {/cloudLimits} -->

## Track 2: Self-hosted LeptosKit Cloud (`lk cloud self-host`)

Run your own LeptosKit Cloud instance (control plane, build workers, notifications hub, and CMS Hub) on Hetzner Cloud or bring-your-own Linux SSH machines so you can deploy all of your projects to your own cloud:

```bash
lk cloud self-host init --preset single-box --name my-cloud --domain cloud.example.com --apps-domain apps.example.com
lk cloud self-host up --config cloud-platform.toml --dry-run
```

- Presets: `single-box` (single Hetzner Cloud box), `growth` (multi-node Hetzner cluster), `existing-ssh` (existing Ubuntu 24.04 x86-64 host with `provider = "existing"`).
- Point any app at your self-hosted control plane by setting `[cloud] url = "https://cloud.example.com"` (or `--url` / `LEPTOSKIT_CLOUD_URL`).

## Track 3: One-off self-hosted infrastructure (`lk infra`)

Use `lk infra` when deploying onto your own Hetzner, DigitalOcean, or Linux servers with OpenTofu + Kamal + encrypted Restic backups (`infra.mode = "graph"` is experimental):

```bash
lk infra init --provider hetzner --domain app.example.com --plugins cms,apm,cache   # generates validated [infra] + optional [cms] without storing secrets
lk infra up --dry-run                                                              # prints ordered generate -> plan -> apply -> deploy workflow (preserves saved-plan checks)
lk infra generate                                                                  # generate OpenTofu (.tofu) & Kamal configs from leptoskit.toml
lk infra plan                                                                      # review infrastructure changes before applying
lk infra apply                                                                     # provision VMs, network, tunnels, and volumes
lk deploy                                                                          # build & roll out container via Kamal
lk infra backup                                                                    # trigger encrypted Restic backup
lk infra plugins                                                                   # inspect versioned built-in infra capability catalog
```

### Rules for working with `lk infra`

- Keep custom Terraform/OpenTofu resources in sibling `.tofu` files next to generated ones; never overwrite edited generated files silently. Always run `lk infra plan` before `lk infra apply`, and preserve remote-state locks and protected data resources.
- `lk infra generate` and `lk generate deploy` build container images from the workspace context—replace external `--sdk-path` dependencies with published crates before generating container builds.
- **Always generate `[infra]` via `lk infra init`:** never hand-write partial `[infra]` tables or invent `[infra] provider = ...`, `[infra.plugins.cms]`, or `[infra.plugins.cache]` (every table uses `deny_unknown_fields`). `lk infra init --provider hetzner --domain app.example.com --plugins cms,apm,cache` writes the validated `[infra]` (`compute = "hetzner"`), `[infra.services]` (`cache = true`), `[infra.plugins.apm]` (`version = 1`, `environment = "production"`, NOT `enabled = true`), and top-level `[cms]` blocks automatically.
- **Embedded APM (`[infra.plugins.apm]`):** Uses `version = 1` and `environment = "production"` (NOT `enabled = true`). Enable `apm` + `server` features, install the browser module only after consent using allowlisted route templates, and inspect live JSON metrics with `lk infra apm`. Never put raw URLs, SQL, request bodies, exception text, or user IDs into metric labels; keep the APM read key strictly server-side.

## Standalone deployment files (`lk generate deploy`)

Generate editable Dockerfiles and manifests for Fly, Docker Compose, or Kubernetes (`--split-roles` separates web, live, worker, and capture Deployments on Postgres):

```bash
lk generate deploy --target fly
lk generate deploy --target compose
lk generate deploy --target kubernetes --split-roles
```

## Full-stack verification (`lk verify`)

Scaffold `[verify]` with `lk verify init`, audit source safety with `lk verify audit . --fail-on-dubious`, reproduce backend/website or native Wasm guest builds hermetically (`lk verify build`, `lk verify reproduce`, `lk verify guest-build`), and verify live deployments end-to-end with `lk verify live <origin>`. On LeptosKit Cloud, enable `[cloud.verify]` for platform-witnessed SLSA v1 attestations and edge-owned transparency proofs; see [verification-and-auditing.md](verification-and-auditing.md) for exact flags, Axum routes, and MCP tools.

## Dynamic content, blogs & CMS (`[cms]`)

When a Cloud or self-hosted deployment needs editable pages/sections (Privacy Policy, Terms, About Us, banners, swappable images), composable drag-and-drop zones (`#[derive(cms::Block)]`), or an attached/standalone blog (`lk cloud launch --template blog --domain blog.example.com`, `lk cloud eject blog`, or `[cms.sites.blog]`):

- Configure `[cms]` in `leptoskit.toml` (`mode = "auto"` works across Managed Cloud, Self-Hosted Cloud, `lk infra`, and `lk dev`) and use typed `#[derive(cms::Slots)]` enums (never raw magic strings).
- Mint least-privilege CMS tokens with snake_case scopes: `lk cloud token create content-bot --scope cms_draft` (supported CMS scopes: `cms_read`, `cms_draft`, `cms_publish`; isolated from `deploy`, `secrets`, `publish`, and `billing`).
- Hosted Cloud CMS exposes Streamable HTTP MCP `2026-07-28` at `POST /api/{org}/{project}/{env}/cms-mcp` and pauses writes (`402 Payment Required`) on spend-cap exhaustion while keeping public reads and `/export` live.
- See [cms-and-content.md](cms-and-content.md) (`lk skill show cms-and-content`) for complete `[cms]` schemas, Rust patterns, all 21 `lk cms` subcommands, all 12 local MCP tools, and the four pre-deploy `lk lint` CMS checks.
