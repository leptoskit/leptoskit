# leptoskit_web

Fine-grained, zero-Tachys web runtime for `leptoskit`:

- **Direct DOM renderer & keyed reconciler** for `leptoskit_native::Element` trees (`mount_to_body`, `screen`), patching only changed text, attributes, styles, and keyed children while preserving input focus and memoized subtrees.
- **Fast single-buffer SSR & Async SSR** (`render_element_to_string`, `render_to_string`, `render_document_async`) with `MemorySharedContext` dehydration, `SuspenseContext` settlement, `MetaContext` `<head>` management, deduplicated scoped CSS, and XSS-safe JSON/HTML escaping with optional CSP nonces.
- **Single-pass pre-order hydrator & partial-hydration islands** (`hydrate_body`, `hydrate_islands`, `register_island`) backed directly by `leptoskit_reactive`.
- **Direct Axum SSR integration** (`LeptoskitRoutes`, `render_app_async`, `render_app_async_with_context`, `ResponseOptions`, `redirect`) without `leptos_axum`.
- **Built-in observability**: every DOM commit, hydration pass, and hydration mismatch records zero-PII breadcrumbs in `leptoskit_reactive::flight_recorder`.
