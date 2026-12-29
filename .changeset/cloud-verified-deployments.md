---
leptoskit_config: minor
leptoskit_cloud: minor
leptoskit_cloud_runtime: minor
leptoskit_cloud_worker: minor
---

Add platform-witnessed verifiable deployments for LeptosKit Cloud. These are the parts: LeptosKit Cloud accepts `[cloud.verify]` but does not act on it yet, so a deploy ignores the settings:

- `[cloud.verify]` configuration (`enabled`, `mode`, `repository`, `require_reproducible`, public-only `egress_allowlist`, `transparency_log`) with regenerated JSON schemas.
- `CloudAttestation`, `VerificationBundle`, and explicit fail-closed `CloudVerificationMachine` in `leptoskit_cloud::verify`, plus edge-owned `CloudWitnessService` and `/.well-known/leptoskit/*` witness/transparency Axum routes in `leptoskit_cloud::server::verify`.
- Signed in-toto SLSA v1 provenance generation and `--verified` / `--witness-key-file` worker build mode in `leptoskit_cloud_worker`.
- Egress CIDR allowlist `NetworkPolicy` enforcement (`allow-egress-allowlist`) and digest-pinned `verified_release_admission_policy` in `leptoskit_cloud_runtime`.
