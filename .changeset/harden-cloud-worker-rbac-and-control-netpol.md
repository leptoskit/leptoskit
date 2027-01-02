---
"leptoskit_cloud_runtime": patch
"leptoskit_cloud_platform": patch
---

# Harden cloud worker RBAC and control-plane isolation

Removes cluster-wide Kubernetes `Secret` read (`list`/`get`/`watch`) permissions from the cluster worker and isolates the control-plane namespace with scoped ingress and worker egress network policies.

- Splits `"secrets"` in `leptoskit_cloud_runtime::kubernetes::worker_rbac` into a write-only rule (`create`, `patch`, `delete`) with no `get`, `list`, or `watch` verbs, and rewrites `Cluster::prune` to delete stale `<process>-secrets` and unused fixed secrets (`db-credentials`, `postgres-ca`, `image-pull`) deterministically without listing Secrets.
- Adds `100.64.0.0/10` and `0.0.0.0/8` (and the remaining non-public IPv4 ranges checked by `is_public_cidr`) to `ClusterProfile::platform_defaults().blocked_egress_cidrs`.
- Removes `leptoskit-cloud-control` from the shared `platform-ingress` mutual-ingress peer group in `leptoskit_cloud_platform`, replacing it with `default-deny-ingress`, scoped `control-ingress` (TCP 8080), `relay-ingress` (TCP 8080), `control-db-ingress` (CNPG Postgres TCP 5432/8000/9127), `kube-system/control-dns`, and an explicit `kube-system/cluster-worker-egress` `NetworkPolicy`.
- Updates `leptoskit-cloud-platform verify` to enforce write-only `secrets` verbs on `ClusterRole/leptoskit-cloud-runtime` and check the new control-plane and worker network policies.
