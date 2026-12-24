# State, Reactivity, Routing, SSR & Islands

## Fine-grained reactivity (`leptoskit::reactive`)

All reactive primitives are built directly into `leptoskit` (`leptoskit_reactive`) with ownership-based cleanup (no garbage collector, no manual unsubscribe leaks):

| Primitive                                               | Purpose                                                                                                                            |
| ------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| `RwSignal::new(val)`                                    | Read/write signal (`.get()`, `.set(v)`, `.update(\|v\| ...)`, `.with(\|v\| ...)`)                                                  |
| `Memo::new(move \|\| ...)`                              | Cached derived computation; notifies downstream only when `PartialEq` changes                                                      |
| `Effect::new(move \|\| ...)`                            | Side effect re-running when tracked signals change (disposed with `Owner`)                                                         |
| `StoredValue::new(val)`                                 | Non-reactive owned handle (clients, channels, timers) stored on the current `Owner`                                                |
| `remember(\|\| init)` / `remember_keyed(&k, \|\| init)` | **Screen-local state** that persists across element-tree rebuilds—use this inside component bodies instead of bare `RwSignal::new` |
| `provide_context(v)` / `use_context::<T>()`             | Scoped dependency injection down the reactive owner tree                                                                           |
| `leptoskit::reactive::spawn(fut)` / `spawn_local(fut)`  | Portable async task spawners across Tokio servers, browser Wasm, and native guests                                                 |

### Field-level reactive stores (`leptoskit::store`)

For structs with many fields, derive `Store` and `Patch` directly from `leptoskit::store` (no external crate):

```rust
use leptoskit::store::{ArcStore, Patch, Store};

#[derive(Clone, Debug, PartialEq, Store, Patch)]
pub struct Profile {
	pub name: String,
	pub online: bool,
	pub unread: u32,
}

let store = ArcStore::new(Profile { name: "Ada".into(), online: true, unread: 0 });
// Reading `store.unread().get()` subscribes ONLY to `unread`:
store.patch(Profile { name: "Ada".into(), online: true, unread: 3 });
```

## File-based routing (`leptoskit_router`)

Enable the built-in router plugin in `leptoskit.toml`:

```toml
[[plugins]]
name = "router"
```

Place screens under `<app>_app/src/routes/`:

| File convention | Route meaning                                                                                                     |
| --------------- | ----------------------------------------------------------------------------------------------------------------- |
| `index.rs`      | `/` (or index of current directory)                                                                               |
| `about.rs`      | `/about`                                                                                                          |
| `[id].rs`       | Dynamic parameter segment (`/:id`)                                                                                |
| `[...slug].rs`  | Catch-all wildcard segment                                                                                        |
| `_layout.rs`    | `Layout` wraps the screens in its directory. Export `navigator()` beside it to add a `Stack`, `Tabs`, or `Drawer` |
| `+not-found.rs` | Fallback 404 screen                                                                                               |
| `(group)/...`   | Route group (layout grouping without adding URL segment)                                                          |

- Run `lk routes` (or `lk dev` / `lk build`) to regenerate `src/routes.rs` containing the typed `Route` enum and `Navigation` controller. Use `lk routes --check` in CI.
- Navigate with typed `Route` values (`navigation.navigate(Route::Note { id })`, `navigation.replace(...)`, `navigation.back()`).
- **Deep links & Android Back:** Call `navigation.bind_system_back()` and export `leptoskit_system_back` in the app crate so Android Back gestures pop routes before exiting the app.

### Page titles

`leptoskit_router::set_title("Kit · Field")` sets the browser tab's title, and the `<title>` of a page the server renders. Call it where the app renders the current route, with a name for each route. A new project has a `title(route)` function for that in the app crate's `src/lib.rs`: add your screens to it. Screen readers say the title when someone goes to another route.

## Web mounting, SSR, hydration & partial-hydration islands

### Mounting in the browser (`leptoskit::web`)

```rust
// Client-side rendering (CSR):
leptoskit::web::mount_element_to_body(move || navigation.render()).forget();

// Hydrating server-rendered `Element` trees (or `hydrate_html_body` for `HtmlNode`):
leptoskit::web::hydrate_element_body(move || navigation.render()).forget();

// Partial-hydration islands (only `#[island]` subtrees hydrate):
leptoskit::web::hydrate_islands();
```

Never use `leptoskit_web::screen` for reactive apps—`screen` is one-shot (`FnOnce() -> Element`).

### Server rendering with Axum (`leptoskit_axum` + `leptoskit_web`)

`leptoskit.toml` configures `[app] render = "ssr"` (default), `"csr"`, or `"islands"`. One Axum server serves SSR pages, static precompressed assets, health/readiness probes, RPC, auth, and MCP:

```rust
use leptoskit::axum::{GracefulShutdown, Readiness};
use leptoskit::web::{LeptoskitRoutes, ShellOptions, SsrOptions};

let shell = ShellOptions::from_env(); // `.islands(true)` for islands mode
let router = axum::Router::new()
	.merge(LeptoskitRoutes::new(shell, SsrOptions::default(), app_shell))
	.merge(Readiness::router());
```

### Partial-hydration islands & lazy code splitting

For minimal browser JS/Wasm payloads (`app.render = "islands"` with `leptoskit = { version = "0.4", features = ["islands"] }`):

- Render static page chrome purely on the server; mark interactive leaves with `#[island]` (or `#[island(lazy)]` for on-demand Wasm chunk loading via `wasm_split`).
- Serialize only the small props each island needs; enforce bundle caps with `[budgets]` in `leptoskit.toml` and `lk budgets`.
