---
leptoskit_router_codegen: minor
---

# Emit html_shell and render_html for top-level +html.rs

- Validate `+html.rs` props (`children`, `route`, `navigation`) during route-table construction instead of ignoring the export after validation.
- Emit `html_shell(&Navigation, Element) -> Element` and `render_html(&Navigation) -> Element` in generated `routes.rs` whenever a top-level `+html.rs` is present so SSR entrypoints wrap routed views in the document shell.
