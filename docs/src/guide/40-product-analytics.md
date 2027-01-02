# Product analytics

You want to know what people do in your app — who signed up, which screens they use, and where a checkout drops off — without shipping user activity to third-party servers or operating a separate database cluster.

leptoskit ships an analytics **service** you add with one table in `leptoskit.toml`: a lightweight process with its own database that runs beside your app's server and records typed events from your server, browsers, and native apps.

## Add the service

Declare it in `leptoskit.toml`:

```toml
[services.analytics]
crate = "leptoskit_analytics"
version = "0.4"
```

`lk dev` and `lk serve` build the service, give it its own database on the same engine as your app (SQLite, or Postgres when your app uses Postgres), start it beside your app, and proxy it at `/_leptoskit/services/analytics/` on your app's origin. See [Services](32-services.md) for how services run and deploy.

If your app uses Postgres, enable the `postgres` feature on the service:

```toml
[services.analytics]
crate = "leptoskit_analytics"
version = "0.4"
features = ["service", "postgres"]
```

## Record typed events from browsers and native apps

Declaring events as Rust structs with `#[derive(Event)]` catches misspelled or mistyped properties at compile time. Add `leptoskit_analytics` to your app crate with `web,derive` for browser builds or `native,derive` for native Wasm guests:

```toml
[dependencies]
leptoskit_analytics = { version = "0.6.0", features = ["web", "derive"] }
```

Initialize the browser client once after your consent decision and capture typed events:

```rust
use leptoskit_analytics::Event;
use leptoskit_analytics::client::web;

#[derive(Event)]
struct SignedUp {
	plan: String,
	seats: u32,
}

web::init(web::Options::default());
web::capture_event(SignedUp {
	plan: "pro".into(),
	seats: 3,
});
```

### Page views

`web::init` also records a view of each page and how long someone stayed on it. A page's address can hold ids and what someone searched for, so no address is sent or stored: no path, query, title, or full referrer. Tell the client which route is showing instead, and views are recorded as `/notes/:note`, whichever note it is:

```rust
web::init(web::Options {
	// `Route` is the enum `lk routes` generates.
	route: leptoskit_router::page_pattern::<Route>,
	..web::Options::default()
});
```

Without `route`, views are counted but not told apart. An app with another router passes its own function, which returns a pattern such as `/notes/:note` or `/notes/{id}`. A view counts once, when the path changes: changing only the query, or rewriting the page's history entry, is not another view. The visit's first view also has its UTM parameters and the site it came from (`google.com`). `pageviews: false` turns all of this off.

Typed events send property names by default to keep initial browser downloads small. Add the `typed` Cargo feature to send compact positional batches backed by the service's event catalogue (unknown schemas automatically retry with property names and the same event ID).

In a native Wasm guest (iOS, Android, macOS, Windows, Linux, and the terminal), enable `features = ["native", "derive"]` (plus optional `"typed"`) and call `leptoskit_analytics::client::native::capture_event(...)` after initializing the native client. Native queues persist unsent events with property names so offline events recover cleanly across app updates.

## Record events from your server

Add the server client to your backend crate:

```toml
[dependencies]
leptoskit_analytics = { version = "0.6.0", features = ["server-client"] }
```

Record events asynchronously without blocking request handlers:

```rust
use leptoskit_analytics::client::server::Analytics;
use leptoskit_analytics::props;

// Once at startup. `lk dev` and `lk serve` inject the service URL and token.
let analytics =
	Analytics::from_env().expect("the app runs the analytics service");

analytics.capture(
	&user_id,
	"invoice_paid",
	props! {
		"amount_cents" => 1999,
		"currency" => "EUR",
	},
);
analytics.identify(&user_id, &anonymous_id, props! { "email" => email });
analytics.group_identify(
	"company",
	&company_id,
	props! { "name" => company_name },
);
```

Each call queues the event and returns immediately; the background worker sends batches every second (or when full) in a compact binary format. Call `analytics.flush().await` during graceful shutdown. Server batches are authenticated with the service token and are not subject to client rate limits.

## People, not just events

Every event names who it happened to (`user_id` or an anonymous ID). The service joins those IDs into **persons**, so questions like "who signed up" and "which plan is this account on" have reliable answers.

When an anonymous visitor signs in, call `identify` with their real user ID and previous anonymous ID. The service merges their history into one person and keeps the anonymous ID mapped so late offline batches never create duplicates. Person properties use last-event-wins timestamps regardless of arrival order. Built-in placeholder IDs (`anonymous`, `guest`, `null`) never create person records.

Visits are grouped into **sessions** with entry/exit pages, duration, referrer, UTM parameters, and parsed browser/OS/device fields. By default, person profiles are created only for identified users or users with properties set; configure `LEPTOSKIT_ANALYTICS_PERSON_PROFILES=all` or `never` to change this behavior.

Your server can list, inspect, export, or delete persons (for privacy/GDPR requests) — those operations are server-only and never exposed directly to browsers.

## Ask questions of your data

Enable the `ops` feature on your server crate to run compile-time-checked queries without linking the service or its database:

```toml
[dependencies]
leptoskit_analytics = { version = "0.6.0", features = ["ops"] }
```

```rust
use leptoskit_analytics::query::*;

let question = Query::Trends(TrendsQuery {
	range: DateRange::last_days(7),
	interval: Interval::Day,
	series: vec!["signed_up".into()],
	filters: Vec::new(),
	math: Math::UniquePersons,
	breakdown: None,
	compare: true,
	test_accounts: None,
});

let answer = leptoskit_rpc::client::call_as_app(
	leptoskit_analytics::service::query::Run { query: question },
)
.await?;
let leptoskit_analytics::query::QueryResult::Trends(trends) = answer.result
else {
	unreachable!("the question was a trend");
};
for series in &trends.series {
	println!("{} sign-ups total", series.total);
	for bucket in &series.buckets {
		println!("  {} on {}", bucket.value, bucket.start);
	}
}
```

Supported query kinds include `Trends` (`Math::Total`, `UniquePersons`, `UniqueSessions`, optional `Breakdown`, `PropertyFilter`, `Hour`/`Day`/`Week`/`Month` intervals), `Funnels`, `Retention`, `WebOverview`, `Events`, and `Actors`. Every response includes the SQL statements, bound parameters, timings, and row counts. Save queries as **insights** (`create_insight`) and arrange them into **dashboards** (`create_dashboard`, including built-in `web_overview_insights()`).

## Crash reports

The service also keeps crash reports, apart from events and people. It groups crashes with the same cause into one issue, and says when it started, which versions have it, and how many visits met it.

A crash's message often quotes what someone was doing, such as whom they paid. So a report has no message and no other free text. It holds the kind of error, the source line, the names of the functions that were running, the route's pattern, and the versions of the app and the operating system. Reports from one visit share a random id that is never saved and that nothing links to a person. The service refuses a report with anything else in it.

### Report crashes from the browser

Start it before the app renders. It sees panics, errors nothing caught, and promises that failed with nothing waiting for them:

```rust
use leptoskit_analytics::client::crashes;

crashes::init(crashes::Options {
	version: env!("CARGO_PKG_VERSION"),
	route: leptoskit_router::page_pattern::<Route>,
	..crashes::Options::default()
});
```

**Nothing is sent until the person agrees.** Your app decides when and how to ask, and passes on the answer:

```rust
// `None` until they answer: that's when to ask.
if crashes::consent().is_none() {
	show_question.set(true);
}

// Their answer, and any change of mind later.
crashes::set_consent(true);
```

The answer is kept in the browser. A crash before it is not sent and not kept. For an app whose people agreed some other way, such as an internal tool, set `consent: crashes::Consent::NotNeeded`.

A report is sent without cookies and without the page's address. The same crash is sent once for each page load, and at most ten different ones are.

### Report panics from your server

```rust
if let Some(analytics) = leptoskit_analytics::client::server::Analytics::from_env() {
	analytics.report_panics(env!("CARGO_PKG_VERSION"));
}
```

A panic in a route or a background job is reported with its source line and how often it happened. Its message is only in your server's log. An error your code returns is not a panic, and isn't reported. A server built with `panic = "abort"` stops before it can report.

Native apps don't report crashes yet.

### Say which function crashed

A release build has no function names in it, so a stack from a browser says `wasm-function[812]`. Keep the names in a file of their own:

```toml
[bundle]
function_names = true
```

`leptoskit build --release` then writes `dist/function-names`, and your server sends it to the service when it starts:

```rust
analytics.report_panics(env!("CARGO_PKG_VERSION"));
analytics.send_function_names(&site_root);
```

Reports then say `app::budget::save`, and a crash in one function is one issue in every version. Browsers download about 30 bytes more, which say which build it is. The service keeps the names of your 20 newest builds.

Visitors can't download the file. A new app's server serves only `pkg/` and `assets/`, and `leptoskit_axum::static_files` refuses it. If you serve `dist/` some other way, such as with nginx or from a CDN, leave out `function-names`. The setting needs a server, so a build with `backend = false` refuses it, and browser extensions are built without it.

When your client has `#[lazy]` code, Safari doesn't say which part a function is in. Those functions stay unnamed.

### Read and manage crashes

The admin has a **Crashes** page under Analytics. It lists the open crashes, the latest first. A crash's page shows its stack and its newest reports, and there you can resolve, ignore, or delete it.

In the terminal, `lk crashes` lists the same while `leptoskit dev` runs in your project:

```sh
lk crashes                                # the open ones
lk crashes show <id>                      # one, with its stack
lk crashes resolve <id> --version 1.4.1   # the version with the fix
```

For an app that runs elsewhere, set `LEPTOSKIT_SERVICE_ANALYTICS_URL` and `LEPTOSKIT_SERVICE_ANALYTICS_TOKEN` to what its server has. Your coding agent can read crashes too, with the `crashes` tool of `lk mcp`. It can't change them.

Your own code can use the operations in `leptoskit_analytics::service::crashes`, which only the app's server can call:

- `crash_issues` lists issues, and `crash_issue` answers one with its newest reports.
- `set_crash_status` marks an issue `resolved`, `ignored`, or `open`. To resolve one, name the version with the fix. The issue opens again when that version or a newer one crashes the same way.
- `delete_crash` deletes an issue and its reports.

A crash is deleted 90 days after it happened. `LEPTOSKIT_ANALYTICS_CRASH_DAYS` changes that, and `0` takes no reports and deletes those already kept:

```toml
[services.analytics.env]
LEPTOSKIT_ANALYTICS_CRASH_DAYS = "30"
```

Anyone can send a report, as with events, so there are limits. Visitors together can send 20 reports a second and 50 new issues an hour, with some room for bursts. The service keeps at most 1,000 issues with the newest 100 reports of each, and 5,000 of the visitors' reports in total, which is about 80 MB at most. It counts the rest. Reports from your own server aren't limited, and nobody else can send one in its name.

## Record events from any HTTP client

Scripts, cron jobs, or external tools can post JSON batches directly:

```sh
curl -X POST https://app.example/_leptoskit/services/analytics/api/capture \
  -H 'content-type: application/json' \
  -d '{"batch":[{"event":"signed_up","distinct_id":"user-1","properties":{"plan":"pro"}}]}'
```

To record a page, send its route's pattern as `$lk_route`; it is stored as `$pathname`. The service drops `$current_url`, `$title`, and a `$pathname` that a client sends, and keeps only the host of `$referrer`.

```json
{ "stored": 1, "duplicates": 0, "rate_limited": 0, "refused": [] }
```

## Delivery guarantees

- **Durable acknowledgement:** responses return once the batch is written (set `LEPTOSKIT_ANALYTICS_ACK=queued` to trade durability for lower latency).
- **Idempotent retries:** client event IDs deduplicate retried batches automatically.
- **Explicit rejections:** malformed or oversized events are returned in `refused` with reasons rather than dropped silently.
- **Backpressure:** a saturated queue answers `503` with `Retry-After`.
- **Per-sender rate limits:** 100 events/second per distinct ID (bursts up to 2,000).
- **Clock skew correction:** client timestamps are adjusted for device clock offset, clamping timestamps more than 23 hours in the future.

## Route timings

Pair [Application performance](27-analytics.md) with the analytics service to store route latency histograms alongside product analytics:

```sh
LEPTOSKIT_APM_EXPORT_ENDPOINT=<the service's private URL>/_leptoskit/services/analytics/otlp/v1/metrics
LEPTOSKIT_APM_EXPORT_PROTOCOL=otlp
LEPTOSKIT_APM_WRITE_KEY=<the service's token>
```

`lk dev` and `lk serve` inject the service URL and token as `LEPTOSKIT_SERVICE_ANALYTICS_URL` and `LEPTOSKIT_SERVICE_ANALYTICS_TOKEN`.
