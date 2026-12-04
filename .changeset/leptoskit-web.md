---
"leptoskit_web": minor
"leptoskit_reactive": patch
"leptoskit_native": patch
---

# Add `leptoskit_web` zero-Tachys DOM, SSR, and Axum runtime

Introduces `leptoskit_web` as the owned web runtime for `leptoskit`, with zero dependency on `leptos`, `tachys`, `leptos_meta`, `leptos_axum`, `reactive_graph`, `hydration_context`, or `any_spawner`:

- **DOM & Reconciliation (`dom`, `vdom`, `semantics`, `styles`):** Compiles `leptoskit_native::Element` directly to semantic HTML, ARIA attributes, `<label for>`, inline SVG drawings, and deterministic scoped Tailwind CSS with a keyed LIS reconciler, `Element::memo` subtree short-circuiting, controlled input restoration, and both a browser `web_sys` backend (`csr`/`hydrate`) and a host-testable `MemoryDom` driver.
- **Async SSR & Hydration (`ssr`, `suspense`, `html`):** Provides XSS-safe HTML/attribute/JSON script escaping, `ShellOptions` with CSP nonces, `MetaContext`, `SuspenseContext` + `ErrorBoundary`, `MemorySharedContext::wait_idle()` settling, and single-pass hydration with `FlightRecorder` mismatch breadcrumbs.
- **Islands & Code Splitting (`islands`, `split`):** Global island registry, `<lk-island>` SSR serialization, eager and lazy hydration, and fallible `SplitLoaderError` helpers.
- **Axum 0.8 Integration (`axum`):** Direct `ResponseOptions`, `RequestParts`, `redirect`, `render_app_async`, and `LeptoskitRoutes` without `leptos_axum`.
