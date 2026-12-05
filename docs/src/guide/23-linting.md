# Linting

clippy checks your Rust, but it knows nothing about how a leptoskit project is put together: which functions are components, how builder trees are structured, or whether images carry accessible names. `leptoskit lint` runs leptoskit's own rules and clippy at the same time, and reports both in one place.

```bash
leptoskit lint                        # the leptoskit rules and clippy, over the whole project
leptoskit lint src/screens            # the leptoskit rules over part of it; clippy still checks the workspace
leptoskit lint --workspaces           # discover every leptoskit.toml under a monorepo root and aggregate results
leptoskit lint --suggest-components   # list snake_case view helpers to migrate to PascalCase #[component]
leptoskit lint --deny-warnings        # fail on warnings too, for CI
leptoskit lint --no-clippy            # only the leptoskit rules, in milliseconds
leptoskit lint -- -W clippy::nursery  # anything after `--` goes to clippy
```

`lk lint` is the same command. Both checks run in parallel: the leptoskit rules read your source without building it, so they are done long before clippy, and every finding prints in rustc's layout once clippy finishes. Clippy still uses `--workspace`, but it excludes host crates whose platforms are not listed in `app.platforms`, so a web-only project does not need native SDKs just to lint:

```text
warning[leptoskit::component_attribute]: `Greeting` returns a view but is not marked `#[component]`
  --> src/screen.rs:4:4
   |
 4 | fn Greeting(name: String) -> Element {
   |    ^^^^^^^^ a capitalized function that returns a view is a component
   |
   = help: add `#[component]` above it for DevTools scoping and `Greeting::builder()`

  ▲ leptoskit  14 files · 1 warning  21ms
  ✔ clippy     no problems           6.4s
```

The run fails when either check finds an error, or a warning with `--deny-warnings`.

Native runners include files that native builds write under `.leptoskit/`, which Git ignores. For the enabled hosts that compile on your machine, `lk lint` writes any missing registrants and enables the Cargo features their plugins need before clippy starts. You don't need a native build first.

## Monorepos with multiple `leptoskit.toml` projects

When a repository owns several leptoskit apps — for instance `app/`, `app/native/`, and `extension/` — run `leptoskit lint --workspaces` from the repository root:

```bash
leptoskit lint --workspaces --deny-warnings --no-clippy
```

`--workspaces` discovers every `leptoskit.toml` under the starting directory (skipping `target/`, `.git/`, `node_modules/`, `.leptoskit/`, and `dist/`), applies each project's own `[lint]` / `[lint.rules]` / `exclude` settings, and prints one aggregated summary for CI.

## The rules

### `component_attribute`

A capitalized function that returns a view, an `impl IntoView` or an `Element`, is a component, so it carries `#[component]`:

```rust,ignore
// warning: `Greeting` returns a view but is not marked `#[component]`
fn Greeting(name: String) -> impl IntoView {
	Text(format!("Hello, {name}"))
}

#[component]
fn Greeting(#[prop(into)] name: String) -> impl IntoView {
	Text(format!("Hello, {name}"))
}
```

With the attribute, `Greeting` gets `DevTools` component scoping, a typed `Greeting::builder()`, and clean PascalCase naming without non-snake-case warnings. `#[island]` counts too.

#### Migrating `snake_case` view helpers to `#[component]`

`component_attribute` intentionally flags only capitalized functions so plain helper functions don't break existing apps immediately. When migrating a codebase that still has `snake_case` view builders (`fn book_page(...) -> AnyView`), run the advisory migration aid:

```bash
leptoskit lint --suggest-components --no-clippy
```

It lists every free `snake_case` function returning `impl IntoView`, `AnyView`, `Element`, or `Fragment` alongside its suggested PascalCase name and any borrowed parameters (`&T`) that will need owned types.

Migration checklist:

1. **Rename and annotate:** change `fn book_page_result(...) -> AnyView` to `#[component] fn BookPageResult(...) -> impl IntoView`.
2. **Convert borrowed props:** replace `&str`, `&T`, and `Option<&T>` parameters with owned types (use `#[prop(into)]` for strings/closures and `#[prop(optional)]` for optional props).
3. **Update call sites:** change `{book_page_result(res)}` to `<BookPageResult result=res />` in `view!` mode (or `BookPageResult(BookPageResultProps::builder().result(res).build())` in builder mode).
4. **Leave trait methods as `snake_case`:** methods inside `impl` blocks — such as `LazyRoute::view(&self) -> AnyView` — are trait implementations, not standalone components. Keep them `snake_case` without `#[component]`; both `component_attribute` and `--suggest-components` skip them automatically.

### `markup_style`

Every component tree in a project uses builder calls by default:

```rust,ignore
View()
	.class("gap-2 p-4")
	.child(Text("Hello").class("text-xl font-bold"))
	.child(Button("Add one").on_press(move || count.update(|count| *count += 1)))
```

Legacy `view!` invocations targeting leptoskit components are reported at their root tag so migrating projects catch leftover markup quickly. Set `markup = "any"` under `[lint]` in `leptoskit.toml` to disable the rule during migration.

### Rules about trees

These rules inspect your builder trees directly, borrowed from rules React Native and Flutter teams rely on.

| Rule             | Reports                                                                                                                               | Borrowed from                            |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------- |
| `redundant_view` | A `View` with no classes, props, or handlers that wraps one child. Use the child directly.                                            | Flutter's `avoid_unnecessary_containers` |
| `spacer_view`    | An empty `View` sized only to push its siblings apart, such as `View().class("h-4")`. Use `gap-*` on the parent, or `Spacer()`.       | Flutter's `sized_box_for_whitespace`     |
| `children_last`  | A builder property set after `.child(…)`. Set every property first, so a builder tree reads top-down consistently.                    | Flutter's `sort_child_properties_last`   |
| `image_label`    | An `Image` with no accessible name. Describe it with `accessibility_label`, or mark decoration with `aria_hidden`.                    | React Native's accessibility lints       |
| `color_literal`  | A color written out by hand, as `bg-[#1e293b]` or `Color::rgba(…)`, instead of a theme color. Off by default.                         | React Native's `no-color-literals`       |

```rust,ignore
// warning[leptoskit::image_label]: this image has no accessible name
Image(photo)

// Content images get a name; decoration is hidden from screen readers.
Image(photo).accessibility_label("Sunset over the harbour")
Image(texture).aria_hidden(true)
```

## Configuration

The rules follow the `[lint]` table of the nearest `leptoskit.toml`, and every key is optional:

```toml
[lint]
# How component trees are written: "builder" (the default) or "any".
markup = "builder"
# Run clippy beside the leptoskit rules. `--no-clippy` turns it off for one run.
clippy = true
# Paths the leptoskit rules skip, relative to this file.
exclude = ["tests/fixtures/**"]

[lint.rules]
# Each rule is "allow", "warn" (the default), or "deny".
component_attribute = "deny"
markup_style = "warn"
redundant_view = "warn"
spacer_view = "warn"
children_last = "warn"
image_label = "deny"
color_literal = "warn" # off by default
```

To allow one finding, put a comment on the line above it:

```rust,ignore
// leptoskit-lint: allow(redundant_view)
let row = View().child(icon);
```

## Projects written by coding agents

Builder calls give coding agents direct compiler diagnostics on the exact call site, faster builds with no `rstml` macro expansion, and full `rust-analyzer` completion.

`leptoskit new` enables builder mode with `component_attribute = "deny"` and `markup_style = "deny"` by default:

```toml
[lint]
markup = "builder"

[lint.rules]
markup_style = "deny"
component_attribute = "deny"
```

### Human-maintained `view!` projects with coding agents

If your team maintains an existing Leptos `view!` codebase and brings in coding agents for PRs, keep `markup = "view"` and deny drift in the opposite direction:

```toml
[lint]
markup = "view"

[lint.rules]
component_attribute = "deny"
markup_style = "deny"
```

With this configuration, `leptoskit lint --deny-warnings` blocks accidental builder rewrites while still enforcing `#[component]` on capitalized views. The shipped `leptoskit` agent skill reads `[lint].markup` in `leptoskit.toml` first and follows `view!` when `markup = "view"` is set, so agents and humans do not fight over markup style mid-PR.

Install the agent skill with `gh skill install leptoskit/leptoskit leptoskit`, or copy `skills/leptoskit` from the repository into your agent's skills directory.
