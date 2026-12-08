# Deploying a server

This guide covers the **self-hosted** deployment track (`lk infra` + OpenTofu + Kamal) for running leptoskit apps on your own Hetzner, DigitalOcean, or Linux servers. If you want managed hosting directly from `leptoskit.toml` without provisioning VMs yourself, start with [LeptosKit Cloud](41-leptoskit-cloud.md).

<!-- {=deploymentTracks} -->

| Track                         | Best for                                                                               | Primary commands                                                                     | What it manages                                                                                                                                                                          |
| ----------------------------- | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **LeptosKit Cloud** (managed) | Shipping fast with zero infrastructure boilerplate, including from AI agents           | `lk cloud login`, `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs` | Source archiving, OCI builds, rolling releases, scale-to-zero, managed Postgres, secrets vault, custom domains, notifications hub, and usage metering from `[cloud]` in `leptoskit.toml` |
| **Self-hosted** (`lk infra`)  | Running on your own Hetzner, DigitalOcean, or Linux servers with full provider control | `lk infra generate`, `lk infra plan`, `lk infra apply`, `lk deploy`                  | OpenTofu VMs/networks/Cloudflare tunnels, Kamal app + Postgres containers, and encrypted Restic backups (`infra.mode = "graph"` is experimental)                                         |

<!-- {/deploymentTracks} -->

To run the app on a platform you already use, such as Docker Compose, Fly.io, Kubernetes, or a systemd host, [export its deployment files](deploying/export.md) instead.

## Managed deployment

To deploy the website, API, and live connections together, `lk infra` provisions Linux hosts behind a Cloudflare tunnel, a public R2 bucket for signed code-push artifacts, and a separate private backup bucket. Kamal runs the application and Postgres containers. Start with one Hetzner x86 VM; DigitalOcean and multiple application hosts are also supported. This managed preset requires Postgres. The [deployment file exporters](deploying/export.md) still support SQLite.

Web, iOS, Android, macOS, Windows, Linux, terminal, and HarmonyOS (experimental) clients can reach this backend. Managed code-push publication targets iOS and Android; other generated native hosts do not yet install code-push releases. Store signing and host-binary distribution remain separate.

The parts fit together like this:

```text
leptoskit.toml + Rust app + migrations + Dockerfile
         |                    |
         | lk infra           | build and push a unique image tag
         v                    v
    OpenTofu providers     lk deploy -> Kamal
         |                    |
         v                    v
  VM(s), private network,  website + API + live services
  tunnel, DNS, buckets     Postgres on the primary host
         ^                    |
         |                    v
  Cloudflare <- clients   encrypted Restic -> private R2/B2
```

### Configure and provision

Add this to an existing app with `[db] dialect = "postgres"`. Replace the account IDs, SSH key ID, administrator CIDR, bucket names, image repository, and domains:

```toml
[infra]
name = "notes-production"
domain = "app.example.com"
compute = "hetzner"
location = "hel1"
server_type = "cx23"
instances = 1
ssh_key_ids = [123]
ssh_cidrs = ["192.0.2.1/32"]
account_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
zone_id = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
updates_domain = "updates.example.com"
updates_bucket = "notes-releases"
backup_bucket = "notes-backups"
image = "ghcr.io/team/notes"
registry = "ghcr.io"
registry_username = "team"
secrets = []

[infra.backups]
enabled = true
schedule = "daily"
daily = 7
weekly = 4
monthly = 3
max_age_hours = 36
```

Install OpenTofu 1.10 or later (before 2.0), Kamal 2, and SSH on the deployment machine. Supply `HCLOUD_TOKEN` and `CLOUDFLARE_API_TOKEN` through its environment and keep the authorized SSH key in its agent. The Cloudflare zone and provider SSH key must already exist. Verify each new server's SSH host-key fingerprint through a trusted provider console and add its key to `known_hosts` before the first SSH operation. Host-key verification stays enabled. Credentials never belong in TOML.

```sh
lk infra generate
lk infra plan
lk infra apply
lk infra output
```

`lk tofu` aliases `lk infra`. Generation writes inspectable `infra/notes-production/main.tf.json` and reuses the Dockerfile generator. The `.tf` and `.tf.json` formats originated in Terraform and are supported by OpenTofu. OpenTofu runs on your machine or CI runner and calls provider APIs; you do not need to host an OpenTofu server. Its state maps configuration to the resources those APIs created.

Commit the TOML, generated infrastructure configuration, migrations, Dockerfile, and `.terraform.lock.hcl`. Keep state, secret-bearing plans, and runtime files private. Changed generated configuration needs review and `lk infra generate --force`. Apply accepts only the saved plan whose configuration, provider lock, and plan fingerprints still match. Failed or interrupted applies consume that plan: plan again before retrying. Data-bearing primary hosts, networks, and buckets have destroy protection. LeptosKit also inspects the saved plan and blocks their deletion or replacement when a resource block is removed, including during a provider change. Stateless app replicas can still be scaled down.

Local state is the default. For CI or several operators, bootstrap an independent AWS S3 bucket with versioning and scoped access, then add:

```toml
[infra.state]
bucket = "independent-infrastructure-state"
key = "notes/production.tfstate"
region = "eu-west-1"
```

This enables server-side encryption and native state locking using the operator's AWS credentials. The preset does not bootstrap this bucket or enable OpenTofu client-side state encryption. Changing an existing backend requires an explicit OpenTofu state migration; never apply empty state against existing resources. Keep a recovery copy outside the application VM. Release history is shared on the primary host and included in encrypted backups.

### Choose a provider and check cost

For DigitalOcean, set `compute = "digitalocean"`, a location such as `ams3`, a size such as `s-1vcpu-2gb`, existing DigitalOcean SSH key IDs, and `DIGITALOCEAN_TOKEN`. Application replicas share the primary's private network. Provider changes do not migrate existing disks or database contents; plan a backed-up replacement environment explicitly.

To provision the private backup bucket in Backblaze instead of R2, add:

```toml
[infra.b2]
region = "us-west-004"
```

Provisioning uses `B2_APPLICATION_KEY_ID` and `B2_APPLICATION_KEY` for a B2 account in that region. The backup worker gets a separate bucket-scoped S3 key. Signed code-push artifacts stay on R2 behind the updates hostname.

`lk infra offers --min-memory-gb 2` queries the providers whose tokens are present and lists current x86 sizes and locations, grouped by currency and sorted by monthly base price. Hetzner quotes include primary IPv4; DigitalOcean quotes use the size's monthly price. It does not exchange currencies or select a paid replacement automatically. Compare regions, memory, transfer allowances, and your workload before selecting a size. Building images off the production host and leaving cache/relay disabled keeps the small preset lean.

An optional guard fetches current prices again before both plan and apply:

```toml
[infra.budget]
currency = "EUR"
monthly_compute = 10.0
```

This ceiling covers compute plus primary IPv4 for all configured hosts. It excludes tax, domains, backup/object storage, excess traffic, and other services, so it is not a total billing cap. A second host doubles the compute component. Capacity and account quotas can still prevent provisioning.

### Release the app

Build and push the image on a build machine. Before building, configure production auth origins, HTTP/WebSocket origin allowlists, and client API endpoints for the public hostname. Set distinct `POSTGRES_PASSWORD` (cluster administrator) and `DATABASE_PASSWORD` (application database owner), plus `KAMAL_REGISTRY_PASSWORD`, configured auth/mail secrets, and variables named by `infra.secrets` in the deployment environment. The app owns its database without superuser privileges. These password variables initialize a new data directory; changing them does not rotate an existing role's password.

Backups are enabled by default. Before first setup, also supply these independent secrets and preserve the encryption password outside the VM:

- `LEPTOSKIT_BACKUP_PASSWORD`: Restic repository encryption password;
- `LEPTOSKIT_BACKUP_ACCESS_KEY_ID` and `LEPTOSKIT_BACKUP_SECRET_ACCESS_KEY`: S3 credentials scoped to the private backup bucket.

```sh
lk infra build --version release-001 --push
lk deploy --setup --version release-001
# Build and push another unique tag with `lk infra build`:
lk deploy --version release-002
lk infra releases
lk infra status
lk deploy --rollback release-001
```

`--setup` waits for cloud-init, prepares the hosts, starts missing accessories, installs the backup schedule, and takes an initial backup with a restore check. Later releases leave accessories alone. The app must expose `/readyz` and `/healthz`. Kamal waits for readiness, replaces one host at a time, and drains old connections for 30 seconds. Live clients reconnect and resume; an existing WebSocket cannot move between processes.

Use `lk infra build --version <tag> --push` to attach migration metadata to the image. Deployment pulls and checks this metadata against the intended schema before stopping writers or starting the application. A label is a build consistency check, not an attestation of untrusted code; use a trusted build pipeline and protect registry access. Registry login uses existing Docker credentials or the configured registry password in a temporary credential directory.

Each successful release records the actual registry digest and database migration history on the primary server. Rollback/recovery pulls and checks the recorded digest before changing traffic, then boots the checked local image. Ordinary pushes refuse an existing registry tag. CI uses `--reuse-existing` to pull and check an already published artifact on retries. This checks migration metadata; callers must still choose a tag tied to the intended source revision. Protect registry writes and serialize publishers, since a registry without immutable-tag enforcement cannot make concurrent check-and-push atomic. Retain old registry images for rollback. Losing one operator workspace does not lose the shared release history.

Commands that change the running environment share a primary-host reservation, including scheduled backups. Losing a runner leaves its reservation in place. `lk infra status` shows its UUID and last release phase. Confirm that the old runner has stopped and inspect the environment before explicitly using `lk infra unlock --owner <uuid> --yes`. There is no automatic lock expiry.

### Change or roll back the schema

A changed migration history requires `lk deploy --maintenance --version <new-tag>`. This stops app writers, takes a verified backup when backups are enabled, and starts the replacement, which applies embedded migrations at startup. Review both SQL directions first. This conservative path has downtime and can leave the app stopped on failure. Stop external database writers too.

An image-only rollback requires the target's schema to match the actual database. For a schema-changing rollback, keep the newer migration files in the checkout and explicitly run:

```sh
lk deploy --rollback release-001 --rollback-schema --yes
```

This checks the recorded image, stops all app hosts, backs up the database, verifies there are no remaining database clients, and runs the reviewed `down.sql` files newest first. Each migration is transactional. Missing reverses, checksum mismatches, and unresolved data-recovery stubs block reversal. Successful reversals remain committed if a later reverse fails; the app stays stopped for repair. [Database rollback](database/migrations.md#rolling-back-a-migration) explains data-loss limits and how to review generated reverses. A down migration cannot reconstruct deleted user data without a deliberate recovery procedure.

With [services](32-services.md#deploying) that have databases of their own, each release records their migrations too, and both commands cover them: a change to a service's tables also needs `--maintenance`, and `--rollback-schema` also stops the services and runs their `down.sql` files, logged in as each service's role with `LEPTOSKIT_SERVICE_<NAME>_DATABASE_PASSWORD`. Every database is checked before any `down.sql` runs, so a missing password or a service no longer in your `leptoskit.toml` stops the rollback with the app's database unchanged.

On failed deployment, LeptosKit attempts the previous recorded image only if the actual schema still matches it. It does not automatically reverse migrations. After repairing or restoring data, `lk deploy --recover --version <recorded-tag>` starts a compatible recorded image. A mismatch discovered after deployment stops app containers and leaves shared history unchanged.

### Back up, verify, and restore

The primary runs a systemd timer for encrypted Restic backups. Each backup captures a consistent Postgres archive and release history, uploads them, restores the archive into an isolated temporary Postgres container, and compares migration history. Retention runs only after that restore check succeeds. Defaults retain seven daily, four weekly, and three monthly snapshots. Backups older than 36 hours, verification timestamps in the future, or failed verification/retention make status unhealthy. After upgrading, run `lk infra backups install` to replace existing backup units. Installation validates both units with the host’s systemd before initializing the repository or enabling the timer.

```sh
lk infra backups install  # update credentials, schedule, or retention
lk infra backups run
lk infra backups list
lk infra backups verify --snapshot latest
lk infra backups status
lk infra restore --snapshot <snapshot-id> --yes
lk infra releases
lk deploy --recover --version <compatible-recorded-tag>
```

Restore verifies the selected archive, stops app writers on every host, restores into a new database, and verifies its migration history before replacing the active database name. The previous database remains on disk under the name printed in the result. Restore also clears the disposable cache and starts a fresh relay stream so events cannot be replayed from ahead of the restored database. Previous relay files are retained beside the data directory. Incomplete relay/cache recovery blocks application releases until restore is retried successfully. The app stays stopped until explicit recovery. Restore requires free disk and memory for both databases and a temporary verification container. Review and remove retained recovery databases and old relay directories after recovery; they contain private data and consume disk. Losing the backup password makes encrypted archives unreadable.

For a lost primary, preserve the infrastructure state, backup repository, encryption password, registry artifacts, and application secrets. Recover or provision replacement compute without deleting the protected data resources. When the old primary and its deployment runners have stopped, `lk infra apply --offline --yes` can apply a saved recovery plan without contacting that host for a reservation; provider state locking and deletion checks still apply. It does not authorize deleting a protected primary. An unreachable VM that still exists needs provider-side repair or an explicitly planned replacement; this preset does not perform database failover.

On the replacement, keep the same infrastructure name, bucket, and backup repository configuration:

```sh
lk infra prepare
lk infra backups list
lk infra restore --snapshot <chosen-snapshot-id> --yes
lk infra releases
lk deploy --recover --version <compatible-recorded-tag>
lk infra backups run
lk infra status
```

`prepare` starts private services and installs the worker without starting the app or taking an initial backup. This avoids making a fresh empty database the latest backup before recovery. Choose the intended snapshot explicitly, and do not use `deploy --setup` as a replacement for this recovery sequence.

For a manual custom-format archive streamed over SSH, optionally uploaded without Restic encryption, use separate S3 credentials scoped to the backup bucket:

```sh
lk infra backup --out ../notes-backup.dump --upload
```

Existing files are never replaced; upload failure leaves the local archive available. Keep manual archives outside the project build context, and encrypt and protect them separately.

### Multiple hosts, live relay, and cache

Set `infra.instances = 2` or more and enable the existing NATS relay in the app:

```toml
[infra.services]
relay = true
cache = false

[rpc.live]
relay_url_env = "NATS_URL"
```

Build the server with the `rpc-relay` feature and configure its relay as described in [security and scale](16-security-and-scale.md#live-apps-from-one-server-to-many). Supply `NATS_TOKEN`; deployment binds the configured relay URL to the primary's private address. NATS JetStream persists relay data on that host. Cloudflare tunnel connectors run on every app host, and Kamal replaces one host at a time. New hosts need `--setup` to prepare their accessories after infrastructure apply.

`cache = true` adds a private, password-protected Valkey container and binds `VALKEY_URL`. Supply `VALKEY_PASSWORD`. It is a disposable cache bounded to 128 MiB with LRU eviction and no snapshots. App code chooses a Redis-compatible client and its own cache policy; deploying a cache does not automatically cache database queries or replace LeptosKit's live relay. Keep security-sensitive authorization fresh.

Postgres, NATS, and Valkey remain on one primary. Replicating app hosts does not provide database or broker failover. Origin HTTP ports are closed publicly; traffic arrives through the tunnel. Postgres/cache/relay bind the private interface. Ubuntu unattended security updates and bounded Docker logs are bootstrapped. Reboots, accessory image upgrades, capacity planning, and external alert delivery remain operational responsibilities. Cloudflare is an additional edge layer; it does not patch the app or host.

### Deploy on a code push

After provisioning with shared state and generating the Dockerfile, run `lk infra ci`. It writes `.github/workflows/leptoskit-deploy.yml` for pushes to `main` and manual runs. The workflow builds and pushes an amd64 image tagged with the Git commit, then runs deployment and status checks. Schema-changing releases require the manual maintenance option; initial setup has a separate manual option. Infrastructure apply remains an explicit saved-plan operation.

Use a prepared Linux runner labelled `leptoskit`, with Docker, Rust, the matching `lk` version, OpenTofu, Kamal, and an SSH agent with verified host keys and access from an allowed CIDR. Keep the runner isolated for trusted release code. Configure the generated GitHub environment, its approval/access policy, and the scoped secrets named in the workflow. The deployment registry credential must match `infra.registry_username` and be able to read the pushed image. The build job uses GitHub's package token; grant it permission to publish that repository's GHCR package. LeptosKit does not provision a CI runner or store plaintext credentials in the workflow.

For native updates, configure `codepush.server` as the updates hostname, publisher public keys, and signed releases as described in [code push](05-code-push.md). Supply R2 S3 credentials scoped to the updates bucket:

```sh
lk infra publish --platform ios --channel production
lk infra publish --platform android --channel production
```

Upload signed releases from their platform build jobs after deploying a compatible backend. Configure update-host cache rules to respect `Cache-Control`. The public updates bucket contains signed artifacts; backups stay private. Native code-push signatures, anti-downgrade checks, host-binary signing, developer accounts, and store review still apply. Direct `lk codepush publish` also supports B2 and other S3-compatible stores.

## Provision a host for your own service

If your service has its own supervisor or uses SQLite, use `[infra.external]` to provision its host and edge without the managed Postgres/Kamal runtime. For example, this creates one DigitalOcean Linux host and routes a Cloudflare hostname to a service listening on port 4701. Web and native clients can reach that service through its public HTTPS origin; the service controls its own application protocol.

Replace the example hostname, account IDs, SSH key, administrator CIDR and compute budget with your approved settings:

```toml
[infra]
compute = "digitalocean"
name = "service-production"
domain = "service.example.com"
location = "lon1"
server_type = "s-1vcpu-1gb"
ssh_key_ids = [123]
ssh_cidrs = ["192.0.2.1/32"]
account_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
zone_id = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"

[infra.external]
origin_port = 4701

[infra.backups]
enabled = false

[infra.budget]
currency = "USD"
monthly_compute = 6
```

Supply `DIGITALOCEAN_TOKEN` and `CLOUDFLARE_API_TOKEN` through the operator environment, then run:

```sh
lk infra generate
lk infra plan
lk infra apply
lk infra output
```

These commands use the same OpenTofu generator, live-price guard, saved-plan fingerprint and protected primary host as managed deployment. Generation needs no application binary, Dockerfile or `[db]` section. The single host receives SSH hardening, unattended updates, Python, Restic and the native runtime prerequisites. The tunnel routes to `http://127.0.0.1:4701`; install and supervise `cloudflared` on the host using the generated tunnel's token. Keep that token private. It is sensitive in OpenTofu state and is omitted from `lk infra output`.

Install the service with your own build and supervisor, and keep its data outside replaceable releases. This mode does not run Kamal, create code-push storage, provision Postgres, or install the managed backup worker. Configure and verify service-specific backups before relying on the host. An optional `backup_bucket` still provisions a private R2 bucket; `[infra.b2]` can choose B2 instead. Application secrets, caching, live relays and runtime plugins belong to the separately supervised service. `lk infra status` reports the infrastructure reservation owner; check application health through its supervisor and public endpoint.

Use local private OpenTofu state or an independently bootstrapped `[infra.state]` backend. This mode cannot use a hosted worker or its hosted state for bootstrap. Image building, deployment, rollback and database recovery commands remain part of the managed runtime and are rejected for an external service.

## Provision hosts for a deployment graph (experimental)

If your project already declares frontend placement under `[infra.frontends.<name>]`, services and their hosts with `infra.mode = "graph"`, you can review and provision those hosts through the same CLI:

```sh
lk infra generate
lk infra plan
lk infra apply
lk infra output
```

Run these commands from the project directory on macOS or Linux with stable OpenTofu 1.10 or later within major version 1. The declared hosts are Linux hosts. Graph mode does not require a database or an application server. Configure provider credentials and the declared state backend before planning. For Cloudflare HTTPS origins, provide the declared origin certificate requests before planning; certificate key creation and installation remain separate.

Review the saved plan in `infra/<name>` before applying. Generated inputs, the project configuration, provider lock, backend identity, workspace, tool version and saved plan must still match. If a check fails, review the change and plan again. A failed or interrupted apply also requires a fresh plan. Host and network deletion or replacement is refused; migrate to a separately declared environment before retiring an old host. Keep state, plans and their receipts private.

An optional graph compute budget covers every declared host, including a dedicated service host. Prices are fetched before both plan and apply, without implicit currency conversion. The estimate excludes tax, storage, traffic and other services. `infra output` returns only declared public host and domain information; it does not return tunnel tokens or establish that a host is reachable.

This provisions infrastructure. Graph application installation, edge runtime and certificate installation, release activation and rollback are not yet available through this path. To deploy the currently supported application preset, use [managed deployment](#managed-deployment).
