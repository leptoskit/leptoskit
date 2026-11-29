---
"leptoskit_cloud": minor
"leptoskit_cloud_platform": minor
"leptoskit_cloud_worker": minor
---

# Add multi-cluster scaling profiles and build isolation

Adds multi-cluster placement controls, configurable high-density platform scaling profiles, and build worker sandboxing, remote caching, and static web asset offload across LeptosKit Cloud:

- **`leptoskit_cloud`:** `ClusterFacts` adds backwards-compatible `max_environments`, `cpu_capacity_millis`, `memory_capacity_mib`, `draining`, `weight` (default `100`, `1..=10_000`), and `ingress_domain` with validation and audit summaries. `choose_cluster` skips draining and full clusters (`placed >= max_environments`) and distributes new environments by exact weighted utilization (ties to oldest `created_at`), while existing placements on draining/full clusters continue deploying. `WebAssets` adds a backwards-compatible `Offloaded` variant for content-hashed static asset manifests.
- **`leptoskit_cloud_platform`:** Adds optional `[scaling]` (`invite_only`, `control_plane_db_max_connections`, `hibernation_after_days`, `traefik_daemonset`, `traefik_replicas`, `cloudflared_{replicas,memory_mib,cpu_millis}`, `keda_interceptor_{replicas,max_replicas}`, `cluster_worker_{replicas,concurrency}`, `build_worker_replicas`, `build_sandbox_profile`, `notifications_shards`, `sysctl_tuning`) and `[edge].multi_cluster` while leaving baseline `launch.toml`/`growth.toml` manifests unchanged when omitted. Replaces the hardcoded 240-node cluster ceiling with dynamic capacity derived from `private_cidr` (`/24` -> 240, `/20` -> 4,080, `/16` -> 65,520), emits `/etc/sysctl.d/99-leptoskit-scale.conf` when `sysctl_tuning = true`, and adds `examples/scale-1m.toml`.
- **`leptoskit_cloud_worker`:** `build-app` adds `--sandbox-runner` (`LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`) for direct non-shell execution under an external sandbox/microVM wrapper, remote OCI registry and S3/R2 `BuildKit` cache flags (`--cache-registry-ref`, `--cache-s3-{bucket,endpoint,region}`), and symlink-safe deterministic SHA-256 static web asset discovery/staging (`--web-assets-dir`, `--web-assets-staging-dir`, `--web-assets-prefix`).
