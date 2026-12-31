# Linting

clippy checks your Rust, but it knows nothing about how a leptoskit project is put together: which functions are components, how builder trees are structured, or whether images carry accessible names. `leptoskit lint` runs leptoskit's own rules and clippy at the same time, and reports both in one place.

```bash
leptoskit lint                        # the leptoskit rules and clippy, over the whole project
leptoskit lint src/screens            # the leptoskit rules over part of it; clippy still checks the workspace
leptoskit lint --workspaces           # discover every leptoskit.toml under a monorepo root and aggregate results
leptoskit lint --suggest-components   # list snake_case view helpers that can become PascalCase #[component]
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

A capitalized function that returns an `Element` or `impl IntoView` is a component and must carry `#[component]`:

```rust,ignore
// warning: `Greeting` returns a view but is not marked `#[component]`
fn Greeting(name: String) -> Element {
	Text(format!("Hello, {name}"))
}

#[derive(Props)]
pub struct GreetingProps {
	#[prop(into)]
	pub name: String,
}

#[component]
pub fn Greeting(props: GreetingProps) -> Element {
	Text(format!("Hello, {}", props.name))
}
```

With `#[component]`, `Greeting` gets `DevTools` component scoping, a typed `Greeting::builder()`, and clean PascalCase naming without non-snake-case warnings. `#[island]` counts too. Run `leptoskit lint --suggest-components --no-clippy` to list free `snake_case` helper functions returning views that could be promoted to `#[component]`. Trait methods inside `impl` blocks are skipped automatically.

### `markup_style`

<!-- {=builderSyntaxPolicy} -->

Every leptoskit UI tree is written with **typed Rust builder calls** (`View().class("...").child(Text("..."))`), reusable PascalCase `#[component]` functions, and explicit `#[derive(Props)]` / `#[slot]` structs. There is no template macro layer to fight: the Rust compiler, `rust-analyzer`, and `leptoskit lint` (`[lint] markup = "builder"`, the default) check every prop, event handler, Tailwind class, and accessibility requirement directly.

<!-- {/builderSyntaxPolicy} -->

```rust,ignore
View()
	.class("gap-2 p-4")
	.child(Text("Hello").class("text-xl font-bold"))
	.child(
		Button("Add one").on_press(move || count.update(|count| *count += 1)),
	)
```

`markup_style` checks that component trees stay in builder style and flags macro markup at the call site.

### Rules about trees

These rules inspect your builder trees directly, borrowed from rules React Native and Flutter teams rely on.

| Rule             | Reports                                                                                                                         | Borrowed from                            |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------- |
| `redundant_view` | A `View` with no classes, props, or handlers that wraps one child. Use the child directly.                                      | Flutter's `avoid_unnecessary_containers` |
| `spacer_view`    | An empty `View` sized only to push its siblings apart, such as `View().class("h-4")`. Use `gap-*` on the parent, or `Spacer()`. | Flutter's `sized_box_for_whitespace`     |
| `children_last`  | A builder property set after `.child(…)`. Set every property first, so a builder tree reads top-down consistently.              | Flutter's `sort_child_properties_last`   |
| `image_label`    | An `Image` with no accessible name. Describe it with `accessibility_label`, or mark decoration with `aria_hidden`.              | React Native's accessibility lints       |
| `color_literal`  | A color written out by hand, as `bg-[#1e293b]` or `Color::rgba(…)`, instead of a theme color. Off by default.                   | React Native's `no-color-literals`       |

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
# Each rule is "allow", "warn", or "deny" (UI rules default to "warn", except color_literal and the 6 auditability rules which default to "allow").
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

## Verification & anti-obfuscation rules

Projects that publish verifiable releases (`[verify]`) can turn on the six anti-obfuscation rules at once with `[lint] auditability = "standard"` (warns) or `"strict"` (denies), or enable any rule individually under `[lint.rules]`. Every anti-obfuscation rule defaults to `allow` unless opted in, and `leptoskit verify audit` always evaluates all six at `strict` level when auditing a repository.

| Rule                          | What it catches                                                                                                                                              |
| ----------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `no_dynamic_eval`             | `js_sys::eval`, `Function::new_*`, and `.eval(...)` calls that execute unverified code at runtime                                                            |
| `no_opaque_inline_js`         | `#[wasm_bindgen(inline_js = ...)]` and `RawHtml::trusted` containing `<script>` or `javascript:` URLs                                                        |
| `no_unpinned_external_assets` | External `http://`/`https://` `<script>` tags or `.js`/`.wasm` URLs loaded without Subresource Integrity (`integrity=`)                                      |
| `no_raw_env_secret`           | Direct `std::env::var` reads of secret-looking environment variables outside `[verify.capabilities.secrets]` (prefer `leptoskit::secrets::Client::from_env`) |
| `no_response_cloaking`        | Branching on `User-Agent`, forwarded IPs, or client hints alongside crawler/verifier identifiers                                                             |
| `no_opaque_build_script`      | `build.rs` scripts invoking network APIs or opaque shell/download tools (`curl`, `wget`, `sh`, `bash`, `python`, `node`)                                     |

```toml
[lint]
markup = "builder"
auditability = "strict"
```

## CMS rules

Projects using [Dynamic content and CMS](48-cms.md) are checked by four content-safety rules before deployment (all default to `warn`, and `cms_no_raw_key` automatically elevates to `deny` whenever `[cms]` is enabled with `strict_keys = true`):

| Rule                   | What it catches                                                                                                                                                                                                              |
| ---------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cms_no_raw_key`       | Raw magic-string keys passed to `cms::Slot`, `cms::ImageSlot`, `cms::Region`, or `cms::Zone`; use a typed `#[derive(cms::Slots)]` enum variant instead                                                                       |
| `cms_unused_slot`      | Cross-file check for any `#[derive(cms::Slots)]` enum variant declared in the project that is never referenced anywhere in source                                                                                            |
| `cms_deprecated_slot`  | Any reference to a `#[derive(cms::Slots)]` variant marked `#[cms(deprecated = "...")]` or `#[deprecated]`, surfacing its migration note before deploy                                                                        |
| `cms_missing_fallback` | `cms::Slot`, `cms::ImageSlot`, `cms::Region`, `cms::Zone`, or `cms::DocumentView` without `.fallback(...)`, `.empty_if_unpublished()`, enum `fallback = …`, or (for `live-only` slots) `.unavailable(...)` / `.pending(...)` |

```rust,ignore
#[derive(Clone, Copy, Debug, cms::Slots)]
pub enum SiteSlots {
	#[cms(key = "about.office-photo", fallback = "/assets/office.webp")]
	AboutOfficePhoto,
	#[cms(key = "site.announcement")]
	SiteAnnouncement,
}

// Passes all four CMS rules: typed variant + fallback/empty state + accessible label
View()
	.child(cms::Region(SiteSlots::SiteAnnouncement).empty_if_unpublished())
	.child(
		cms::ImageSlot(SiteSlots::AboutOfficePhoto)
			.accessibility_label("Our studio workspace"),
	)
```

## Working with coding agents

`leptoskit new` enables builder mode with `component_attribute = "deny"` and `markup_style = "deny"` by default so humans and coding agents stay on one consistent style verified directly by `rustc`, `rust-analyzer`, and `leptoskit lint --deny-warnings`:

```toml
[lint]
markup = "builder"

[lint.rules]
markup_style = "deny"
component_attribute = "deny"
```

Install the built-in agent skill into your workspace with `leptoskit skill install`, or let any agent read it directly from the CLI with `leptoskit skill list` and `leptoskit skill show <topic>`.
