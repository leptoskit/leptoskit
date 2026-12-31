# Application performance

When a deployed route starts failing or slowing down, you need its error counts, latency histograms, and release identity in one place. Enable the `apm` feature to collect bounded measurements directly inside your application process.

This guide targets an Axum server serving web and native clients. The server automatically measures HTTP requests. The optional browser module records page views, navigation duration, selected request timing, and error counts. Native hosts can submit explicit observations to the Rust collector; automatic native device instrumentation is not included.

## Enable APM

Add `apm` to your server crate's `leptoskit` features:

```toml
[dependencies]
leptoskit = { version = "0.5.2", features = ["server", "apm"] }
```

For self-hosted deployments configured with [Self-hosting a server](24-deploying.md), add `[infra.plugins.apm]` in `leptoskit.toml`:

```toml
[infra.plugins.apm]
version = 1
environment = "production"
retained_windows = 15
max_series = 128
browser_routes = ["/", "/notes/{id}", "/settings"]
```

Supply `LEPTOSKIT_APM_READ_KEY` through your deployment secret store (use a random value of at least 32 printable non-space characters). It grants read access to these measurements, so keep it on the server and with trusted tooling.

Run `lk infra plugins` to inspect capabilities, bindings, and required secret names. Regenerate configuration, review and apply your plan, then deploy normally — APM adds environment configuration without provisioning extra cloud containers.

Servers using `leptoskit::server::serve_listener_with` (including generated entrypoints) install the collector automatically from those settings. A custom Axum entrypoint can call `leptoskit::apm::server::mount` with a `ServerConfig` once after adding application routes. Backend code can wrap named database, RPC, job, or live operations with `server::Timer`.

## Read measurements

With `LEPTOSKIT_APM_READ_KEY` set in your shell, run:

```sh
lk infra apm
```

This reads JSON from the running instance (`GET /_leptoskit/analytics` with a bearer read key), including service, environment, release, and instance identity, minute counts, latency histograms, collection loss, a bounded request-correlation buffer, and advisory error findings.

Each instance keeps its own bounded memory buffer (default: 15 one-minute windows, up to 128 aggregate series, and 64 correlation records). A restart clears in-memory history, and a load-balanced request inspects one replica at a time. Latency percentiles are histogram bucket bounds, and HTTP duration ends at response headers (streaming bodies and WebSocket lifetimes require explicit timers).

Process/cgroup memory, cgroup CPU counters, and filesystem capacity samples are included where supported by the host OS.

## Add browser measurements

Load the browser module after your application's consent decision:

```javascript
import { install } from "/_leptoskit/analytics.mjs";

const analytics = install({
	route: "/notes/{id}",
	enabled: userConsented,
});

await analytics.tracedFetch("/rpc/list_notes");
analytics.pageView("/settings");
```

Call `pageView` from your router with its route template — the server accepts only templates listed in `browser_routes` (an empty list disables browser ingestion). `tracedFetch` attaches W3C request correlation headers for same-origin calls without patching global `fetch` or sending tracing headers cross-origin, and rejects redirects. Call `stop()` to remove listeners and discard queued observations.

The module respects Global Privacy Control and Do Not Track. It keeps no persistent user or session identifier and captures no cookies, query strings, DOM content, request bodies, exception messages, or arbitrary properties. Never pass raw URLs, user IDs, or SQL strings as operation names.

## Durable history and OTLP export

To retain aggregate route timings across restarts and multiple replicas, export APM metrics to your [product analytics service](40-product-analytics.md#route-timings) or any external OTLP/HTTP metrics collector:

- Set `infra.plugins.apm.otlp_endpoint` in `leptoskit.toml` (or `LEPTOSKIT_APM_EXPORT_ENDPOINT` in the server's environment) to the OTLP metrics URL.
- Supply `LEPTOSKIT_APM_WRITE_KEY` when the collector requires a bearer credential.

The app exports completed delta histograms every 30 seconds with one in-flight batch. Unexported recent data can be lost on a process crash.

For user-level product events, funnels, retention, and dashboards, see [Product analytics](40-product-analytics.md).
