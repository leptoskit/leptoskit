---
"leptoskit_cli": patch
"leptoskit_cloud_worker": patch
"leptoskit_cloud_runtime": patch
---

# Apps without a Dockerfile go live on Cloud again

With `lk` 0.5.2, an app without a Dockerfile of its own was built on LeptosKit Cloud but never started. The generated Dockerfile ended with `USER app`, and Kubernetes can't tell from a name that a container doesn't run as root. It ends with the user's number now. Cloud also writes that number for you when a Dockerfile creates its user with one, so a Dockerfile you generated earlier works as it is.

An image that runs as root, or names a user Cloud can't look up, fails its deployment at once and says what to change. It had waited ten minutes first.

`lk cloud deploy` prints each line of the build log once. While a release rolled out, it printed the last page again every two seconds.
