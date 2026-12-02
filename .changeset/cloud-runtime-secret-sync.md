---
"release": patch
---

# Sync 1Password runtime secrets into Cloud production

- Added `setup/scripts/sync_cloud_secrets.sh` and `.github/workflows/sync-cloud-secrets.yml` to synchronize `LeptosKit/Runtime` fields (`auth-keys`, `vault-keys`, `s3-access-key-id`, `s3-secret-access-key`, `smtp-url`, `mail-from`) from 1Password into the production Cloud Secrets hourly and on manual dispatch from `main`.
- Uses opaque Kubernetes Secret `metadata.resourceVersion` annotations (`leptoskit.dev/control-secret-rv`, `leptoskit.dev/hot-s3-secret-rv`) instead of secret values or hashes so `Deployment/control` performs a rolling update only when a Secret actually changes, verified against `/readyz`.
- Shares the `cloud-production` environment and `cloud-production` concurrency lock (`cancel-in-progress: false`) with `deploy-cloud-release.yml`, validates runtime value formats offline before touching the cluster, and never modifies container images or creates migration Jobs.
- Updated `setup/scripts/deploy_cloud_release.sh` to share the same diff-before-patch and `resourceVersion` annotation contract.
- Added exact changed env var reporting (`leptoskit.dev/last-secret-changed-env`, `leptoskit.dev/last-secret-sync-at`, `$GITHUB_STEP_SUMMARY`, and `::notice::`) plus private strict-TLS SMTP alert emails (`setup/scripts/notify_cloud_secret_change.py`) on both secret syncs and release rollouts whenever any runtime env var changes (zero emails on no-op runs, zero secret values or hashes logged).
