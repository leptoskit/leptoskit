---
leptoskit_codepush: minor
leptoskit_cloud: patch
leptoskit_cloud_app: patch
leptoskit_cloud_runtime: minor
leptoskit_cloud_worker: patch
---

# CodePush caching and Cloud bandwidth and scrape perf

Cuts bandwidth, round-trips, redundant I/O, and database query fan-out across CodePush update delivery and LeptosKit Cloud control plane, console, runtime, and worker components:

- **`leptoskit_codepush`**: Switches `index.json` to compact JSON with strong SHA-256 `ETag` / `If-None-Match` `304 Not Modified` responses, precompressed `.br`/`.gz` serving, and isolated metadata-poll vs binary-download concurrency limits; adds conditional `304` polling, persistent `ureq::Agent` reuse, bounded gzip decoding, `(len, mtime)` verified-bundle poll caching, and single-pass verification on clients; advertises `delta_bases` to skip wasted 404 delta probes, caches `ReleaseStore` metadata in memory, and uses `Bucket::head` for publish deduplication.
- **`leptoskit_cloud` and `leptoskit_cloud_app`**: Mounts `leptoskit_axum::compression_layer()` on the control-plane and console SSR routers, enables `reqwest` Brotli/Gzip decompression, gzip-compresses S3 log chunks with backward-compatible magic-byte decoding and 16-way concurrent S3 `PUT`/`GET`/`DELETE`, replaces N+1 queries across operator/token/billing/cluster endpoints with batched `in_list` lookups and aggregate/projected archive totals, and adds `ETag`/`304`/`Cache-Control` caching to `/.well-known/leptoskit-cloud` and OCI manifest responses.
- **`leptoskit_cloud_runtime` and `leptoskit_cloud_worker`**: Adds tick-scoped singleflight Prometheus and kubelet scrape caching so cluster-wide metrics are fetched and parsed once per tick instead of once per environment, parallelizes K8s `observe_inner` `LIST` calls and pod log reads while reusing observed pods, enables `reqwest` Brotli/Gzip decompression, and parallelizes S3 backup inspection and pruning.
