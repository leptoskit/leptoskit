---
"leptoskit_cloud": patch
"leptoskit_cloud_app": patch
---

# Show app users and organisations as optional when `auth-platform` is off

The Cloud console's App users and App orgs pages and the overview's App users card now explain how to turn on `[auth]` and `leptoskit`'s `auth-platform` feature when a hosted app's live release doesn't take the cloud's calls, instead of showing a red load error. The app keeps running normally, and the pages show no user or organisation controls until the feature is enabled.

Genuine authorization failures, outages and empty lists stay visible, and the control plane keeps them distinct from `platform_unavailable`.
