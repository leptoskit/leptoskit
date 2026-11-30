---
"leptoskit_auth": minor
"leptoskit_cloud_app": minor
"leptoskit_native": patch
---

# Add invite redemption and 1-click Solana wallet billing

Adds the invite-only redemption flow and 1-click Wallet Standard Solana subscription management to the LeptosKit Cloud console, along with semantic element hydration regression tests.

- **Invite-only redemption screen (`leptoskit_cloud_app`):** gates signed-in accounts with `whoami.admitted == false` to `/invitations` across `/`, `/welcome`, and console routes, offering an accessible invite-code form backed by `redeem_cloud_invite`, clear error reporting, a `lk cloud invite redeem <code>` CLI hint, and a sign-out escape hatch.
- **Browser Wallet Standard Solana transactions (`leptoskit_auth`, `leptoskit_cloud_app`):** exposes `connect_wallet`, `sign_and_send_solana_transaction`, `broadcast_signed_solana_transaction`, `SignedTransaction`, and `solana_chain_id` on `leptoskit_auth::client` using Wallet Standard `standard:connect`, `solana:signAndSendTransaction`, and `solana:signTransaction` fallback in pure Rust/Wasm, and wires 1-click subscribe, cancel, and resume controls on `/<org>/settings/billing` alongside CLI instructions.
- **Semantic element hydration tests (`leptoskit_native`):** audits the web renderer to confirm zero tachys `custom()` elements remain and adds regression coverage for every semantic `Tag` variant and labelled form inputs across reactive rebuilds.
