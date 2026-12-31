---
"leptoskit_analytics": minor
---

# Browsers and servers report their crashes

`client::crashes` reports a web app's crashes to the analytics service: panics, errors nothing caught, and failed promises. Nothing is sent until the person agrees. The app decides when to ask, and passes the answer to `set_consent`, which remembers it:

```rust
crashes::init(crashes::Options {
	version: env!("CARGO_PKG_VERSION"),
	route: leptoskit_router::page_pattern::<Route>,
	..crashes::Options::default()
});
```

On a server, `Analytics::report_panics` reports panics in routes and background jobs.

A report says where a crash was and what kind it is, and never its message. The browser sends it without cookies and without the page's address.
