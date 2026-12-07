# LK Pod wire format evaluation

Decision record for issue [#791](https://github.com/leptoskit/leptoskit/issues/791): evaluating whether the parked LK Pod binary TLV codec from closed PR [#790](https://github.com/leptoskit/leptoskit/pull/790) should be offered beside JSON, replace JSON, or remain retired.

## Decision

**Keep LK Pod retired. JSON (`serde_json`) remains the sole RPC wire transport.**

- `[rpc] default_transport` stays `"json"`.
- Requests advertising the retired `application/vnd.leptoskit.rpc.v1+bin` media type continue to be rejected (`crates/leptoskit_rpc/src/wire.rs`, covered by `crates/leptoskit_rpc/tests/operations.rs::pod_content_type_is_rejected`).
- Neither the custom codec crates (`crates/leptoskit_pod`, `crates/leptoskit_pod_macros`) nor the six handwritten language runtimes from PR #790 will be merged onto `main`.

## Evidence reviewed

| Artifact                                                                    | Snapshot                                                                                                                                                                                                                                                                                                                                         |
| --------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Parked PR [#790](https://github.com/leptoskit/leptoskit/pull/790)           | Closed on 2026-11-15 without merge; **142 changed files**, **+7,878 / -163 lines** spanning `crates/leptoskit_pod` (21 files), `crates/leptoskit_pod_macros` (4 files), `packages/leptoskit-pod-{dart,go,kotlin}` plus TypeScript, Swift, and Python runtimes, conformance vectors, Kani harnesses, mutation tests, and the `coverage:pod` gate. |
| Shipped JSON wire ([#695](https://github.com/leptoskit/leptoskit/pull/695)) | Active on `POST /rpc/<name>` with ambient `rpc::cx()` / `rpc::mutation_cx()`, OpenAPI 3.1 export, and typed SDK generation (`leptoskit rpc generate`) for TypeScript, Python, Go, Rust, Dart, and CLI clients using each target language's built-in JSON parser.                                                                                 |

## Evaluation against the four questions in #791

### 1. Performance against the JSON serde wire

- For typical web, mobile, and desktop RPC calls (0.2–20 KiB payloads over HTTPS with brotli/gzip compression), serialization accounts for a small fraction of end-to-end request time compared with TLS/network RTT, authentication and session resolution, database round-trips, and policy checks.
- Binary TLV primarily saves CPU and wire bytes on high-frequency binary/numeric streams or very large repeated records. Those workloads are better served by dedicated binary/streaming endpoints than by replacing or duplicating the general RPC transport.
- Because PR #790 was never mounted on an active RPC route, adopting it speculatively would pay guaranteed complexity costs upfront for an unmeasured latency gain.

### 2. Maintenance cost of six runtimes, conformance vectors, and `coverage:pod`

- Carrying a bespoke wire format across **six non-Rust ecosystems** (TypeScript, Swift, Kotlin, Go, Dart, Python) plus Rust proc-macros multiplies every wire evolution, bug fix, or security hardening across seven implementations and a shared conformance test matrix.
- The `coverage:pod` CI gate and multi-language toolchain setup add permanent CI time and contributor friction across every repository change touching RPC types.
- By contrast, JSON is native to browsers, every target language's standard library, HTTP proxies, `curl`, browser DevTools, and OpenAPI 3.1 tooling — keeping generated SDKs small, zero-dependency where possible, and directly debuggable.

### 3. Whether Kani proofs and mutation tests earn their keep

- Parsing untrusted binary length-prefixed frames from the public internet requires strict bounds checking, recursion/allocation limits, and cross-implementation agreement; Kani harnesses and mutation tests _do_ earn their keep **if** the project owns a custom binary parser.
- However, needing formal verification and mutation testing just to achieve baseline parser safety underscores the cost of maintaining a custom binary wire format when `serde_json` and platform JSON parsers already carry decades of fuzzing and hardening outside this repository.

### 4. Offer beside JSON, replace JSON, or stay unused?

- **Replace JSON**: Rejected — breaks browser/DevTools inspectability, OpenAPI interop, and simple HTTP clients.
- **Offer beside JSON**: Rejected — supporting two wire formats simultaneously forces every RPC feature (streaming, live queries, error envelopes, SDK generators, backwards-compatibility checks in `leptoskit rpc check`) to be designed, tested, and maintained twice.
- **Stay unused / retired**: Selected — one clear, standard JSON wire keeps the RPC stack simple, predictable, and easy to adopt across every SDK target.

## Objective criteria to revisit binary transport

Reopen binary RPC transport evaluation only when **all** of the following hold:

1. **Measured bottleneck**: Production or realistic benchmark profiles (with HTTP compression enabled) show JSON encode/decode consuming **>15% of p99 server CPU** or **>20% of end-to-end RPC latency** on real LeptosKit applications.
2. **Concrete consumer need**: Multiple target SDKs have a documented workload (e.g., high-rate telemetry, large typed binary graphs) that cannot be cleanly solved with raw binary routes or WebSocket binary frames.
3. **Standard-format comparison**: A side-by-side comparison against off-the-shelf ecosystems (such as CBOR or Protobuf) demonstrates why maintaining custom multi-language decoders in-tree outperforms reusing established libraries.
