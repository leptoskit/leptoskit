---
"leptoskit_cloud": minor
"leptoskit_cloud_app": minor
"leptoskit_cli": minor
---

# Add Solana Subscriptions billing to LeptosKit Cloud

Adds dual-provider Stripe and on-chain Solana Subscriptions billing (`pina-rs/solana_kit` SPL Token / Token-2022 recurring delegation) so humans and autonomous AI agents holding a `billing`-scoped API token can self-fund paid cloud plans without a browser or Stripe checkout.

- **Wire protocol & RPC verifier (`leptoskit_cloud`):** adds wasm-safe `solana` PDA derivation, binary account/instruction codecs, schedule math, legacy transaction compilation, and server-side JSON-RPC verification (`solana_subscription_prepare`, `solana_subscription_verify`, `solana_subscription_cancel_prepare`, `solana_subscription_resume_prepare`), backed by additive `billing_accounts` SQLite and Postgres migrations, the `manage_crypto_billing` permission, mutual exclusion with active Stripe subscriptions, and batched sweeper sync with automatic downgrade suspension and upgrade auto-resume.
- **Control-plane config & console (`leptoskit_cloud_app`):** adds `LEPTOSKIT_CLOUD_SOLANA_*` environment validation with secret redaction and updates `/<org>/settings/billing` to display active Solana Subscriptions and CLI commands without showing the Stripe portal.
- **Autonomous CLI (`leptoskit_cli`):** adds `lk cloud billing status` and `lk cloud billing solana {prepare,verify,cancel,resume}` with `--json` and optional `--keypair <path> --submit` local Ed25519 signing and JSON-RPC broadcast.
