---
"leptoskit_cli": minor
"solana_kit_leptoskit": minor
---

# Solana wallet integration for LeptosKit apps

`solana_kit_leptoskit` now lives in the LeptosKit workspace. The adapter offers an Android Mobile Wallet Adapter connection, a local signing session on supported native hosts, browser wallet controls, and host-routed Solana RPC and REST transports.

The Android generator lets a selected runtime plugin list direct Cargo dependency aliases in `android-source-dependencies`. It copies those dependencies' Kotlin alongside the plugin. The Solana plugin uses this to register its LeptosKit bridge wrapper while sharing wallet discovery, launch, and entropy with Solana Kit.
