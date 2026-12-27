---
"leptoskit_cloud": minor
---

# Put the live version back after a failed release

A release that never becomes ready is now followed by one that applies the live deployment again. Before, the failed version stayed the one the cluster was told to run, so an app that slept and woke, or whose pod moved to another node, came back on it, and an app with a volume stayed down until the next deployment.
