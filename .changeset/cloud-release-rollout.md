---
"release": patch
---

# Add Cloud Kubernetes release rollout adapter and RBAC

Add `setup/scripts/deploy_cloud_release.sh` to roll existing LeptosKit Cloud installations onto a pinned release digest set, together with least-privilege namespaced RBAC manifests (`setup/scripts/cloud_release_rbac.yaml` and optional `setup/scripts/cloud_release_rbac_notifications.yaml`), operator documentation (`docs/agents/cloud-release-rollouts.md`), and an offline regression suite (`setup/scripts/deploy_cloud_release_test.sh`).

The adapter validates raw kubeconfigs offline via `kubectl config view --raw -o json` and `jq`, guards against stale releases via `leptoskit.dev/release`, discovers live image repositories without hardcoding a registry root, restricts Secret access to discovered `resourceNames`, conditionally handles the notifications hub from `cluster-worker` arguments, strips server-defaulted fields when cloning `Job/control-migrate`, and supports `LK_DEPLOY_PREFLIGHT=1` server-side dry runs.
