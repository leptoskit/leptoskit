# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Let apps on LeptosKit Cloud check their Postgres server

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1753](https://github.com/leptoskit/leptoskit/pull/1753)

An app that uses `leptoskit_db` now connects to the managed Postgres of a LeptosKit Cloud cluster. It checks the server's certificate, which CloudNativePG signs with an authority of the cluster's own. Nothing told the app of that authority, so it stopped at startup with `InvalidCertificate(UnknownIssuer)`.

For a process with `DATABASE_URL`, `PGSSLROOTCERT` names the authority's certificate file. The default is `/etc/leptoskit/postgres-ca/ca.crt`. If an app already mounts a volume there or above it, the worker uses a free directory instead. `leptoskit_db` and libpq read it by themselves. A process that sets `PGSSLROOTCERT` itself keeps its own.

CloudNativePG renews the authority about a week before its 90 days are over. For a dedicated database, running apps get the new file by themselves. For the shared one, operators bring it in: `leptoskit-cloud-platform update` copies it to the cluster's worker, which gives it to running apps without a deployment. A cluster that isn't updated in that week needs `Secret/cluster-worker-postgres-ca` copied from `Secret/shared-ca` again. Otherwise clients that check the authority's own dates, such as libpq, refuse to connect once the old one ends.

The certificate of a server behind a pooler is now good for the pooler's name too. Operators apply the platform's addons once to add it. CloudNativePG issues the new certificate without a restart.

#### Check the cluster worker's permissions during an update

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1944](https://github.com/leptoskit/leptoskit/pull/1944)

A platform update now asks the cluster whether the cluster worker may do everything its role says, after it applies the role and before it changes the charts, the database or anything that runs. If a permission is missing, the update stops and names it, instead of leaving the first deployment to find out:

```text
the cluster doesn't let the worker get `deployments` in `apps`, which its role allows; the worker was left as it was
```

An update that only checks says which permissions the release would add.

#### Add confidential-computing RA-TLS session verification and confidential Kubernetes runtime support:

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1802](https://github.com/leptoskit/leptoskit/pull/1802)

- `leptoskit_codepush::verify::attestation`: `wasm32`-compatible `TeeKind` (AMD SEV-SNP, Intel TDX, AWS Nitro, Contrast), `HardwareMeasurement`, `AttestationPolicy`, `AttestationEvidence`, `TlsChannelBinding`, `expected_ratls_report_data`, and explicit fail-closed `AttestedSessionMachine` requiring pinned hardware root verification with zero mock/self-reported approvals.
- `leptoskit_cloud_runtime`: `ConfidentialTee`, `RuntimeProfile`, `Policy::confidential` (enforcing exact TEE `runtimeClassName` match and forbidding gateway-terminating HTTP wake interceptors), Traefik `IngressRouteTCP` TLS pass-through (`tls.passthrough: true`, `HostSNI`, port 443, TCP health probes), `confidential_runtime_class`, and fail-closed `confidential_exec_block_admission_policy` blocking `pods/exec`, `pods/attach`, `pods/portforward`, and `pods/ephemeralcontainers`.
- `leptoskit_cloud_platform`: `confidential_platform_addons` combining the TEE `RuntimeClass` and exec-blocking `ValidatingAdmissionPolicy` for confidential tenant namespaces.
- Updated `docs/agents/verification-plan.md` and `docs/src/guide/30-verifying-releases.md`.

### Fixes

#### Remove the network rule the control plane's own replaced

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2018](https://github.com/leptoskit/leptoskit/pull/2018)

The control plane's namespace has its own network rules now, but rules add up, and the one they replaced stayed on every cluster that already had it. Any platform pod could still reach the control plane's database there. `up` and `update` now delete `leptoskit-cloud-control/platform-ingress` once the new rules are applied, and `verify` fails while it is still there.

`update` also adds the addresses Kubernetes really answers on to what the cluster worker may reach. A server that was set up by hand can answer on another address than the declared one, and the new outbound rule would have cut the worker off from its cluster.

- **The database pooler follows its server's certificate.** When the certificate of a LeptosKit Cloud cluster's Postgres server got the pooler's name, PgBouncer kept answering with the old one for up to ten hours. Apps that check the name were refused until then. `leptoskit-cloud-platform up` and `update` now wait for the new certificate and have the pooler load it, without a restart. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1788](https://github.com/leptoskit/leptoskit/pull/1788)

#### Give the cluster worker the permissions its releases need

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1943](https://github.com/leptoskit/leptoskit/pull/1943)

LeptosKit Cloud's cluster worker reads a Deployment before it releases over a Postgres authority that was added by hand, and before it starts a suspended app again. Its role in the cluster didn't allow that read, so those deployments failed with "the credentials do not allow it". The role also didn't allow the worker to create objects, which Kubernetes asks for when a release has an object the environment doesn't have yet. It now allows both. Update the platform to apply the role.

A call the cluster refuses now says which permission is missing:

```text
the runtime refused the call: the worker's role does not allow it to get `deployments` in `apps`. Contact LeptosKit Cloud support with this message
```

`RuntimeError::Forbidden` now carries the `reason`.

#### Harden cloud worker RBAC and control-plane isolation

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2016](https://github.com/leptoskit/leptoskit/pull/2016)

Removes cluster-wide Kubernetes `Secret` read (`list`/`get`/`watch`) permissions from the cluster worker and isolates the control-plane namespace with scoped ingress and worker egress network policies.

- Splits `"secrets"` in `leptoskit_cloud_runtime::kubernetes::worker_rbac` into a write-only rule (`create`, `patch`, `delete`) with no `get`, `list`, or `watch` verbs, and rewrites `Cluster::prune` to delete stale `<process>-secrets` and unused fixed secrets (`db-credentials`, `postgres-ca`, `image-pull`) deterministically without listing Secrets.
- Adds `100.64.0.0/10` and `0.0.0.0/8` (and the remaining non-public IPv4 ranges checked by `is_public_cidr`) to `ClusterProfile::platform_defaults().blocked_egress_cidrs`.
- Removes `leptoskit-cloud-control` from the shared `platform-ingress` mutual-ingress peer group in `leptoskit_cloud_platform`, replacing it with `default-deny-ingress`, scoped `control-ingress` (TCP 8080), `relay-ingress` (TCP 8080), `control-db-ingress` (CNPG Postgres TCP 5432/8000/9127), `kube-system/control-dns`, and an explicit `kube-system/cluster-worker-egress` `NetworkPolicy`.
- Updates `leptoskit-cloud-platform verify` to enforce write-only `secrets` verbs on `ClusterRole/leptoskit-cloud-runtime` and check the new control-plane and worker network policies.

#### Set a node up while a build worker runs on it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1777](https://github.com/leptoskit/leptoskit/pull/1777)

`leptoskit-cloud-platform update` changes how many ids a build worker gets, and Kubernetes didn't start again on a node where one with the old number was running. The update now keeps new pods off a node while it sets it up, and stops that build worker first; it comes back with the new number when the node opens again. The setup script itself stops before it touches Kubernetes when such a pod is still there.

A setup that fails also undoes itself completely now: the `kubelet` user it made and the copy k3s keeps of the kubelet's settings go too, and without that Kubernetes stayed down.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

#### Run Cloud builds apart from their worker

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1529](https://github.com/leptoskit/leptoskit/pull/1529)

With the `rootless-buildkit` profile, a build worker's pod runs in a user namespace of its own and has two containers. The new `leptoskit-cloud-worker serve-builds` runs builds in one, with the projects' caches and no credentials; the worker keeps its key and credentials in the other, and reaches it with `build-app --daemon <socket>`. Each step of a build has its own processes and can't see the worker.

Deploy this release's builder image, run the generated bootstrap script again on every node that runs builds, then apply the manifests. The script has the node's kubelet give such a pod the 131,072 ids it needs, and a build worker that doesn't have them refuses to start and says so.

#### Edit Cloud plans and grant individual limit exceptions

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1507](https://github.com/leptoskit/leptoskit/pull/1507)

Operators can edit plan prices, included usage, meter rates and limits in the Cloud console. Give one personal organisation unlimited projects while it stays on Hobby, or clear the exception to follow the plan again. Saved settings survive restarts. Run the Cloud migrations before upgrading.

#### Limit what Cloud builds can reach

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1528](https://github.com/leptoskit/leptoskit/pull/1528)

Build workers get an egress `NetworkPolicy`: DNS, the registry, a control plane in the same cluster, and the internet outside the cluster's private and link-local ranges.

Build workers that use the `rootless-buildkit` profile run without an AppArmor profile, and the nodes they run on allow unprivileged user namespaces, both of which rootless BuildKit needs on Ubuntu 24.04. Run the generated bootstrap script again on existing build nodes.

#### Choose the image of a cluster's shared Postgres

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1618](https://github.com/leptoskit/leptoskit/pull/1618)

`[postgres].image` in the platform configuration sets the image that every shared CloudNativePG cluster runs, so a cluster can offer extensions such as PostGIS:

```toml
[postgres]
image = "ghcr.io/cloudnative-pg/postgis:18.7-3.7.0-system-trixie"
```

The tag starts with the Postgres version, and its major version must be the one the cluster runs already. Applying another image restarts Postgres. Without the setting nothing changes: CloudNativePG picks its default when it creates a cluster.

#### Have a release update the whole Cloud cluster

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1617](https://github.com/leptoskit/leptoskit/pull/1617)

A release can now bring a LeptosKit Cloud cluster its settings, chart versions and node setup along with its images, so nothing is left to apply by hand. Add `[updates]` to the platform's configuration and run `leptoskit-cloud-platform up` once. From then on, `setup/scripts/release_cloud.sh`, which the deploy workflows run, has the cluster update itself before it rolls the images out.

- **What a release may do:** start a copy of a Job template the cluster keeps, and say which release it wants. The access that changes the cluster never leaves it.
- **What happens first:** the cluster tries every setting without applying it, and looks for the Secrets it needs. If something is refused or missing, nothing changes.
- **When something goes wrong:** a workload that doesn't become ready goes back to what it ran before, and a node whose setup fails gets its files back.
- **Private images:** `image_pull_secret` names the Secret that pulls them.
- **Versions:** the ones in `[addons]` can be left out, and then follow the release.

It also fixes clusters set up from generated files:

- `up` waits for the resources a chart brings, where it stopped on a new cluster before.
- Traefik's chart accepts its values, and the connection pooler its pods.
- The control plane trusts its database's certificate and gets its mail settings.
- The workers and the notifications hub can write their state.
- A node's setup no longer stops at the check of its SSH settings after a restart.

`UpOptions` has a new field, `declaration`: the text of the configuration.

#### Let Cloud store app images itself

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1560](https://github.com/leptoskit/leptoskit/pull/1560)

LeptosKit Cloud now stores the images of your apps itself, in place of a separate image registry. A new project can be deployed as soon as it exists. Before, its first deployment failed with `403 Forbidden` when the cluster's registry didn't know the project, and only someone with access to the cluster could fix that.

The build worker hands each image over to the control plane, layer by layer and without a registry login, and sends only the layers the project doesn't have. A cluster pulls the image from the control plane's own address with a login that opens that project's images and nothing else.

**For operators:** a control plane that names the platform's Zot in `LEPTOSKIT_CLOUD_REGISTRY` switches when it is updated, with no change to its settings. Update the control plane, then the cluster worker, then the build worker: builds wait for a worker that can hand images over. Apps keep pulling the image they run from Zot until they are deployed again.

- To keep pushing to a registry of your own, set `LEPTOSKIT_CLOUD_IMAGES=registry`. A registry outside the cluster is still used without it.
- In the platform's configuration, `[registry] kind = "cloud"` runs no registry. Keep `kind = "zot"` until every environment has been deployed again.
- `ControlConfig::registry` is now an `Option`: `None` has the control plane store images.
- A build command of your own finds `image_layout` in its input: write the image there as an OCI layout and push nothing.
- Deploy every environment again before you remove a key from `LEPTOSKIT_CLOUD_VAULT_KEYS`, as its image login comes from the newest one.

- **Update a cloud that was changed by hand.** A release now removes what a control plane, worker or hub was given by hand, such as a second container, instead of running the old parts beside the new. What should stay goes into the platform declaration, which has settings for it: `ssh_cidrs` for an administrator whose address changes, `[registry] frozen` for a Zot with logins of its own, `[control_plane] backup_secret` for a separate backup key, and `[addons] cloudflare_api_secret` can be left out behind a tunnel that ends TLS at the edge. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1739](https://github.com/leptoskit/leptoskit/pull/1739)

#### Share a review through LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1667](https://github.com/leptoskit/leptoskit/pull/1667)

`lk review --share` needs no relay of your own any more. Sign in, and the review gets a link that opens anywhere:

```sh
lk cloud login
lk review --share
```

`LEPTOSKIT_RELAY` and `LEPTOSKIT_RELAY_TOKEN` still name another relay, which goes first.

`leptoskit-cloud-control relay` serves the addresses, at the origin `LEPTOSKIT_CLOUD_RELAY` names. It has no database and no secret: it checks the tickets that the new operation `share_review` gives a signed-in computer with the control plane's published keys. An API token needs the `deploy` scope for one. `leptoskit-cloud-platform` generates the relay beside the control plane, and an update of the cluster brings it.

`leptoskit_idp::verify_jwt` checks a token of a named type against a document of published keys, for a service that only has those.

### Fixes

- **Back up the control plane's own database every day.** `Cluster/control`, which holds a cloud's accounts, projects and deployments, archived its write-ahead log but never had a full backup, so it couldn't be restored from what was archived. It has a `ScheduledBackup` now, at 02:30 every day. Every database also gets its first full backup as soon as its schedule is there, where it had to wait for the first night. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1749](https://github.com/leptoskit/leptoskit/pull/1749)
- **Let the review relay answer behind a tunnel.** A cloud whose edge is a Cloudflare tunnel answered every request for `relay.<apps domain>` and for a shared review with 404, because its route only took requests that came in over TLS. It takes the ones from the tunnel now. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1745](https://github.com/leptoskit/leptoskit/pull/1745)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_cloud_platform` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Grant cloud plans, invite with a plan, and a trial

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1148](https://github.com/leptoskit/leptoskit/pull/1148) · _Related issues:_ [#1142](https://github.com/leptoskit/leptoskit/issues/1142)

An operator can now put an organisation on a plan without payment: `lk cloud operator plan grant <org> --plan pro --days 30` for a month, or with no `--days` until `lk cloud operator plan revoke <org>`. `lk cloud operator plan list` shows every live grant and when it ends. A plan is granted only to an organisation nothing pays for: granting one to an organisation with a running subscription is refused with `subscribed`, naming the plan it pays for. An organisation on a grant may subscribe, and the grant outlasts the subscription's events: while it lasts the organisation stays on the granted plan, and when it ends, on its date or revoked, the organisation is on the plan its subscription pays for, or on `hobby`. Nothing is deleted when a plan ends; environments the new plan doesn't allow are put to sleep.

On a granted plan with a monthly price and no subscription paying, usage stops at what the plan includes, as it does on a free plan: deploys are refused, environments sleep, hosted pushes pause (from the start of the month on a plan that includes none), and the spend cap can't be raised. A grant decides nothing once its date has passed, whether or not the sweeper has ended it yet, and an environment is woken or put to sleep only by the plan in force when that is queued.

A subscription is always charged for the plan it was started on, on Stripe and on Solana, never for a granted one. From the moment an organisation holds a grant or a trial, no usage beyond a plan's allowance is charged for the rest of that calendar month (UTC), nor for any later month in which it still holds the grant at any moment, even after the grant ends or once a subscription starts; what was already charged stays charged. A plan with no monthly price is priced by agreement and keeps the catalogue's own limits; the default catalogue now has such a plan, `staff`, for operators to grant themselves.

Invites can carry a plan: `lk cloud operator invite issue --plan pro --plan-days 30` gives that plan to whoever redeems it, replacing a trial or an expired grant; an already-admitted organisation with a live non-trial grant or a running subscription keeps its plan and is refused with `plan_not_applied` without consuming a use. Someone admitted with an invite by an earlier release who redeems it again spends no second use. Issue invites with a plan once every control-plane pod runs this release.

A control plane can give every new personal organisation a trial with `LEPTOSKIT_CLOUD_TRIAL_PLAN` and `LEPTOSKIT_CLOUD_TRIAL_DAYS` (`[scaling] trial_plan` and `trial_days` in the platform config), once per person. It refuses to start with a trial plan its catalogue doesn't have. `lk cloud billing status` shows the grant or trial and when it ends.

When it starts, a control plane asks the payment provider about every running Stripe subscription once, before it exports any metered usage, so a plan change it missed is charged on the right plan.

#### A control plane starts priced, or says so

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1267](https://github.com/leptoskit/leptoskit/pull/1267)

A control plane with no price catalogue used to start anyway, and then nothing capped or limited an organisation: no plan limits, no spend cap, no sweeper suspension. The platform generator's generated deployments had this hole out of the box, because they mounted no catalogue.

Three things changed:

- `leptoskit-cloud-control serve` refuses to start without a price catalogue (`LEPTOSKIT_CLOUD_PRICE_CATALOGUE`). Only `serve --dev` can run without one, and only with `LEPTOSKIT_CLOUD_ALLOW_UNPRICED=true` written beside it: the control plane then prints a line saying it runs unpriced.
- An organisation whose plan the catalogue doesn't have — one whose plan was dropped since it moved onto it — is refused instead of unlimited: it makes no new project or domain, deploys nothing, its hosted pushes stop, and the sweeper puts what it runs to sleep, until its plan returns or it moves to a priced one. Its usage is still counted and shown. (A `--dev` control plane running unpriced by its operator's opt-in keeps letting everything through, as before.)
- The platform generator's `[control_plane]` gained `price_catalogue`: the operator's catalogue as JSON. Without it, the shipped catalogue is mounted read-only into the control plane and given to it as `LEPTOSKIT_CLOUD_PRICE_CATALOGUE`, so a generated deployment can no longer boot uncapped.

### Fixes

- **Sharded notifications hubs pair every shard with one code.** `issue_pairing` takes `uses` for the `notifications` role, so one code pairs one worker per hub shard (up to 64, the most shards a cluster runs) instead of only the first shard that asks. The platform's sharded render names that count in the `hub-pairing` requirement it asks the operator to issue, and every hub pod now receives its `StatefulSet` pod name as `POD_NAME`, which is the variable `leptoskit-cloud-notifications` reads its shard index from. Unsharded codes pair once, as before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1327](https://github.com/leptoskit/leptoskit/pull/1327)
- **Undelivered build sandbox profile is refused.** Setting `scaling.build_sandbox_profile = "external-microvm"` in the platform configuration used to generate build workers that ran tenant builds with no sandbox at all: the generator only emitted a `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE` label that no code read, and the runner mechanism the worker understands was never configured. Nothing ships a microVM runner in the build-worker image, so the platform generator now refuses the profile at generation time with an error that says so, and `examples/scale-1m.toml` uses `hardened-container`, whose pod hardening (RuntimeDefault seccomp, no privilege escalation, all capabilities dropped) is delivered as documented. A build worker that starts with `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE` naming a profile it cannot honour — anything other than the default or `hardened-container` — now refuses to start unless `--build-sandbox` or, for the built-in builder, `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER` configures a real sandbox, so a hand-edited or stale manifest can no longer silently run tenant builds unsandboxed. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1269](https://github.com/leptoskit/leptoskit/pull/1269)

#### Harden worker sandboxes, desktop plugins, and releases

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1411](https://github.com/leptoskit/leptoskit/pull/1411)

Completed Track D runtime and release hardening across cloud workers, desktop/terminal hosts, Android builds, and infrastructure graph releases:

- **Fail-closed build worker sandboxing (`leptoskit_cloud_worker`, `leptoskit_cloud_platform`)**: `leptoskit-cloud-worker run` for `build` workers now requires an explicit sandbox (`--build-sandbox`, `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`, or a hardened built-in profile) unless `--allow-unsandboxed-builds` is explicitly passed. `external-microvm` fails closed without a sandbox runner in both the worker and `build-app`, hyphen-prefixed sandbox arguments (`--build-sandbox --unshare-pid`) are accepted by clap, and `leptoskit_cloud_platform` emits `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE=rootless-buildkit` on rootless build-worker pods.
- **Windows & terminal `PluginHost` wiring (`leptoskit_cli`, `leptoskit_bridge_ffi`)**: Enabled Sync, Worker, and Async Rust plugins on Windows and terminal runners (`HostCapabilities`, `rust_desktop.rs`, `WindowsMain.rs`, `TuiMain.rs`, and `new_project.rs`), removed the obsolete `without_plugins` workaround, and added `PluginHost::has_running` and `PluginHost::pump_changed` for poll-driven runners.
- **Android Studio JBR auto-detection (`leptoskit_cli`)**: `gradle_build` and `gradle_release` automatically detect Android Studio's bundled JetBrains Runtime (macOS, Linux, Windows) when `JAVA_HOME` is unset or invalid without overriding a valid user `JAVA_HOME`.
- **Strict graph approvals & ordered dependency activation (`leptoskit_cli`)**: Implemented `--policy strict` Ed25519 quorum verification (`--approval`, `--approval-trust`, independent pins, TOCTOU recheck before activation) and deterministic topological host/unit dependency activation (`ordering.rs` + `unit_order` enforcement in `instances.py`).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Cloud metering, Stripe meter exports and auto-sleep

_Owner:_ Ifiok Jr. · _Introduced in:_ [3ad256a](https://github.com/leptoskit/leptoskit/commit/3ad256a811904d4ae20c3c677bd4587d911fa149) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- **Default price catalogue & unit-economics cost model (`leptoskit_cloud_platform`)**: adds `pricing.rs` with a validated USD price catalogue covering `hobby`, `pro`, and `team` plans and all 15 `Meter` codes, plus a unit-economics cost model across Launch, Growth, Scale, and Hyperscale tiers, exposed via `leptoskit-cloud-platform catalogue` and `leptoskit-cloud-platform cost-model [--json]`.
- **Complete resource metering (`leptoskit_cloud`)**: extends status-report metering to record `database_storage_mb_months`, `egress_mb`, and dedicated Postgres `database_hours_{s,m,l}` with persisted sub-unit carries on `environment_statuses`, and extends `jobs::sweep` to meter prorated `object_storage_mb_months` (with sub-unit carry in `meter_states`) and idempotent high-water `custom_hostname_months`.
- **Stripe Billing Meter Events (`leptoskit_cloud`, `leptoskit_cloud_app`)**: adds `Payments::report_meter_event` / `Stripe::report_meter_event` (`POST /v1/billing/meter_events` with `Idempotency-Key`), `LEPTOSKIT_CLOUD_STRIPE_METER_EVENTS`, the `meter_exports` table, and periodic idempotent delta exports during `jobs::sweep`. When metered billing is configured, paid organisations can raise their spend cap past the plan default.
- **Automatic spend-cap & downgrade sleep enforcement (`leptoskit_cloud_runtime`, `leptoskit_cloud`, `leptoskit_cloud_worker`)**: adds `Runtime::suspend` (scaling Deployments to 0 and deleting managed autoscalers on `Sleep`, or tearing down compute workloads on `Hibernate`, without touching managed databases or PVCs), `JobKind::SuspendEnvironment`, `Placement::{suspended_reason, suspended_at}`, automatic sleep/auto-resume enforcement on spend caps and plan downgrades, and SQLite + Postgres `metered_billing_and_suspension` migrations.

#### Add multi-cluster scaling profiles and build isolation

_Owner:_ Ifiok Jr. · _Introduced in:_ [bfde4a3](https://github.com/leptoskit/leptoskit/commit/bfde4a342d39c8432c2af9e6bf549874f6efc10c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Adds multi-cluster placement controls, configurable high-density platform scaling profiles, and build worker sandboxing, remote caching, and static web asset offload across LeptosKit Cloud:

- **`leptoskit_cloud`:** `ClusterFacts` adds backwards-compatible `max_environments`, `cpu_capacity_millis`, `memory_capacity_mib`, `draining`, `weight` (default `100`, `1..=10_000`), and `ingress_domain` with validation and audit summaries. `choose_cluster` skips draining and full clusters (`placed >= max_environments`) and distributes new environments by exact weighted utilization (ties to oldest `created_at`), while existing placements on draining/full clusters continue deploying. `WebAssets` adds a backwards-compatible `Offloaded` variant for content-hashed static asset manifests.
- **`leptoskit_cloud_platform`:** Adds optional `[scaling]` (`invite_only`, `control_plane_db_max_connections`, `hibernation_after_days`, `traefik_daemonset`, `traefik_replicas`, `cloudflared_{replicas,memory_mib,cpu_millis}`, `keda_interceptor_{replicas,max_replicas}`, `cluster_worker_{replicas,concurrency}`, `build_worker_replicas`, `build_sandbox_profile`, `notifications_shards`, `sysctl_tuning`) and `[edge].multi_cluster` while leaving baseline `launch.toml`/`growth.toml` manifests unchanged when omitted. Replaces the hardcoded 240-node cluster ceiling with dynamic capacity derived from `private_cidr` (`/24` -> 240, `/20` -> 4,080, `/16` -> 65,520), emits `/etc/sysctl.d/99-leptoskit-scale.conf` when `sysctl_tuning = true`, and adds `examples/scale-1m.toml`.
- **`leptoskit_cloud_worker`:** `build-app` adds `--sandbox-runner` (`LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`) for direct non-shell execution under an external sandbox/microVM wrapper, remote OCI registry and S3/R2 `BuildKit` cache flags (`--cache-registry-ref`, `--cache-s3-{bucket,endpoint,region}`), and symlink-safe deterministic SHA-256 static web asset discovery/staging (`--web-assets-dir`, `--web-assets-staging-dir`, `--web-assets-prefix`).

#### Multi-cluster routing, sharded Postgres, and verify

_Owner:_ Ifiok Jr. · _Introduced in:_ [23e2249](https://github.com/leptoskit/leptoskit/commit/23e224929eb38a221408e089ef0d87f2147d05c2)

LeptosKit Cloud now wires multi-cluster edge routing and multi-shard shared Postgres end-to-end across the control plane, cluster worker, and platform generator:

- **Multi-cluster edge routing (`ClusterFacts.ingress_domain`):** Clusters registering an `ingress_domain` (such as `eu-eu-2.apps.example.com`) automatically assign new placements hostnames beneath that domain, predict the same hostname in `preview_release`, return `ingress_domain` as the custom-domain CNAME target, and refuse tenants attempting to attach hostnames equal to or beneath any registered cluster's `ingress_domain`.
- **Multi-shard shared Postgres (`ClusterPostgres.shards`):** Operators can declare up to 63 additional shared CNPG shards per cluster. New shared databases are deterministically distributed across the primary server and configured shards, remain pinned to their shard across redeploys, lease the shard's PgBouncer/Postgres address, refuse removing in-use shards via `set_cluster_facts`, and propagate shard names to release, backup, restore, and destroy jobs.
- **Cluster worker shard wiring & platform manifests:** `leptoskit-cloud-worker run` adds `--postgres-shard` and `--postgres-shard-ca` (reading per-shard administrator URIs from `LEPTOSKIT_CLOUD_WORKER_POSTGRES_URL_<SHARD>` so secrets never appear in process arguments) and routes provisioning, backups, restores, drops, and storage-quota metering to the owning shard. `leptoskit-cloud-platform` wires shard secrets, CA mounts, arguments, and `up` readiness waits automatically when `[postgres].shards > 1`.
- **Live-cluster operator acceptance harness:** `leptoskit-cloud-platform verify` checks live node readiness, `RuntimeClass`, `ValidatingAdmissionPolicy`, baseline `NetworkPolicy` objects, operator CRDs, KEDA HTTP interceptor, every CNPG shard and pooler, control plane, workers, and an optional disposable `--probe-isolation` gVisor pod, outputting plain text or `--json`.

#### Run the notifications hub on platform clusters

_Owner:_ Ifiok Jr. · _Introduced in:_ [d4f1c23](https://github.com/leptoskit/leptoskit/commit/d4f1c236b3130b7c7a9266215fc44b66fdc4054a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`[workers] notifications_image` makes `leptoskit-cloud-platform` run each cluster's notifications hub: the `leptoskit-notifications` namespace with `Deployment/hub` and `Service/hub` on port 8080, a policy that admits the apps' namespaces on that port only, and the cluster worker told where the hub is.

The hub pairs itself from `LEPTOSKIT_CLOUD_NOTIFICATIONS_PAIRING_CODE` with `--url` and `--name` while its state isn't paired. Its image, `leptoskit-cloud-notifications`, is built from the worker's Dockerfile, and its binary ships with each release.

#### Add Postgres PgBouncer pooling, quotas, and dedicated DBs

_Owner:_ Ifiok Jr. · _Introduced in:_ [2c00ec2](https://github.com/leptoskit/leptoskit/commit/2c00ec278440fbd77c105eadb7c135b04e599c95) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Adds connection pooling, horizontal sharding, per-tenant disk quota enforcement, and dedicated managed Postgres (`s`/`m`/`l`) support across LeptosKit Cloud:

- **`leptoskit_cloud_platform`:** `[postgres]` now configures a CloudNativePG PgBouncer `Pooler` (`[postgres.pooler]`, enabled by default with `transaction` mode, 2 instances, `max_client_conn = 2000`, `default_pool_size = 25`, `max_db_connections = 50`), `tenant_storage_limit_mib` (default `1024`, forwarded to `cluster-worker` via `--postgres-storage-limit-mib`), and `shards` (`1..=64`) to emit additional shard CNPG `Cluster`, `ScheduledBackup`, and `Pooler` manifests (`shared-2`, ..., `shared-N`).
- **`leptoskit_cloud_runtime`:** `Observed` gains backwards-compatible optional `database_bytes` and `egress_bytes` telemetry fields. `ReleaseSpec` gains an optional `database: Option<DedicatedDatabase>` (`s`/`m`/`l`), rendering in-namespace CloudNativePG `Cluster/db`, `Pooler/db-pooler`, `Secret/db-credentials`, `NetworkPolicy/allow-dedicated-database`, and `LimitRange` ephemeral-storage defaults with `Quota::for_release` accounting. `DatabaseAccess` adds optional `pooler_port`.
- **`leptoskit_cloud`:** `ClusterPostgres` adds optional `pooler_host`, `pooler_port`, `dedicated_supported`, `dedicated_storage_class`, and `shared_storage_limit_mib`. App `DATABASE_URL` routes through `pooler_host`/`pooler_port` while worker admin and hosted notifications retain direct `host` access. Managed Postgres processes automatically receive `LEPTOSKIT_DB_MAX_CONNECTIONS` (`4` direct shared, `8` pooled shared, `20`/`40`/`80` dedicated `s`/`m`/`l`) unless overridden. Dedicated Postgres tiers (`s`/`m`/`l`) plan and lease `DATABASE_URL` (via `db-pooler:5432`) plus `LEPTOSKIT_DB_PASSWORD` when `dedicated_supported` is enabled, and `DatabaseStep` carries `storage_limit_bytes` and `dedicated`.
- **`leptoskit_cloud_worker`:** `Postgres` adds single-DB and single-query batch size metering (`measure_database_bytes`, `measure_all_database_bytes`), read-only toggling (`set_read_only`), and `enforce_storage_quota`. `ClusterRole::report_all` populates `Observed::database_bytes`, flips over-quota shared databases read-only (`default_transaction_read_only = on`), and restores read-write once back within quota, controlled by `--postgres-storage-limit-mib` (default `1024`, `0` = unlimited). Dedicated database releases skip shared-server provisioning.

#### Add cloud backups, egress metering, and CDN asset offload

_Owner:_ Ifiok Jr. · _Introduced in:_ [0eb7d37](https://github.com/leptoskit/leptoskit/commit/0eb7d37bafde53ad211ab73615c3e912cd325ad9)

Completes three LeptosKit Cloud cluster/build worker and platform capabilities:

- **Managed Postgres backups and restores (`leptoskit_cloud_worker`):** implements `BackupDatabase` (`pg_dump --format=custom --no-owner --no-privileges` with streaming `max_bytes` abort and atomic `.meta.json` ownership/SHA-256 sidecars) and `RestoreDatabase` (ownership + checksum verification, safety backup before restore, locked-down staging restore via `pg_restore`, connection termination + atomic database rename swap with rollback on failure) across both local directory storage (`--backup-dir`) and SigV4 S3/R2 buckets (`--backup-s3-*`), plus expired-backup pruning and destroy cleanup.
- **Real pod network egress telemetry (`leptoskit_cloud_runtime`, `leptoskit_cloud_worker`, `leptoskit_cloud_platform`):** populates `Observed::egress_bytes` from an optional Prometheus/Traefik exposition scrape URL (`--egress-metrics-url` / `Cluster::with_egress_metrics_url`) with automatic fallback to deduplicated kubelet `/api/v1/nodes/{node}/proxy/stats/summary` queries (including interface-level `txBytes` fallback and graceful `None` degradation), and adds `nodes/proxy` + `nodes/stats` read access to `worker_rbac`.
- **Static web-asset SigV4 offload and CDN routing (`leptoskit_cloud_worker`, `leptoskit_cloud_platform`):** adds `--web-assets-s3-*` flags and concurrency-bounded AWS SigV4 `HEAD`-deduplicated immutable `PUT` uploads with accurate `Content-Type` / `Content-Encoding` headers in `build-app`, plus `object_storage.web_assets_public_url` validation, Traefik `/pkg/*` CDN offload manifests, build-worker offload environment wiring, and OpenTofu `cloudflare_r2_custom_domain` generation.

#### Publish cloud CLI crates and prebuilt release binaries

_Owner:_ Ifiok Jr. · _Introduced in:_ [e47b3de](https://github.com/leptoskit/leptoskit/commit/e47b3de2192792651b71741c9094b14cf49492be) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Registers `leptoskit_cloud_platform` (`leptoskit-cloud-platform`), `leptoskit_cloud_worker` (`leptoskit-cloud-worker`), and `leptoskit_cloud_app` (`leptoskit-cloud-control`) in `monochange.toml` and removes `publish = false` so all three crates version and publish with the main release group.
- Adds `[package.metadata.binstall]` to all three crates and extends `.github/workflows/publish.yml` to build, archive, upload, and provenance-attest prebuilt binaries for all release targets alongside `leptoskit` and `lk`.
- Bundles the console's two Latin font subsets inside `crates/leptoskit_cloud_app/assets/fonts/` so `leptoskit_cloud_app` packages cleanly for crates.io.
- Updates `lk cloud <name>` missing-binary hints to recommend `cargo binstall` and `cargo install`.

### Fixes

#### Automate Cloud provisioning, rollouts, and access setup

_Owner:_ Ifiok Jr. · _Introduced in:_ [9dc4d27](https://github.com/leptoskit/leptoskit/commit/9dc4d2763b96714f5d67a5c75b626c06d9ad9880)

- `leptoskit-cloud-platform up` now runs OpenTofu inside each generated `<out>/<region>/<cluster>` directory (where `main.tf.json` is written), resolves Hetzner Cloud public IPs from `tofu output -json`, transfers each generated `<region>/<cluster>/<node>.sh` script over SSH, and waits on the generated workload kind (`Deployment` or `StatefulSet`) for `cluster-worker` and optional `build-worker`.
- `setup/scripts/deploy_cloud_release.sh` and the namespaced RBAC manifests (`cloud_release_rbac.yaml`, `cloud_release_rbac_notifications.yaml`) now auto-detect and roll both `Deployment` and scaled `StatefulSet` workloads for `cluster-worker`, `build-worker`, and the notifications `hub`, and support automatic post-rollout `https://<LEPTOSKIT_CLOUD_ORIGIN>/readyz` verification (`LK_DEPLOY_VERIFY_READYZ=1`).
- `.github/workflows/deploy-cloud-release.yml` now verifies `/readyz` on live production rollouts and exposes a `preflight_only` workflow dispatch input (`LK_DEPLOY_PREFLIGHT=1`) for server-side dry-runs on the deployment runner.
- Added `setup/scripts/bootstrap_cloud_release_access.sh` to automate one-time workload/Secret discovery, RBAC application, mTLS client certificate and self-contained kubeconfig issuance, positive/negative `kubectl auth can-i` checks, optional 1Password `LeptosKit` vault population, and optional `LEPTOSKIT_DEPLOY_RUNNER` configuration.

- **Promote the bootstrap operator once per database.** With `LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL` set, `leptoskit-cloud-control` makes that address an operator while the database has never had one. Before, it did so again at every start or `migrate` that found no operator, so revoking that address was undone by the next start. The promotion now stops once the audit log holds an `operator.bootstrap` or `operator.grant` entry, so `operator revoke` stays final. `operator revoke` says so when it removes the configured address and no operator remains. _Owner:_ Ifiok Jr. · _Introduced in:_ [a53a454](https://github.com/leptoskit/leptoskit/commit/a53a4542f7ffd915ae725ede071581ebb9891300) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### The control plane's sweeper runs with several replicas

_Owner:_ Ifiok Jr. · _Introduced in:_ [1dc5cd4](https://github.com/leptoskit/leptoskit/commit/1dc5cd4261a10990a6b1a49726698cca5f276ed6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A control plane generated with two or more `[control_plane] replicas` was deployed with `LEPTOSKIT_CLOUD_SWEEPER=false`. A Deployment gives that value to every replica, so none of them ran the background sweeper: a worker's expired lease was not taken back, and expired archives and logs were not deleted. The generated manifest now sets the variable to `true` whatever the replica count. The sweeper already lets one replica sweep at a time with a Postgres advisory lock, and `LEPTOSKIT_CLOUD_SWEEPER=false` still switches it off.

The documentation of `LEPTOSKIT_CLOUD_SWEEPER` in `leptoskit_cloud_app` no longer says to set it to `false` on secondary replicas. The `run_sweeper` setting's documentation in `leptoskit_cloud` no longer tells operators to set it to `false` on secondary replicas.
