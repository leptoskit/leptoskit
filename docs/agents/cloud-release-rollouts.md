# Cloud release rollouts

Merging a release pull request brings LeptosKit Cloud to that release, with nothing to do by hand. `publish.yml` dispatches [`deploy-cloud-release.yml`](../../.github/workflows/deploy-cloud-release.yml), whose one step with credentials runs [`setup/scripts/release_cloud.sh`](../../setup/scripts/release_cloud.sh):

1. **Checks.** [`deploy_cloud_release.sh`](../../setup/scripts/deploy_cloud_release.sh) with `LK_DEPLOY_PREFLIGHT=1`: the release is newer than what runs, the workloads are the ones it knows, and mail works. Nothing changes before all of that holds.
2. **The cluster's settings and nodes.** [`update_cloud_platform.sh`](../../setup/scripts/update_cloud_platform.sh) has the cluster [update itself](#the-cluster-updates-itself).
3. **Images and Secrets.** `deploy_cloud_release.sh` again, for real. The images are what step 2 rolled out, so this syncs the Secrets and checks that everything serves.

Before that step's credentials exist, the workflow checks the release and its images, and [`cloud_candidate_browser_smoke.sh`](../../setup/scripts/cloud_candidate_browser_smoke.sh) opens the released console in Chrome. A console that crashes as it starts still answers `/readyz`, so nothing later would notice. `cloud-images.yml` does the same with each image it publishes from `main`, which is where to see it first: a release that fails there needs a new release.

An audited rollback is step 3 alone: an older release's settings may not be what the newer database and nodes need.

`deploy_cloud_release.sh` is for an installed cluster, not first-time provisioning: it never applies generated YAML directories, and never writes CNPG's `control-app`, a cold-backup Secret, or the notifications `hub-pairing` Secret.

## The cluster updates itself

The release's identity can't change the cluster's settings, and no copy of the access that can leaves the cluster. A cluster whose [platform declaration](cloud-platform.md) has an `[updates]` section keeps, in the namespace `leptoskit-platform`:

| Resource                                              | What it is for                                                                                                    |
| ----------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| `ConfigMap/platform-config`                           | The declaration, as its author wrote it. A release generates the settings from it.                                |
| `CronJob/platform-update`                             | A suspended template that never runs by itself. Its Job runs the worker image the cluster has now.                |
| `ServiceAccount/platform-updater`                     | A cluster administrator. Only pods of this namespace can use it.                                                  |
| `Role/leptoskit-release-updates`                      | Lets the release's identity read the template, create Jobs, and read them, their pods and their logs.             |
| `ValidatingAdmissionPolicy/leptoskit-release-updates` | Refuses any Job of the release's identity whose pod isn't an exact copy of the template's, or that runs it twice. |

What a release wants is in its Job's annotations: its name, commit and channel, the four image digests, and `apply` or `check`. `leptoskit-cloud-platform begin-update` checks them, waits for another update to end, and starts a second Job, `<name>-run`, in the release's own worker image. The settings a release needs come with that image, since `leptoskit-cloud-platform` is in it. `leptoskit-cloud-platform update` then:

1. applies everything as a server-side dry run, and looks for the Secrets that only an operator can make. If something is refused or missing it stops here, and names it.
2. sets up the nodes whose [bootstrap script](cloud-platform.md#generated-files-and-topology) changed since `leptoskit.dev/setup` was last written on them, one at a time. The script runs as a unit of the node's own systemd, because it restarts k3s. If it fails, or k3s isn't healthy within five minutes of it, the files it writes are put back and the update stops. Copies and a log are in `/var/lib/leptoskit/setup/<id>` on the node.
3. applies the settings in the order `up` does, waiting for charts and operators on the way. Once the cluster worker's role is applied, it asks the cluster whether the worker's account has every permission in it. If one is missing after half a minute, the update stops there and names it: charts, the database and what runs stay as they were. A `check` says which permissions the release would add.
4. migrates the database, then rolls out the control plane, the workers and the hub. One that doesn't become ready within its deadline goes back to what it ran before, and the update stops.

Running it again for the same release changes nothing. It never deletes a resource that a release stops generating: that needs a migration step of its own. A node that isn't in the cluster yet, or one more than a Kubernetes minor version behind, is refused, and is for `up`.

Its log ends up in this repository's public Actions log. It names objects, and replaces the declaration's addresses, account ids and people with `[private]`.

A cluster without the template keeps getting its images: the run carries a warning, "Cluster settings were not updated".

### Turn it on

Once per cluster, as an administrator of it:

1. Add `[updates]` to the declaration, and `image_pull_secret = "<name>"` if the images are private. Leave the versions in `[addons]` out, so that each release brings the ones it was tested with.
2. Create the pull Secret in `leptoskit-platform`, `kube-system`, `leptoskit-cloud-control` and `leptoskit-notifications`, and renew it there before its token ends.
3. Run `leptoskit-cloud-platform up`. On a cluster that has drifted from its declaration, apply the generated files whose names start with `00-namespaces` and `70-updates` instead, and dispatch the deploy workflow with `preflight_only=true` to see what a release would change.

Where a cluster was changed by hand, an update puts back what the declaration says. So compare the two before turning updates on (`kubectl diff -f` with what `generate` writes), and put every change that should stay into the declaration. These settings are there for that:

- `[registry] frozen = true` leaves a Zot alone whose logins or rules were changed by hand.
- `[control_plane] backup_secret` names the Secret with the key for the control plane's backups, if that isn't the object storage's own.
- `ssh_cidrs` says where nodes answer SSH, if not only `admin_cidrs`. The first update writes the firewall anew.
- `[addons] cloudflare_api_secret` can be left out behind a tunnel that ends TLS at Cloudflare. No certificate is made for the origin then.
- `[postgres] image` is the image of the shared databases.

An update removes what a workload it rolls out was given by hand, such as a second container. Annotations on its pods stay, and so does anything on other objects.

To change the declaration later, edit `ConfigMap/platform-config`; the next release applies it.

## Targets and image discovery

The adapter updates the workloads generated by `crates/leptoskit_cloud_platform` (`50-control-plane` and `60-workers`) in this order:

| Order | Resource                                                           | Container        | Notes                                                                                                   |
| ----- | ------------------------------------------------------------------ | ---------------- | ------------------------------------------------------------------------------------------------------- |
| 1     | `Secret/leptoskit-cloud-control/<control>` and `<hot-s3>`          | —                | Merge-patched before migration; discovered from `Deployment/control` `secretKeyRef`s                    |
| 2     | `Job/leptoskit-cloud-control/control-migrate-<sha-12>-<digest-12>` | `migrate`        | Cloned from live `Job/control-migrate` before any workload patch                                        |
| 3     | `Deployment/leptoskit-cloud-control/control`                       | `control`        | Injects SMTP `secretKeyRef`s when absent on legacy templates                                            |
| 4     | `Deployment` or `StatefulSet` `kube-system/cluster-worker`         | `cluster-worker` | Required in-cluster worker; kind auto-detected (refuses duplicate Deployment + StatefulSet)             |
| 5     | `Deployment` or `StatefulSet` `kube-system/build-worker`           | `build-worker`   | Optional; kind auto-detected; reported `SKIP` when absent                                               |
| 6     | `Deployment` or `StatefulSet` `<notifications-namespace>/hub`      | `hub`            | Conditional on `cluster-worker` `--notifications-*` flags; kind auto-detected; `SKIP` when unconfigured |

No image registry root is hardcoded. For every target, the adapter reads the live container's current image, strips any legacy tag or old digest (preserving registry hostnames and ports such as `zot.registry.svc.cluster.local:5000/...`), validates the repository, and writes a canonical tagless digest reference `<live-repository>@sha256:<digest>`. `Job/control-migrate` must share the `control` Deployment's repository. Any unreadable live image or repository stops the run before mutation.

## Inputs and credential handoff

All inputs come from environment variables, never CLI arguments. Passing arguments is refused.

| Variable                          | Contract                                                                                                                                                                              |
| --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `LK_DEPLOY_KUBECONFIG`            | Raw kubeconfig YAML. Materialized to mode `0600` in a mode `0700` temp dir and removed on exit.                                                                                       |
| `LK_RUNTIME_AUTH_KEYS`            | Complete single-line auth signing key ring, newest first (`id:key` pairs). Never regenerated.                                                                                         |
| `LK_RUNTIME_VAULT_KEYS`           | Complete single-line vault master key ring, newest first. Must retain every key wrapping stored data.                                                                                 |
| `LK_RUNTIME_S3_ACCESS_KEY_ID`     | Single-line hot object-storage access key ID.                                                                                                                                         |
| `LK_RUNTIME_S3_SECRET_ACCESS_KEY` | Single-line hot object-storage secret access key.                                                                                                                                     |
| `LK_RUNTIME_SMTP_URL`             | Single-line production sign-in mail transport URL.                                                                                                                                    |
| `LK_RUNTIME_MAIL_FROM`            | Single-line verified sign-in mail sender.                                                                                                                                             |
| `RELEASE_TAG`                     | Canonical `vMAJOR.MINOR.PATCH` tag. `latest` is refused.                                                                                                                              |
| `RELEASE_SHA`                     | 40-character lowercase hex git commit SHA.                                                                                                                                            |
| `CONTROL_DIGEST`                  | `sha256:` + 64 lowercase hex for the control plane and migration Job.                                                                                                                 |
| `WORKER_DIGEST`                   | `sha256:` + 64 lowercase hex for `cluster-worker`.                                                                                                                                    |
| `BUILDER_DIGEST`                  | `sha256:` + 64 lowercase hex for `build-worker` (required even when absent).                                                                                                          |
| `NOTIFICATIONS_DIGEST`            | `sha256:` + 64 lowercase hex for the notifications hub (required even when unconfigured).                                                                                             |
| `LK_DEPLOY_PREFLIGHT`             | Optional `0` or `1`. `1` runs validation, RBAC probes, and `--dry-run=server` with zero persisted mutations.                                                                          |
| `LK_DEPLOY_VERIFY_READYZ`         | Optional `0` or `1`. `1` probes `https://<LEPTOSKIT_CLOUD_ORIGIN>/readyz` with retries after rollouts finish (non-preflight).                                                         |
| `LK_DEPLOY_VERIFY_SMTP`           | Optional `0` or `1`. `1` runs strict-TLS SMTP connectivity + auth probe (`--verify-connectivity`, zero email sent) in preflight, and before Secret mutation when a live alert is due. |
| `LK_DEPLOY_NOTIFY_ON_CHANGE`      | Optional `0` or `1`. `1` sends a private TLS email alert when any runtime env var actually changes (non-preflight).                                                                   |
| `LK_DEPLOY_ALERT_EMAIL`           | Optional bare recipient email for change alerts; falls back to `LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL` on `control`.                                                               |

The reviewed credential wrapper (`setup/scripts/with_cloud_release_secrets.sh`, backed by `deploy/cloud/monosecret.toml`) resolves the seven `LK_*` values in one batch, scrubs `OP_SERVICE_ACCOUNT_TOKEN`, preserves the release variables, and runs:

```sh
setup/scripts/with_cloud_release_secrets.sh setup/scripts/release_cloud.sh
```

The adapter also works directly from raw `LK_*` environment variables and unsets every `LK_*` credential and `OP_SERVICE_ACCOUNT_TOKEN` before invoking any `kubectl` child. Secret values are written only into mode-`0600` merge-patch files and passed via `--patch-file`, never in argv, stdout, stderr, or logs.

## Kubeconfig gate

Before contacting any cluster, the adapter runs `kubectl config view --raw -o json` and validates the document with `jq`:

- Requires `kind: Config`, a `current-context` resolving to a cluster and user, an `https://` server URL without embedded credentials, and inline `certificate-authority-data` (valid PEM/X.509).
- Requires inline `client-certificate-data` + `client-key-data` (unencrypted PEM) or an inline bearer `token`.
- Refuses `exec` plugins, `auth-provider`, external files (`certificate-authority`, `client-certificate`, `client-key`, `tokenFile`), `insecure-skip-tls-verify: true`, and plain HTTP.

## Stale tag guard and preflight

The adapter records `leptoskit.dev/release`, `leptoskit.dev/revision`, and `leptoskit.dev/image-digest` annotations on each rolled workload (metadata and pod template) and migration Job. Before any Secret patch, Job create, or workload patch, it reads `leptoskit.dev/release` on `Deployment/leptoskit-cloud-control/control`. If the cluster already runs a newer semantic version than `RELEASE_TAG`, the run fails immediately with zero mutations.

Set `LK_DEPLOY_PREFLIGHT=1` (or dispatch `.github/workflows/deploy-cloud-release.yml` on `main` with `preflight_only=true`) to run the same input validation, offline kubeconfig gate, live inspection, stale tag guard, named `kubectl auth can-i` probes, and `--dry-run=server` for every Secret patch, Job create, and Deployment/StatefulSet patch without persisting changes. The workflow's `browser-smoke` job runs before `deploy` (and so also for a `preflight_only` dispatch): it drives the packaged console through [its journeys](cloud.md) in headless Chrome against a disposable local control plane, reads no production credential, and writes nothing outside the runner. Both workflows also set `LK_DEPLOY_VERIFY_SMTP=1`, so `preflight_only=true` / `dry_run=true` runs `notify_cloud_secret_change.sh <auth-json> --verify-connectivity` (TCP connect, strict TLS via `SMTP_SSL` or `STARTTLS`, `EHLO`, `AUTH`, `NOOP`, `QUIT` — never `MAIL FROM`, `RCPT TO`, or `DATA`) on the production runner with zero cluster mutations and zero sent emails, reporting only non-secret diagnostics (`scheme`, `port`, error class / SMTP code) on failure. On live runs where an alert is due, the same SMTP preflight runs before any Secret or Deployment is mutated. On normal live rollouts, `deploy-cloud-release.yml` sets `LK_DEPLOY_VERIFY_READYZ=1` so the run also verifies `https://<LEPTOSKIT_CLOUD_ORIGIN>/readyz` returns HTTP 200 after the workloads converge.

### Workers that end when they start

No worker has a probe that tells Kubernetes whether it works, so one that ends whenever it is started is ready each time it is looked at, and its rollout completes. The adapter looks for that itself:

- A preflight names every container of the live workloads that isn't running, or that has restarted, with when it last ended, its exit code and Kubernetes' reason. One that isn't running is a warning on the run. It changes nothing, so it also answers "why does nothing get built?" on a cluster nobody can reach.
- A rollout looks at the workers again after 20 seconds, and fails when one stopped or restarted.

A build or cluster worker leaves the error it ended with in `/dev/termination-log`, and both show it. The log is public: a worker's errors name paths, settings and the control plane's address, never a key. No other container's last words are shown.

`lk cloud operator workers` shows when each worker last asked the control plane for work, which also covers one that runs and can't reach it.

## Secrets and migration Job

Secret names and key names are discovered from `Deployment/leptoskit-cloud-control/control`:

- Control Secret (`LEPTOSKIT_CLOUD_AUTH_KEYS`, `LEPTOSKIT_CLOUD_VAULT_KEYS`, plus `smtp-url` and `mail-from`; platform default `control-secrets`).
- Hot object-storage Secret (`LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID`, `LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY`; platform default `object-storage`).

Only those discovered fields are merge-patched; unrelated keys are preserved, and `control-app` is explicitly refused. Plain-text SMTP env values, optional `secretKeyRef`s, or mismatched Secret references stop the rollout before mutation.

The cluster's own update runs the migration under the same name, and leaves `Job/control-migrate` behind suspended, with the release's image and settings, for the adapter to clone. Because a completed Kubernetes Job is immutable, the adapter clones live `Job/leptoskit-cloud-control/control-migrate` into `control-migrate-<release-sha-12>-<control-digest-12>` before patching any workload. It strips all server-defaulted metadata and controller fields (`status`, `spec.selector`, `spec.manualSelector`, `metadata.uid`, `resourceVersion`, `creationTimestamp`, `generation`, `managedFields`, `kubectl.kubernetes.io/last-applied-configuration`, `spec.template.metadata.creationTimestamp`, and `batch.kubernetes.io/controller-uid`, `batch.kubernetes.io/job-name`, `controller-uid`, `job-name` labels) so the API server assigns a fresh selector, while preserving operator annotations and the full pod/container `securityContext`, `automountServiceAccountToken`, env, volumes, placement, and resources.

Migration Jobs are resumable:

- An existing completed Job matching the exact release tag, SHA, digest, and control image is reused.
- An existing running Job for the same release is waited on without creating a duplicate.
- A failed or mismatched Job stops the rollout with the exact deletion command:

```sh
kubectl -n leptoskit-cloud-control get job control-migrate-<sha-12>-<digest-12>
kubectl -n leptoskit-cloud-control delete job control-migrate-<sha-12>-<digest-12>
```

## Conditional notifications

`crates/leptoskit_cloud_platform` adds `--notifications-namespace`, `--notifications-host`, and `--notifications-port` to `cluster-worker` (`Deployment` or `StatefulSet`) only when `workers.notifications_image` is configured. The adapter reads those live arguments:

- When absent: it makes no requests to `leptoskit-notifications`, does not require notifications RBAC, and logs `SKIP`.
- When present: `Deployment/<notifications-namespace>/hub` or `StatefulSet/<notifications-namespace>/hub` is required and rolled; a `403 Forbidden` or missing workload fails clearly before mutation.

## Namespaced RBAC and one-command access bootstrap

Two least-privilege manifests bind `User` `leptoskit-release` (replace the RoleBinding `subjects` if using an operator User, Group, or ServiceAccount) and cover both `Deployment` and scaled `StatefulSet` worker/hub workloads:

- Required: [`setup/scripts/cloud_release_rbac.yaml`](../../setup/scripts/cloud_release_rbac.yaml) (`leptoskit-cloud-control` and `kube-system`).
- Optional (apply only when notifications are configured): [`setup/scripts/cloud_release_rbac_notifications.yaml`](../../setup/scripts/cloud_release_rbac_notifications.yaml) (`leptoskit-notifications`).

To automate Secret discovery, RBAC substitution/application, mTLS client certificate & self-contained kubeconfig issuance, positive/negative `kubectl auth can-i` checks, optional 1Password `LeptosKit` vault population (`--push-1password`), and optional `LEPTOSKIT_DEPLOY_RUNNER` configuration (`--deploy-runner`) in one command from an admin shell:

```sh
bash setup/scripts/bootstrap_cloud_release_access.sh \
  --api-server https://YOUR-K8S-API:6443 \
  --push-1password \
  --import-cluster-keyrings
```

Manual RBAC apply remains supported:

```sh
kubectl apply --dry-run=server -f setup/scripts/cloud_release_rbac.yaml
kubectl apply -f setup/scripts/cloud_release_rbac.yaml

# Only when workers.notifications_image is configured:
kubectl apply -f setup/scripts/cloud_release_rbac_notifications.yaml
```

Key RBAC boundaries:

- **Named Secret `resourceNames`:** `get` and `patch` on `secrets` in `leptoskit-cloud-control` are restricted via `resourceNames: ["control-secrets", "object-storage"]`. If your platform config customizes `control_plane.secret_name` or `object_storage.credentials.name`, substitute those actual Secret names in `resourceNames` before applying (or let `bootstrap_cloud_release_access.sh` discover and substitute them automatically). The adapter runs named `kubectl auth can-i get secret/<name>` and `patch secret/<name>` probes before mutation and prints the exact names to substitute if denied. There is no `secrets/list` or `delete` grant anywhere, so CNPG's `control-app` and unrelated Secrets stay inaccessible.
- **Job-create warning:** `create` on `jobs` is granted only in `leptoskit-cloud-control`. Job creation permits submitting arbitrary pod templates, images, and commands subject to the namespace's Pod Security, ResourceQuota, and NetworkPolicy admission controls. Never grant `create jobs` in `kube-system` or other namespaces.
- **No delete permission:** failed migration Jobs require manual administrator inspection and deletion.

## Runtime secret sync and change notifications

To propagate changes to `LeptosKit/Runtime` in 1Password (such as updating `mail-from`, rotating `smtp-url` / S3 credentials, or adding keys to `auth-keys` / `vault-keys`) without cutting a new release:

- [`setup/scripts/sync_cloud_secrets.sh`](../../setup/scripts/sync_cloud_secrets.sh) validates all six runtime fields offline (including keyring format, non-overlap between `auth-keys` and `vault-keys`, TLS-enforced `smtp-url`, and valid `mail-from`), compares them against the live Secrets without printing any values, patches only Secrets whose target fields changed, stamps Kubernetes's opaque `metadata.resourceVersion` onto `Deployment/control` (`leptoskit.dev/control-secret-rv` and `leptoskit.dev/hot-s3-secret-rv`), waits for the rolling update, and verifies `/readyz`. It never modifies container images, never creates Jobs, and never writes secret values or secret hashes into annotations or logs.
- [`.github/workflows/sync-cloud-secrets.yml`](../../.github/workflows/sync-cloud-secrets.yml) runs `sync_cloud_secrets.sh` hourly (at minute 17) and on manual `workflow_dispatch` (with optional `dry_run: true`) on `refs/heads/main`, inside the `cloud-production` environment, sharing the `cloud-production` concurrency lock (`cancel-in-progress: false`) with `deploy-cloud-release.yml` so secret syncs never race with releases.
- `deploy_cloud_release.sh` stamps the same `resourceVersion` annotations on release rollouts and skips patching unchanged Secrets, so a same-release replay after a 1Password edit also rolls `Deployment/control` cleanly.
- **Change visibility and private TLS alerts:** Both `sync_cloud_secrets.sh` and `deploy_cloud_release.sh` compute the exact list of changed runtime env var names (`LEPTOSKIT_CLOUD_AUTH_KEYS`, `LEPTOSKIT_CLOUD_VAULT_KEYS`, `LEPTOSKIT_CLOUD_SMTP_URL`, `LEPTOSKIT_CLOUD_MAIL_FROM`, `LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID`, `LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY` — names only, never values or hashes). When any variable changes:
  1. The changed env var names and UTC timestamp are recorded on `Deployment/control` metadata annotations (`leptoskit.dev/last-secret-changed-env` and `leptoskit.dev/last-secret-sync-at`), in the GitHub Actions job summary (`$GITHUB_STEP_SUMMARY`), and in a workflow `::notice::`.
  2. When `LK_DEPLOY_NOTIFY_ON_CHANGE=1` (enabled on live runs of both workflows, disabled on dry-runs/preflights), [`setup/scripts/notify_cloud_secret_change.sh`](../../setup/scripts/notify_cloud_secret_change.sh) sends a private TLS-enforced SMTP alert email using the resolved `smtp-url` and `mail-from` (no extra secrets or public GitHub issues). The recipient comes from `LK_DEPLOY_ALERT_EMAIL` (repository variable `LEPTOSKIT_CLOUD_ALERT_EMAIL`) and falls back to `LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL` on `Deployment/control`. No email is sent on no-op runs.
  3. **Durable retry delivery and at-least-once semantics:** When live secret changes occur with notifications enabled, both scripts persist a pending-alert intent marker in metadata-only annotations on `Deployment/control` (`leptoskit.dev/pending-secret-alert-env` and `leptoskit.dev/pending-secret-alert-at`, using the existing `patch deployment/control` grant) **before** mutating any Secret, using a guarded read-union-retry JSON Patch (`--type=json`) so concurrent or pre-existing markers are never silently dropped. If the first Secret patch fails and the Secret is proven unchanged, only the marker written by that run is reverted/cleared (restoring any pre-existing pending marker via guarded JSON Patch); if a Secret was already mutated, the process crashed, or non-mutation cannot be proven, the pending marker remains for retry (a false pending alert is safer than a lost one). Markers are cleared only **after** `notify_cloud_secret_change.sh` succeeds, via a metadata-only guarded JSON Patch (`--type=json`, never touching `spec.template`, so zero pod restarts) that tests the exact pending env and timestamp values before removing them. Delivery is therefore at-least-once: a crash between a successful send and the clear may send a duplicate alert on retry, and a guarded-clear `409`/`422` conflict leaves a concurrently written newer marker intact and reports that a later run will deliver it, while RBAC or other clear failures fail loudly. If a run fails after persisting the marker or after Secret patching, a subsequent no-drift retry of either `deploy_cloud_release.sh` or `sync_cloud_secrets.sh` reads and allowlist-sanitizes the pending annotations, unions them with any new changes, delivers the alert, and clears the annotations without restarting pods. While the GitHub Actions workflows serialize automatically via the shared `cloud-production` concurrency lock (`cancel-in-progress: false`), operators invoking `deploy_cloud_release.sh` or `sync_cloud_secrets.sh` manually out-of-band must serialize runs as well. Note that Hetzner Cloud blocks outbound TCP 25 and 465 by default unless unblocked; `smtp://...:587?tls=required` (STARTTLS) avoids port 465 blocks and can be verified safely via `preflight_only=true` / `dry_run=true`.

## Failure semantics and replay

Rollouts verify `observedGeneration`, updated/ready/current/unavailable replica counts (and revision convergence for StatefulSets), pod phase, container readiness, pod images, and (for `control`) non-optional SMTP `secretKeyRef`s. On partial failure, the adapter reports the failing stage and leaves already-completed targets serving without performing a destructive rollback (migrations must be expand/contract compatible). Rerunning the same release reuses the completed migration Job and skips re-patching workloads that already match the target image, annotations, Secret `resourceVersion`s, and SMTP references.

## Immutable Cloud image reuse

[`.github/workflows/cloud-images.yml`](../../.github/workflows/cloud-images.yml) publishes the four multi-arch (`linux/amd64` + `linux/arm64`) Cloud images on every `push` to `main` and is also called by `publish.yml` during a release. To avoid repeating eight Docker builds when `publish.yml` releases a commit that `main` already built:

- [`setup/scripts/cloud_images_resolve_version.sh`](../../setup/scripts/cloud_images_resolve_version.sh) resolves `org.opencontainers.image.version` for `main` builds: when `SOURCE_REVISION` itself adds a valid committed Monochange release record whose sole canonical `vMAJOR.MINOR.PATCH` tag matches `[workspace.package].version` in `Cargo.toml`, the `main` build carries that exact `vMAJOR.MINOR.PATCH` version label; non-release commits carry `SOURCE_REVISION`.
- [`setup/scripts/cloud_images_find_reusable.sh`](../../setup/scripts/cloud_images_find_reusable.sh) discovers candidate digests strictly from non-expired immutable GitHub Actions artifacts (`leptoskit-cloud-{control,worker,builder,notifications}-digest`) owned by a completed trusted same-repo `cloud-images.yml` run on `main` (or prior `publish.yml` run) for the exact 40-char `SOURCE_REVISION`. Mutable tags (`:main`, `:<sha>`, `:vX.Y.Z`) are never queried to pick candidate digests.
- Each candidate is verified against GHCR strictly by immutable `@sha256:...` digest: raw manifest SHA-256 must match, mediaType must be a multi-platform OCI index or Docker manifest list, both `linux/amd64` and `linux/arm64` must be present, all four digests must be pairwise distinct, and both architectures' image configs must match exact `org.opencontainers.image.revision`, `org.opencontainers.image.source`, and allowed `org.opencontainers.image.version` labels.
- Any missing, expired, untrusted, or mismatched artifact cleanly falls back to building (`REQUIRE_REUSE=0` in `cloud-images.yml`); [`setup/scripts/cloud_images_publish_manifests.sh`](../../setup/scripts/cloud_images_publish_manifests.sh) consolidates tagging/merging and double-read digest pinning for all four images into one runner.

## Independent Cloud-only candidate deployment and audited rollback

To roll out a verified Cloud change on protected `main` without cutting a full 188-crate/CLI release, dispatch [`.github/workflows/deploy-cloud-candidate.yml`](../../.github/workflows/deploy-cloud-candidate.yml) manually from `refs/heads/main`. Existing stable release rollouts through `deploy-cloud-release.yml` and `cloud_release_preflight.sh` remain unchanged.

- **Manual-only, safe by default:** `deploy-cloud-candidate.yml` triggers only on `workflow_dispatch` (never automatically on push, PR, or schedule) and defaults `preflight_only: true` so an accidental default dispatch performs only dry-run and SMTP checks.
- **Provenance and ordering preflight:** [`setup/scripts/cloud_candidate_preflight.sh`](../../setup/scripts/cloud_candidate_preflight.sh) proves `candidate_sha` is on protected `origin/main` and `HEAD`, has a successful completed `ci.yml` run on `main`, has all four verified immutable multi-arch digests from trusted workflow provenance (`REQUIRE_REUSE=1`, never mutable tags; optional operator digest pins must supply all four and match provenance), and is a descendant of the newest public stable release unless an explicit audited rollback is requested. The `deploy` job repeats `--release-order-only` immediately before reading `OP_SERVICE_ACCOUNT_TOKEN`.
- **Browser smoke before credentials:** [`setup/scripts/cloud_candidate_browser_smoke.sh`](../../setup/scripts/cloud_candidate_browser_smoke.sh) pulls the exact immutable `leptoskit-cloud-control@sha256:...` digest (refusing mutable tags) and delegates directly to `crates/leptoskit_cloud_app/tests/console_image_browser.mjs` when present in the checkout, or runs the loopback headless-Chrome smoke in [`setup/scripts/cloud_candidate_browser_smoke.mjs`](../../setup/scripts/cloud_candidate_browser_smoke.mjs) (temp SQLite DB, zero production credentials) before the `deploy` job starts. The suite is taken from the image's own revision, so a console change on `main` since then can't fail it. A rollback always runs the loopback smoke, so nothing but a console that doesn't start holds it up.
- **Shared lock, human review, and release integrity:** `deploy-cloud-candidate.yml` runs inside the protected `cloud-production` environment and shares the `cloud-production` concurrency lock (`cancel-in-progress: false`) with `deploy-cloud-release.yml` and `sync-cloud-secrets.yml`. `deploy_cloud_release.sh` in `LK_DEPLOY_MODE=candidate` stamps `cloud-<sha12>` and `leptoskit.dev/deploy-channel: candidate`, proves forward git ancestry from the live cluster revision before mutating anything, and blocks stale stable releases from overwriting a newer live Cloud candidate.
- **Audited rollback:** Pass `rollback=true` with `expected_live_revision` (Compare-And-Swap against live `Deployment/control` `leptoskit.dev/revision`) and a single-line `rollback_reason` (<= 200 chars). Rollback is permitted only in `LK_DEPLOY_MODE=candidate`, records `leptoskit.dev/rollback-from-revision`, `leptoskit.dev/rollback-reason`, and `leptoskit.dev/rollback-at` on `Deployment/control`, preserves canonical `vMAJOR.MINOR.PATCH` when rolling back to a verified public stable release commit, and replays idempotently on partial failure.

## Tests and limits

Run the offline regression suites:

```sh
setup/scripts/release_cloud_test.sh
setup/scripts/deploy_cloud_release_test.sh
setup/scripts/tests/test_cloud_release.sh
setup/scripts/tests/test_cloud_images_reuse.sh
setup/scripts/tests/test_cloud_candidate_deploy.sh
setup/scripts/tests/test_bootstrap_cloud_release_access.sh
setup/scripts/tests/test_sync_cloud_secrets.sh
```

Limits: the checked-in suites do not contact a live production cluster, push or pull real OCI images, or exercise a live 1Password account. Verify a real cluster's first rollout with `preflight_only=true` (`LK_DEPLOY_PREFLIGHT=1`) before applying and confirm real sign-in mail delivery afterward.
