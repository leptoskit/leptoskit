---
"leptoskit_cloud": patch
---

# Waking routes only held domains and reports lost secrets

Waking a hibernated environment used to replay its live release's recorded spec untouched: a custom domain detached while the environment was asleep went back on the cluster, and the detach never completed — the hostname kept answering from the edge and stayed claimed until the next normal deploy. A resume release now routes only the hostnames the environment still holds, and once applied it finishes the detach, freeing the hostname. A wake whose live release names a secret the environment no longer has now answers `secret_missing` and keeps the environment suspended, instead of reporting a successful wake while nothing runs to serve it.
