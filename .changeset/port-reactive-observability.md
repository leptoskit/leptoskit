---
"leptoskit": minor
"leptoskit_reactive": minor
"leptoskit_native": minor
"leptoskit_use": minor
"leptoskit_router": minor
"leptoskit_devtools_protocol": minor
"leptoskit_devtools": minor
"leptoskit_cli": minor
"leptoskit_log": minor
"leptoskit_apm": minor
"leptoskit_agent_ui": minor
"leptoskit_aria": minor
"leptoskit_l10n": minor
"leptoskit_analytics": patch
"leptoskit_admin_pages": patch
"leptoskit_cloud_app": patch
"leptoskit_axum": patch
"leptoskit_admin": patch
"leptoskit_deploy_console": patch
"leptoskit_plugin_battery": patch
"leptoskit_plugin_clipboard": patch
"leptoskit_plugin_devtools": patch
"leptoskit_plugin_location": patch
"leptoskit_plugin_network": patch
"leptoskit_plugin_posture": patch
"leptoskit_plugin_secure_store": patch
"leptoskit_plugin_store": patch
"leptoskit_skribble": patch
"leptoskit_testing_library": patch
---

# Port reactive runtime and wire causal observability

Core UI, routing, hooks, plugin, and app crates now run on `leptoskit_reactive` instead of `reactive_graph`, `reactive_stores`, and `any_spawner`, removing `wasm-bindgen` imports completely from native Wasm guests (verified on `hooks_guest_probe`, `agent_ui_guest_probe`, `soundboard_example`, and `leptoskit` with `guest,devtools`).

Causal reactive graph snapshots and zero-PII flight-recorder breadcrumbs are now wired end to end:

- `leptoskit_log` panic reports include recent reactive flight-recorder breadcrumbs with exact `file:line:col` call sites and zero signal values.
- `leptoskit_apm` snapshots carry zero-PII `ReactiveEvidence` breadcrumbs.
- `leptoskit_devtools_protocol`, `leptoskit_plugin_devtools`, and `leptoskit_devtools` expose live reactive graph nodes, edges, causal execution triggers, dependency cycles, disposal records, use-after-dispose violations, and flight-recorder trails.
- `leptoskit mcp` adds `inspect_reactive_graph`, `why_rendered`, and `flight_recorder` tools and surfaces reactive cycles and use-after-dispose faults in `runtime_errors`.
- `leptoskit_reactive` adds `ArcField<T>`, `From<T>` / `From<&str>` conversions on `Signal<T>`, callable write syntax on `WriteSignal` / `ArcWriteSignal`, and a transitional `leptos-bridge` feature (enabled only for web/query builds, never for native guests).
