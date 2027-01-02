---
"leptoskit_cloud_platform": patch
---

# Remove the network rule the control plane's own replaced

The control plane's namespace has its own network rules now, but rules add up, and the one they replaced stayed on every cluster that already had it. Any platform pod could still reach the control plane's database there. `up` and `update` now delete `leptoskit-cloud-control/platform-ingress` once the new rules are applied, and `verify` fails while it is still there.

`update` also adds the addresses Kubernetes really answers on to what the cluster worker may reach. A server that was set up by hand can answer on another address than the declared one, and the new outbound rule would have cut the worker off from its cluster.
