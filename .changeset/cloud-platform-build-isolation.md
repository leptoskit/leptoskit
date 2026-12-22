---
"leptoskit_cloud_platform": minor
---

# Limit what Cloud builds can reach

Build workers get an egress `NetworkPolicy`: DNS, the registry, a control plane in the same cluster, and the internet outside the cluster's private and link-local ranges.

Build workers that use the `rootless-buildkit` profile run without an AppArmor profile, and the nodes they run on allow unprivileged user namespaces, both of which rootless BuildKit needs on Ubuntu 24.04. Run the generated bootstrap script again on existing build nodes.
