---
leptoskit_cli: patch
---

Overhaul full-stack verification documentation and the embedded `lk skill` references based on blind agent evaluations:

- Align every `lk verify` CLI command (`init`, `build`, `reproduce`, `sign` Policy v3, `live`, `audit`, `guest-build`), `TrackingPolicy` enum values (`snake_case`), and all 13 lint rules across `docs/src/guide/` and `skills/leptoskit/` (synced into `crates/leptoskit_cli/skill/`).
- Document `[cloud.verify]` in `41-leptoskit-cloud.md`, `03-configuration.md`, `30-verifying-releases.md`, `SKILL.md`, and `cloud-and-infra.md` as the expected and recommended production setup on LeptosKit Cloud (opt-in, `enabled = false` by default).
- Document compiling Axum `verification_router`, `strict_csp_layer`, `ReceiptSigner`, `ShellOptions::integrity_map`, Policy v3 JSON, desktop provenance/`PluginPolicy` enforcement, browser extension origin verification, and exact `lk mcp` verification tool schemas.
