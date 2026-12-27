---
"leptoskit_cli": minor
---

# Submit a verified APK for Solana dApp Store review

Run `lk publish solana-artifact --preflight` to verify the Android build, its dedicated signing certificate and disabled CodePush offline. On Unix, `--submit` requires explicit spending and release approvals, persistent private state and a protected executable digest for `solana-kit-publisher` 0.1.5 built from `4dea5e9f7c72e028e1b609fb17b89223163dbb4d`. Approval makes the release public immediately. Use `--submit --resume` only after an acknowledged interruption.
