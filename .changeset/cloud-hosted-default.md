---
leptoskit_cli: patch
---

# Log in to LeptosKit Cloud without a URL

`lk cloud` commands now default to the hosted control plane at `https://cloud.leptoskit.dev`. `--url` still wins over `LEPTOSKIT_CLOUD_URL`, which wins over `[cloud].url`, and an invalid override is rejected before any request. Credentials stay scoped to each normalized origin, so a self-hosted sign-in never mixes with the hosted one.
