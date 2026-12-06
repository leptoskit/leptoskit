---
"leptoskit_config": minor
"leptoskit_rpc": minor
---

Add optional LKW v1 binary columnar wire transport (`application/vnd.leptoskit.wire.v1`) alongside JSON in `[rpc]` (`transports = ["json", "wire"]`, `default_transport = "json" | "wire"`), with automatic content negotiation, smart Auto-LZ4 default compression (`compress=none` / `compress=deflate` hints), zero-copy `bytes::Bytes` request/response paths on Axum and Rust clients, `LEPTOSKIT_RPC_DEFAULT_TRANSPORT` client default support, updated JSON config schemas, and live Axum HTTP/1.1 throughput benchmarks.
