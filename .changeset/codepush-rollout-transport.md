---
"leptoskit_cli": minor
"leptoskit_codepush": minor
---

# Publish a signed rollout without replacing the release

Use `lk codepush rollout` to pause, resume, expand or withdraw the latest release and set security deadlines. Publish and pull keep the signed policy with its release in one index. Rust hosts can fetch both with `CodePushClient::latest_with_rollout` even when the release is already installed. Legacy checks refuse governed indexes.
