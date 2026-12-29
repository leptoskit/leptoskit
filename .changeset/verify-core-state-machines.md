---
"leptoskit_config": minor
"leptoskit_codepush": minor
"leptoskit_cli": minor
---

# Declarative `[verify]` configuration, explicit verification state machines, and Deployment Policy v3

Added `[verify]` and `[verify.capabilities]` configuration in `leptoskit.toml` alongside `[lint] auditability` anti-obfuscation rule knobs so projects declare their repository, trusted deployment keys, transparency log, tracking posture, egress allowlist, and secret purposes in one place.

Added `leptoskit_codepush::verify` with reusable, `wasm32`-compatible DSSE signing, RFC 6962 Merkle transparency log inclusion and consistency proofs with an anti-equivocation monitor, canonical frontend asset and capability manifests with SHA-384 SRI, and an explicit observable `VerificationMachine` state machine deriving `TrustLevel` strictly from verified claims.

Upgraded `lk verify deployment` to support Deployment Policy v3 (binding frontend asset trees, API specs, capability manifests, and transparency checkpoints) with `--json` state-machine output, added `lk verify init`, and allowed `lk verify build` to derive recipes automatically from `[verify]` in `leptoskit.toml`.
