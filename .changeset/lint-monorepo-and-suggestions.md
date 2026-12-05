---
leptoskit_cli: minor
leptoskit_lint: minor
---

# Add --workspaces and --suggest-components to lint

- Add `leptoskit_lint::discover_projects` and `leptoskit lint --workspaces` (plus `leptoskit-lint --workspaces`) to discover every `leptoskit.toml` under a monorepo root, apply each project's own `[lint]` config, and print one aggregated summary for CI.
- Add `leptoskit_lint::suggest_components` and `--suggest-components` to list `snake_case` free functions returning views (`IntoView`, `AnyView`, `Element`, `Fragment`) alongside their suggested PascalCase `#[component]` names and any borrowed parameters, while skipping `impl` trait methods such as `LazyRoute::view`.
