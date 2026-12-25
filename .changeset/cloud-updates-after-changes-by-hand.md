---
"leptoskit_cloud_platform": minor
---

# Update a cloud that was changed by hand

A release now removes what a control plane, worker or hub was given by hand, such as a second container, instead of running the old parts beside the new. What should stay goes into the platform declaration, which has settings for it: `ssh_cidrs` for an administrator whose address changes, `[registry] frozen` for a Zot with logins of its own, `[control_plane] backup_secret` for a separate backup key, and `[addons] cloudflare_api_secret` can be left out behind a tunnel that ends TLS at the edge.
