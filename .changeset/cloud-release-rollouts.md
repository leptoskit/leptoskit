---
"leptoskit_cloud_runtime": minor
---

# Start apps faster and keep failed releases serving

Every process now has a startup probe that asks once a second for up to five minutes. Releases, and apps that wake from sleep, take traffic as soon as they answer instead of after a fixed five-second delay, and a server that runs a long migration at start-up is no longer restarted by its liveness probe halfway through.

A release now removes the processes, routes, services and secrets it no longer names only once it is ready, so a release that never becomes ready leaves the version before it whole. A rollout also carries on when the Kubernetes API stops answering for a moment.
