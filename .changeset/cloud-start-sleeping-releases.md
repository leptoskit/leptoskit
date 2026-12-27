---
"leptoskit_cloud_runtime": minor
---

# Start a sleeping app before its release goes live

A release to an app that sleeps when idle now starts it once and waits until it is ready, then lets it sleep again. Before, a sleeping app's release went live without ever running, and a version that couldn't start failed its first visitor. It now fails the deployment, with the reason.
