---
"leptoskit_cloud_platform": minor
"leptoskit_cloud_worker": patch
---

# Have a release update the whole Cloud cluster

A release can now bring a LeptosKit Cloud cluster its settings, chart versions and node setup along with its images, so nothing is left to apply by hand. Add `[updates]` to the platform's configuration and run `leptoskit-cloud-platform up` once. From then on, `setup/scripts/release_cloud.sh`, which the deploy workflows run, has the cluster update itself before it rolls the images out.

- **What a release may do:** start a copy of a Job template the cluster keeps, and say which release it wants. The access that changes the cluster never leaves it.
- **What happens first:** the cluster tries every setting without applying it, and looks for the Secrets it needs. If something is refused or missing, nothing changes.
- **When something goes wrong:** a workload that doesn't become ready goes back to what it ran before, and a node whose setup fails gets its files back.
- **Private images:** `image_pull_secret` names the Secret that pulls them.
- **Versions:** the ones in `[addons]` can be left out, and then follow the release.

It also fixes clusters set up from generated files:

- `up` waits for the resources a chart brings, where it stopped on a new cluster before.
- Traefik's chart accepts its values, and the connection pooler its pods.
- The control plane trusts its database's certificate and gets its mail settings.
- The workers and the notifications hub can write their state.
- A node's setup no longer stops at the check of its SSH settings after a restart.

`UpOptions` has a new field, `declaration`: the text of the configuration.
