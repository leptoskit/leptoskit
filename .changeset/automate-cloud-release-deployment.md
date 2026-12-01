---
"leptoskit_cloud_platform": patch
"release": patch
---

# Automate Cloud platform provisioning, StatefulSet rollouts, and release access setup

- `leptoskit-cloud-platform up` now runs OpenTofu inside each generated `<out>/<region>/<cluster>` directory (where `main.tf.json` is written), resolves Hetzner Cloud public IPs from `tofu output -json`, transfers each generated `<region>/<cluster>/<node>.sh` script over SSH, and waits on the generated workload kind (`Deployment` or `StatefulSet`) for `cluster-worker` and optional `build-worker`.
- `setup/scripts/deploy_cloud_release.sh` and the namespaced RBAC manifests (`cloud_release_rbac.yaml`, `cloud_release_rbac_notifications.yaml`) now auto-detect and roll both `Deployment` and scaled `StatefulSet` workloads for `cluster-worker`, `build-worker`, and the notifications `hub`, and support automatic post-rollout `https://<LEPTOSKIT_CLOUD_ORIGIN>/readyz` verification (`LK_DEPLOY_VERIFY_READYZ=1`).
- `.github/workflows/deploy-cloud-release.yml` now verifies `/readyz` on live production rollouts and exposes a `preflight_only` workflow dispatch input (`LK_DEPLOY_PREFLIGHT=1`) for server-side dry-runs on the deployment runner.
- Added `setup/scripts/bootstrap_cloud_release_access.sh` to automate one-time workload/Secret discovery, RBAC application, mTLS client certificate and self-contained kubeconfig issuance, positive/negative `kubectl auth can-i` checks, optional 1Password `LeptosKit` vault population, and optional `LEPTOSKIT_DEPLOY_RUNNER` configuration.
