---
leptoskit_rpc: minor
leptoskit_apm: minor
---

# Multi-route failover, network metrics, and wire CI gates

Adds ranked multi-route live failover with make-before-break upgrades, zero-packet egress IP change tracking, zero-PII APM network metrics, and automated RPC/wire byte-budget and resilience CI gates:

- **`leptoskit_rpc`**: Adds `client::routes` (`RouteKind::{Loopback, Lan, Tailnet, Public, Relay}`, `RouteEndpoint`, `RoutePolicy`, `RoutePreflight`, `PreflightResult`, `RouteMetrics`, `configure_routes`, `configure_routes_with_preflight`) with parallel bounded preflights, `expected_env_id` verification before sending credentials, `https -> http` downgrade refusal, sticky last-working route selection, exponential silence backoff (10 s to 30 min), and 5-minute anti-flap cooldown.
- **`leptoskit_rpc` live client**: Adds a dedicated make-before-break upgrade path on `LiveClient` that probes higher-ranked routes without tearing down the active fallback socket and defers cutover while at-most-once actions or non-resumable streams are active, plus zero-packet `detect_local_egress_ip()`, `EgressIpTracker`, `notify_network_change()`, `MultiRouteClients`, and the deterministic `rpc_wire_bench` example.
- **`leptoskit_apm`**: Adds zero-PII `NetworkEvidence` on `Snapshot` (`rx_bytes`, `tx_bytes`, `decoded_bytes`, `compression_ratio`, `failovers`, `route_upgrades`, `offline_queue_depth`, `offline_queue_max_depth`), recording helpers on `Analytics`, and OTLP metric export preserving `metrics[0]` compatibility.
- **CI (`performance.yml` and `benchmarks/`)**: Adds `benchmarks/scripts/rpc_bench.ts`, unit tests in `benchmarks/tests/rpc_bench_test.ts`, and a fast path-filtered Linux `rpc` job in `.github/workflows/performance.yml` reporting byte budgets and enforcing all zero-violation virtual-clock gates.
