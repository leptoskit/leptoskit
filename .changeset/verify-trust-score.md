---
"leptoskit_codepush": minor
"leptoskit_axum": minor
"leptoskit_cloud": minor
"leptoskit_cli": minor
---

# Add Trust Score (`lk verify score`), endpoints, and MCP tool

Added a deterministic, fail-closed, anti-gaming 100-point Trust Score (`TrustScoreMachine` and `TrustScoreReport`) across four pillars (Codebase Auditability & Honesty, Verifiable Routes/Contracts/Hardening, Reproducible Supply Chain & Transparency, and Deployment & Runtime Attestation) with major boosts for verifiable routes and `LeptosKit` Cloud `[cloud.verify]` deployments:

- `leptoskit_codepush::verify::trust_score`: `wasm32`-compatible `TrustScoreMachine`, 100-point rubric, anti-gaming penalties/caps (`capability_mismatch`, `response_cloaking`, live verification failure, inflated remote `trust-score.json`), and prioritized `UpgradeRecommendation` steps.
- `leptoskit_axum::verification`: `VerificationAssets::with_trust_score` / `.with_trust_score_file` serving `/.well-known/leptoskit/trust-score.json` tagged `self_reported`.
- `leptoskit_cloud::server::verify`: `CloudWitnessService::set_origin_trust_score` and edge-owned `/.well-known/leptoskit/trust-score.json` tagged `platform_witnessed`.
- `leptoskit_cli`: `lk verify score [PATH]` (offline + live `--origin`, `--cloud-witness-key`, `--write-artifact`, `--min-score`, `--json`) and `verify_trust_score` in `lk mcp`.
