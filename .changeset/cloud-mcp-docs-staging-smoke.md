---
"leptoskit_cli": minor
"leptoskit_cloud": minor
---

# Add env wake, cloud MCP tools, docs, and staging smoke

Adds `lk cloud env wake`, seven new AI-agent cloud MCP tools, updated public cloud docs and agent skill, and an end-to-end PostgreSQL 16 staging smoke harness.

- **CLI `env wake` (`leptoskit_cli`):** adds `lk cloud env wake [name]` (defaulting to `-e / --environment` or `production`) backed by `Client::wake_environment`, returning structured `WakeResult` JSON or sanitized human-readable output.
- **Cloud MCP tools (`leptoskit_cli`):** adds `cloud_invite_redeem`, `cloud_env_wake`, `cloud_billing_status`, `cloud_billing_solana_prepare`, `cloud_billing_solana_verify`, `cloud_billing_solana_cancel_prepare`, and `cloud_billing_solana_resume_prepare` (13 cloud/DB MCP tools total) while strictly disallowing `url`, `rpc_url`, private keys, keypair file paths, and direct transaction signing over MCP.
- **Public docs & agent skill:** updates `.templates/cloud.t.md`, `docs/src/guide/41-leptoskit-cloud.md`, `skills/leptoskit/SKILL.md`, and `docs/agents/cloud.md` with invite-only clouds, Stripe & Solana Subscriptions billing, dedicated Postgres tiers/backups/hibernation, all 13 MCP cloud tools, and synced `mdt` template blocks.
- **Staging smoke harness (`leptoskit_cloud`):** adds `tests/staging_smoke.rs` exercising invite-only admission, managed Postgres deploy + batched DB/egress/compute/storage metering, idle hibernation + `wake_environment`, and Solana Subscriptions + metered overages + idempotent collection against real PostgreSQL 16, plus an opt-in live Solana devnet staging test.
