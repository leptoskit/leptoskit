# LeptosKit Cloud

Most full-stack Rust apps slow down at the same place: you already have a working web server, database migrations, and client builds, and now you have to write Dockerfiles, wire Postgres roles, configure TLS certificates, manage secrets, and set up zero-downtime rollouts before anyone can open a URL.

**LeptosKit Cloud** ships your app straight from the `leptoskit.toml` you already have. One command creates and links the project, previews the monthly cost, uploads a deterministic source archive, builds an OCI image, provisions managed Postgres when `[db]` is configured, and serves the app over HTTPS with optional scale-to-zero.

## Choosing a deployment track

leptoskit keeps deployment simple with two primary tracks:

<!-- {=deploymentTracks} -->

| Track                         | Best for                                                                               | Primary commands                                                                     | What it manages                                                                                                                                                       |
| ----------------------------- | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **LeptosKit Cloud** (managed) | Shipping fast with zero infrastructure boilerplate, including from AI agents           | `lk cloud login`, `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs` | Source archiving, OCI builds, rolling releases, scale-to-zero, managed Postgres, secrets vault, custom domains, and usage metering from `[cloud]` in `leptoskit.toml` |
| **Self-hosted** (`lk infra`)  | Running on your own Hetzner, DigitalOcean, or Linux servers with full provider control | `lk infra generate`, `lk infra plan`, `lk infra apply`, `lk deploy`                  | OpenTofu VMs/networks/Cloudflare tunnels, Kamal app + Postgres containers, and encrypted Restic backups (`infra.mode = "graph"` is experimental)                      |

`lk console` is the legacy operator-enrolled deployment dashboard and agent API; new projects should pick either **LeptosKit Cloud** (`lk cloud`) or **Self-hosted** (`lk infra`).

<!-- {/deploymentTracks} -->

If you want to run everything on your own Hetzner or DigitalOcean VMs with OpenTofu and Kamal, follow [Deploying a server](24-deploying.md). For the legacy operator-enrolled console, see [Hosted deployment accounts](29-hosted-deployments.md).

## Quickstart

The cloud CLI and server software can be installed and run on your own infrastructure. The managed service is currently unavailable at the default origin `https://cloud.leptoskit.dev`. To deploy, use a running control plane with a registered cluster and build and cluster workers. Replace `https://cloud.example.com` below with the origin your operator gives you.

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

`lk new notes --cloud --auth --web-only` skips the mobile and desktop runners and configures shared Postgres under `[cloud.database]`. Choose a cluster with shared Postgres configured.

When `[cloud].project` is set in `leptoskit.toml`, plain `lk deploy` automatically ships to LeptosKit Cloud—no separate deploy flag is needed.

The CLI checks `--url`, `LEPTOSKIT_CLOUD_URL`, and `[cloud].url` in that order before falling back to the default. Use an HTTPS origin or an HTTP origin on loopback, with no path, query, fragment, or credentials.

### Check a local control plane

Use the address printed by a development control plane. After you approve the device code, the CLI reports `signed_in`.

```sh
LEPTOSKIT_CLOUD_URL=http://127.0.0.1:8080 lk cloud login --no-browser --json
```

```json
{
	"signed_in": true
}
```

Put the same address in the project's `[cloud]` table to use it for subsequent commands. Add the `[cloud]` header if the scaffold contains only `[cloud.database]`.

```toml
[cloud]
url = "http://127.0.0.1:8080"
```

`lk cloud launch --detach` returns after the control plane queues the build. Launch needs a registered cluster in the project's region. The build and rollout need workers.

## Day-to-day commands

Every `lk cloud` subcommand accepts `--json`, `--org <slug>`, `--project <slug>`, and `-e / --environment <name>` (defaulting to `production`).

| Command                                                                                                       | What it does                                                                                                                                                                        |
| ------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `lk cloud login [--no-browser] [--fresh]`                                                                     | Signs in via OAuth device flow; stores credentials in your user config directory (`0600`). `--fresh` confirms it's you in the browser first, for changes that need a recent sign-in |
| `lk cloud invite redeem <code>`                                                                               | Redeems an invite code on an invite-only cloud and creates your personal organization                                                                                               |
| `lk cloud waitlist join`                                                                                      | Joins an invite-only cloud's waitlist when you have no invite code; you get a mail when you're let in                                                                               |
| `lk cloud launch [--name ...] [--region ...] [-y] [--detach]`                                                 | Creates and links a cloud project if needed, previews cost, and ships the first deployment                                                                                          |
| `lk cloud link [--force]`                                                                                     | Links the app's `leptoskit.toml` to an existing cloud project (with `--org` and `--project`), so `lk cloud deploy` in that folder ships there |
| `lk cloud project list \| create <name> \| show \| delete <slug> --confirm <slug>`                            | Lists, creates, shows and deletes projects; deleting removes its environments, their databases, files and addresses |
| `lk cloud deploy [--detach]` (or `lk deploy`)                                                                 | Packs the project (honouring `.gitignore` and `.leptoskitignore`), uploads once, builds, and rolls out                                                                              |
| `lk cloud estimate`                                                                                           | Shows the resolved release plan and estimated monthly cost without deploying                                                                                                        |
| `lk cloud status`                                                                                             | Prints the environment's live HTTPS hostname and per-process readiness                                                                                                              |
| `lk cloud logs [--follow] [--process <name>] [--since-minutes <n>]`                                           | Reads or streams recent runtime logs                                                                                                                                                |
| `lk cloud open [--print]`                                                                                     | Opens the environment's live HTTPS URL in your browser                                                                                                                              |
| `lk cloud var list \| set <NAME> <VALUE> \| unset <NAME>`                                                     | Manages non-secret environment variables                                                                                                                                            |
| `lk cloud secret list \| set <NAME> [--from-env <VAR>] \| unset <NAME>`                                       | Stores envelope-encrypted secrets (reads from stdin or `--from-env`, never command-line arguments)                                                                                  |
| `lk cloud domain list \| add <host> \| verify <host> \| remove <host> --confirm <host>`                       | Attaches and verifies custom HTTPS domains                                                                                                                                          |
| `lk cloud env list \| create <name> \| update <name> \| wake [name] \| delete <name> --confirm <name>`        | Creates staging/preview environments, wakes hibernated environments, and adjusts live size, instances, or sleep                                                                      |
| `lk cloud deployments` / `lk cloud rollback <number>`                                                         | Lists release history and rolls back to an earlier live image                                                                                                                       |
| `lk cloud cancel <number>`                                                                                    | Stops a deployment that is still queued or building, before it changes what the environment runs                                                                                    |
| `lk cloud db show \| backups \| backup \| restore <id> --confirm <project>/<env>`                             | Inspects the managed Postgres instance, takes backups, and restores saved snapshots                                                                                                 |
| `lk cloud notifications`                                                                                      | Shows whether the shared notifications service serves the environment, and its push providers                                                                                       |
| `lk cloud billing status`                                                                                     | Shows the organization's plan, billing provider (Stripe or Solana), renewal status, and available Solana plans                                                                      |
| `lk cloud billing solana prepare \| verify \| cancel \| resume`                                               | Prepares, signs/submits (`--keypair --submit`), verifies, cancels, or resumes on-chain Solana Subscriptions                                                                         |
| `lk cloud token list \| create <name> --scope ... \| revoke <id> --confirm <id>`                              | Creates scoped CI and agent API tokens (`LEPTOSKIT_CLOUD_TOKEN`)                                                                                                                    |
| `lk cloud users summary \| list [search] \| show <user> \| disable <user> --reason ... \| impersonate <user>` | Finds and helps an environment's app's users, and its organisations with `lk cloud users orgs` ([below](#your-apps-users))                                                          |
| `lk cloud usage [--period YYYY-MM]`                                                                           | Shows monthly compute, build, database, and transfer usage                                                                                                                          |
| `lk cloud publish <store>... [--submit] [--detach]`                                                           | Queues store publication on a configured build worker                                                                                                                               |

An API token needs the `publish` scope to call `lk cloud publish`; the `deploy` scope alone doesn't publish to a store. The command uploads the source archive first, so the token needs `deploy` as well, as in `lk cloud token create ci --scope deploy --scope publish`.

Like `cargo`, `lk cloud` also dispatches external subcommands: any executable named `leptoskit-cloud-<name>` installed beside `lk` or on `PATH` can be run as `lk cloud <name> [ARGS]...` (for example `lk cloud platform up ...`, `lk cloud worker run ...`, or `lk cloud control serve ...` for self-hosted cloud operators).

<Callout kind="note" title="Secrets stay out of shell history">

`lk cloud secret set` never takes a secret value as a positional argument. Pipe the value over standard input (`printf '%s' "$VALUE" | lk cloud secret set STRIPE_KEY`) or pass `--from-env STRIPE_KEY`. Secret values are never printed back in JSON or logs. Secret values of eight bytes or more are hidden from runtime logs when a process prints one. A value you replace or remove after a process has started is not hidden in that process's logs until it runs the new release.

</Callout>

## Notifications

An app that declares [the notifications service](notifications/readme.md) gets it hosted, with no process of its own to pay for or keep awake:

```toml
[services.notifications]
crate = "leptoskit_notifications"
version = "0.3"
trust = "first-party"
```

`lk cloud deploy` sees the registry crate `leptoskit_notifications` and builds no process for it. The environment becomes a tenant of its cluster's shared notifications service instead, which runs the same code with a database of the environment's own. Your app's code doesn't change: the same operations answer at `/_leptoskit/services/notifications/` on the environment's hostname and its verified domains, and the server's own calls reach the service the way they do under `lk dev`. Scheduled sends, retries and pruning keep running while a sleeping app is asleep.

Push credentials are environment secrets, under the names the service reads (the [push setup](notifications/push-setup.md) page says what each holds). The private keys can only be secrets:

```sh
lk cloud secret set LEPTOSKIT_NOTIFICATIONS_APNS_KEY_P8 < AuthKey_ABC123.p8
lk cloud var set LEPTOSKIT_NOTIFICATIONS_APNS_KEY_ID ABC123
lk cloud var set LEPTOSKIT_NOTIFICATIONS_APNS_TEAM_ID DEF456
lk cloud var set LEPTOSKIT_NOTIFICATIONS_APNS_TOPIC com.example.notes
lk cloud secret set LEPTOSKIT_NOTIFICATIONS_FCM_SERVICE_ACCOUNT < service-account.json
```

These settings go only to the notifications service, never to your app's processes, and a change needs no deployment: the service picks it up within a minute. The `secrets` list in `[services.notifications]` isn't needed in the cloud. `LEPTOSKIT_NOTIFICATIONS_WEB_PUSH_EXTRA_HOSTS` can't be set there, because the shared service decides which push hosts it sends to.

`lk cloud notifications` says how it is going:

```text
Notifications: serving
Push providers: apns, fcm
Pushes this month (whole project): 1834
Database: ntf_0a1b2c3d4e5f60718293a4b5c6d7e8f9
```

A provider that is only half set up, such as an APNs key without its team ID, shows as `failed` with the service's own message, and the service serves nothing for the environment until it is fixed, inbox included. Its database isn't backed up on a schedule yet.

Each push a provider accepts counts toward the `notification_pushes` line of `lk cloud usage`, over all of an organisation's projects. Every plan includes a monthly allowance of them, and a paid plan pays per 1,000 beyond it. On Hobby, pushes stop for the rest of the month once the allowance is used: `lk cloud notifications` says `Pushes are paused`, each push that would have gone out is kept as skipped with the reason `paused`, and everything else, the inbox and its live updates included, keeps working. Pushes start again on the first of the next month (UTC), or within a couple of minutes of the organisation moving to a paid plan. The few a service sends in the couple of minutes before it stops are free, up to the allowance again.

## Your app's users

An app with `[auth]` keeps its users in its own database, and the cloud reaches them through the app's own sign-in, so its rules and hooks still apply. Each environment's **Users** and **Organisations** pages in the console list them, and so does the CLI:

```sh
lk cloud users summary                     # how many, and how they sign in
lk cloud users list ana                    # search by address or ID, newest first
lk cloud users show ana@acme.com           # addresses, sign-in methods, devices, activity
lk cloud users disable ana@acme.com --reason "spam" --until 2027-01-31
lk cloud users impersonate ana@acme.com -e staging
```

`lk cloud users orgs` does the same for the app's organisations: `list` and `show` them (members, invitations, domains, single sign-on and its last test, directory sync, how members must sign in), `set-role` and `remove-member`, `setup-link` to send an organisation's IT admin a link that sets up its domains, single sign-on and directory sync, `revoke-setup-link`, and `delete`:

```sh
lk cloud users orgs show acme
lk cloud users orgs set-role acme bo@acme.com --role admin
lk cloud users orgs setup-link acme --email it@acme.com
```

A user is named by their ID or their address, an organisation by its ID or its slug, and `-e` picks the environment, production by default. Owners, admins and developers see users and organisations; developers change them only outside production; deleting a user or an organisation, or signing in as a user in production, is for owners and admins. Signing in as someone in production needs `--reason`, which the app's activity and the cloud's audit log keep.

A change needs a sign-in from the last five minutes. In a terminal, the command asks your browser to confirm it's you, as `lk cloud login --fresh` does, and goes on. In a script it stops with `reauthenticate`: run `lk cloud login --fresh` first.

An API token with the `users` scope reads them, so a script or an agent can look someone up: `summary`, `list`, `show` and `activity`, and `orgs list` and `orgs show`. Changing them stays a person's, because a token never signs in. Make one with `lk cloud token create support --scope users`.

The live release needs `leptoskit`'s `auth-platform` feature for the cloud to reach its users. Without it, the commands say so.

## Configuring `[cloud]` in `leptoskit.toml`

Add a `[cloud]` table when you want version-controlled control over region, sizing, autoscaling, scale-to-zero, managed Postgres, or object storage buckets:

```toml
[cloud]
project = "notes"
# organization = "acme" # omit to use your personal organisation
region = "eu-central"

[cloud.database]
size = "shared" # shared Postgres; larger sizes ("s", "m", "l") are dedicated
backups = "daily" # "off" or "daily"

[cloud.storage.buckets.uploads]
public = false
max_size_gb = 20

[cloud.environments.production]
size = "s" # "xs", "s", "m", "l", or "xl"
min = 1 # minimum instances (0 with sleep = "when-idle")
max = 3 # horizontal autoscaling ceiling (up to 20)
sleep = "never" # "never" or "when-idle"

[cloud.environments.production.services.worker]
size = "xs"
min = 1
max = 2
sleep = "never"

[cloud.environments.staging]
size = "xs"
min = 0
max = 1
sleep = "when-idle"
```

Every key in `[cloud]` is optional. Without `[cloud.environments.production]`, new apps start with a single `xs` process. See [Configuration](03-configuration.md#cloud) for the full schema reference.

## Invite-only clouds

When an operator launches a private beta or organization-only cloud, new accounts can sign in but cannot create organizations or deploy until they are admitted.

Redeem an operator-issued invite code after signing in:

```sh
lk cloud login
lk cloud invite redeem lki_01234567_89abcdef0123456789abcdef01234567
```

Redeeming admits your account and creates your personal organization immediately. You can also enter the code in the web console at `/invitations`. If an organization owner invites you with `lk cloud org invite`, accepting that invitation admits your account automatically without a separate cloud invite code.

No code yet? Join the waitlist with the email address you verified when you signed in:

```sh
lk cloud waitlist join
```

The operator lets people in oldest first. When they let you in, your personal organization is made, sometimes on a paid plan for a while, and you get a mail at that address; `lk cloud whoami` says whether you're still waiting. Joining again keeps your place.

Some invites come with a plan for a while, such as a month of `pro`, and some clouds start every new personal organization on a trial. `lk cloud billing status` shows the plan you are on, whether it was granted or is a trial, and when it ends; when it ends, your organization moves to the plan your subscription pays for, or back to `hobby`, and keeps its projects and data. While nothing pays for the plan, usage beyond what it includes stops instead of being charged: deploys are refused, running environments sleep, and hosted pushes pause until next month or until you subscribe. On a plan that includes no pushes, they stay paused from the start of each month.

Four rules decide what a granted plan does to your bill:

- **A plan is granted only to an organization that isn't paying.** If your organization has a subscription, an operator can't grant it a plan, and an invite's plan isn't applied to it. For example, if you pay for `pro`, a granted `staff` plan has to wait until your subscription has ended. The other way round works: on a granted plan, you can subscribe.
- **A subscription is charged for the plan you chose.** If you are granted `team` until the 30th and subscribe to `pro` on the 10th, you are on `team` until the 30th, you pay `pro`'s price from the 10th, and you are on `pro` after the 30th.
- **No usage beyond a plan's allowance is charged for a month in which you held a granted plan or a trial.** Months are calendar months in UTC, and a month counts if the grant lasted any moment of it. For example, with a grant from 20 November to 5 January, nothing beyond your allowance is charged for November, December or January, even if you subscribe in that time; February's usage is charged as usual.
- **A grant that has ended decides nothing,** from the moment it ends. If your grant of `pro` ends at 09:00, a deploy at 09:02 is checked against the plan you move to, even if the cloud hasn't yet recorded that the grant ended.

Invite admission governs the cloud account itself and applies across every client platform (web, iOS, Android, macOS, Windows, Linux, the terminal, HarmonyOS, and Wear OS / watchOS) that signs in against your cloud.

## Billing: Stripe and Solana Subscriptions

Apps outgrow free hobby tiers quickly—and autonomous AI agents often need to provision or scale environments without borrowing a human's credit card or browser session. LeptosKit Cloud supports flat monthly plans with hard **spend caps** over two payment rails: **Stripe** (cards and invoices) and **Solana Subscriptions** (non-custodial on-chain recurring SPL Token / USDC delegation).

Inspect your organization's current plan, active billing provider, renewal status, and available Solana plans at any time:

```sh
lk cloud billing status
```

To subscribe or manage billing through **Stripe**, open your organization's **Billing** settings page in the web console to start checkout, open the billing portal, or raise or lower your monthly spend cap.

To subscribe through **Solana Subscriptions** in a browser, connect any Wallet Standard wallet (such as Phantom, Solflare, or Backpack) on the web console **Billing** page for 1-click transaction approval. From the CLI—or from an autonomous agent holding an organization-wide `billing`-scoped API token (`lk cloud token create agent --scope billing --scope deploy`)—prepare, sign, and verify directly:

```sh
# Autonomous CLI / agent wallet: prepare, sign locally, broadcast, and verify in one step
lk cloud billing solana prepare --plan pro --keypair ~/.config/solana/agent.json --submit

# External signer or hardware wallet: prepare unsigned instructions, sign elsewhere, then verify
lk cloud billing solana prepare --plan pro --wallet <PUBKEY> --json
lk cloud billing solana verify --plan pro --wallet <PUBKEY> --tx <SIGNATURE>

# Stop renewing at period end, or resume renewal before period end
lk cloud billing solana cancel --keypair ~/.config/solana/agent.json --submit
lk cloud billing solana resume --keypair ~/.config/solana/agent.json --submit
```

Spend caps protect your budget on both rails: once metered usage beyond your plan's included allowance reaches the cap, new deploys are refused and running environments scale to zero without deleting databases or custom domains until you raise the cap or the next calendar month begins. Billing applies at the organization level for apps targeting web, iOS, Android, macOS, Windows, Linux, the terminal, HarmonyOS (experimental), and Wear OS / watchOS (experimental).

## Managed Postgres tiers, backups, and hibernation

Early projects want near-zero idle cost, while production apps need isolated Postgres resources, reliable snapshots, and predictable recovery when an idle environment is paused.

Choose the Postgres tier in `leptoskit.toml`. This example uses the shared server for on-demand backups.

```toml
[cloud.database]
size = "shared" # Dedicated tiers are "s", "m", and "l".
```

Take on-demand snapshots, restore an earlier backup, or wake an idle-hibernated environment from the CLI:

```sh
lk cloud db backup
lk cloud db backups
lk cloud db restore <backup-id> --confirm notes/production

lk cloud env wake
lk cloud env wake staging
```

- **Shared (`shared`) vs. dedicated (`s`, `m`, `l`) Postgres:** `size = "shared"` creates an isolated database and credentials on the cluster's shared Postgres server with connection pooling and disk quota guardrails. Larger sizes (`s`, `m`, `l`) provision a dedicated CloudNativePG cluster and PgBouncer pooler inside the environment's namespace on clusters that advertise dedicated database support.
- For shared Postgres, `lk cloud db backup` streams a custom-format dump to the worker’s configured local directory or S3-compatible bucket. Restore checks its ownership and checksum, saves the current database, then swaps in the restored copy. Request backups explicitly. The `daily` setting does not schedule a job.
- With `sleep = "when-idle"` and `min = 0`, application instances can scale to zero. If the operator enables idle hibernation, the cluster removes an idle environment’s namespace. An external shared Postgres database survives. Keep idle hibernation disabled for applications with in-namespace CloudNativePG databases or SQLite volumes. Run `lk cloud env wake [name]` to queue a resume release.

Database hosting and hibernation live on the server side and apply equally to web, iOS, Android, macOS, Windows, Linux, the terminal, HarmonyOS (experimental), and Wear OS / watchOS (experimental) clients talking to that environment.

## Deploying from AI agents with `lk mcp`

`lk mcp` exposes read-safe, deploy-ready, and self-funding cloud tools alongside the local DevTools and device controls so coding agents can verify schema health, redeem invites, inspect or prepare billing, wake hibernated environments, ship releases, and diagnose runtime logs without shell scraping:

- `db_check` — checks migrations and database configuration before shipping.
- `cloud_estimate` — previews the resolved release plan and monthly cost estimate.
- `cloud_deploy` — runs the same pack, upload, build, and rollout pipeline as `lk deploy`.
- `cloud_status` — reads live hostname and process readiness.
- `cloud_logs` — fetches recent runtime logs (filterable by process, time window, and substring).
- `cloud_secrets_list` — lists configured secret names and version metadata only (never values).
- `cloud_invite_redeem` — redeems an operator-issued invite code for a signed-in person on an invite-only cloud.
- `cloud_env_wake` — wakes an idle-hibernated environment while preserving its database, secrets, and domains.
- `cloud_billing_status` — inspects the organization's plan, billing provider (Stripe or Solana), renewal status, and Solana subscription details.
- `cloud_billing_solana_prepare` — prepares unsigned on-chain Solana Subscriptions instructions for a plan and wallet public key.
- `cloud_billing_solana_verify` — verifies a signed and submitted Solana subscription delegation on-chain and activates or syncs the organization's plan.
- `cloud_billing_solana_cancel_prepare` — prepares an unsigned Solana `CancelSubscription` transaction to stop renewing at period end.
- `cloud_billing_solana_resume_prepare` — prepares an unsigned Solana `ResumeSubscription` transaction to resume renewal before period end.

<Callout kind="note" title="Agent security boundaries over MCP">

Cloud MCP tools never accept a `url` or `rpc_url` argument—the target cloud comes only from `LEPTOSKIT_CLOUD_URL` or `[cloud].url`—never return secret values, and never accept private keys or keypair file paths. For Solana billing over MCP, agents call `cloud_billing_solana_prepare` (or cancel/resume prepare), sign the returned instructions in an external signer or wallet, broadcast, and confirm with `cloud_billing_solana_verify`.

</Callout>

## Platform support

LeptosKit Cloud hosts your Rust server, web bundle, database, and backend APIs; every leptoskit client platform connects to that live HTTPS endpoint:

| Platform                             | How it works with LeptosKit Cloud                                                                                                            |
| ------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------- |
| **Web**                              | Served directly over HTTPS (SSR, CSR, or islands) from the deployed server and precompressed static assets.                                  |
| **iOS**                              | Connects to the deployed HTTPS RPC/auth endpoints; store builds can be queued via `lk cloud publish` when a macOS worker pool is configured. |
| **Android**                          | Connects to the deployed HTTPS RPC/auth endpoints; store builds can be queued via `lk cloud publish` on a configured publish worker.         |
| **macOS**                            | Connects to the deployed HTTPS RPC/auth endpoints.                                                                                           |
| **Windows**                          | Connects to the deployed HTTPS RPC/auth endpoints.                                                                                           |
| **Linux**                            | Connects to the deployed HTTPS RPC/auth endpoints.                                                                                           |
| **The terminal**                     | Connects to the deployed HTTPS RPC/auth endpoints.                                                                                           |
| **HarmonyOS (experimental)**         | Connects to the deployed HTTPS RPC/auth endpoints; no HarmonyOS cloud build pool exists yet.                                                 |
| **Wear OS / watchOS (experimental)** | Watch surfaces run locally and can call deployed HTTPS endpoints where the host allows networking; no watch cloud build pool exists yet.     |

## Where things stand

<!-- {=cloudLimits} -->

- **Live cluster validation:** end-to-end provisioning on live Hetzner, Cloudflare, S3/R2, and Stripe accounts is still gated on operator acceptance runs (live gVisor isolation, sleep/wake traffic, live cluster backups, and Stripe checkout verification); Solana Subscriptions RPC compatibility has been exercised against live Solana devnet, while mainnet production collections await operator launch.
- The Solana collector needs an operator-configured conversion between catalogue currency and token mint. It collects the catalogue base and any enabled metered usage within the signed period allowance.
- Shared Postgres supports on-demand backups and restores when the worker has a backup store. Dedicated sizes `s`, `m`, and `l` run in the environment namespace on clusters with CloudNativePG. Keep idle hibernation disabled for workloads with dedicated Postgres or SQLite volumes because hibernation removes that namespace.
- **Object storage & store publishing:** `[cloud.storage.buckets.<name>]` schema validation and static web-asset offloading are in place, while automatic per-bucket provisioning and live macOS App Store worker pools are still in progress.

<!-- {/cloudLimits} -->
