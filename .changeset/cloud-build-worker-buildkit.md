---
"leptoskit_cloud_worker": minor
---

# Keep build caches and update the build worker's BuildKit

The build worker image includes everything rootless BuildKit needs to run a build, and moves from BuildKit 0.19.0 to 0.35.2. The built-in builder now keeps each project's own BuildKit state between its builds, so a source change no longer recompiles every dependency. `--build-cache-max-mib` limits it.

A Dockerfile's `# syntax=` line may name only `docker/dockerfile`. Processes a build leaves running are ended before the next job starts.
