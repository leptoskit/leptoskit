# File routes

Your routes are files. Put one file per screen in `src/routes/`, and leptoskit writes `src/routes.rs`: a Rust module for every file and one `Route` enum with a variant per route. Links are values of that enum, so a link to a route that doesn't exist, or one without its parameters, doesn't compile.

```text
src/
├── lib.rs                     mod routes;
├── routes.rs                  generated, committed
└── routes/
    ├── _layout.rs             chrome around every screen
    ├── +not-found.rs          anything unmatched
    ├── (tabs)/
    │   ├── index.rs           /
    │   ├── map.rs             /map?near=
    │   └── notes/
    │       ├── index.rs       /notes
    │       ├── _note_card.rs  a private module, never a route
    │       └── [note].rs      /notes/:note
    ├── help/[...topic].rs     /help/*topic
    └── (auth)/sign-in.rs      /sign-in
```

`leptoskit new` turns the router on for you. Fresh apps declare the plugin and point it at the app crate's routes directory:

```toml
[[plugins]]
name = "router"
options = { dir = "water_app/src/routes" }
```

A single-crate app can use the default directory, `src/routes`, by omitting `options`. Without the `router` plugin, leptoskit leaves the routes directory alone.

The generated module calls `leptoskit_router` by name, so the app depends on it directly. Turn on its `web` feature in web builds, so the router follows the address bar:

```toml
[dependencies]
leptoskit_router = "0.6.0"

[features]
web = ["leptoskit/web", "leptoskit_router/web"]
```

Then declare the generated module in `lib.rs`:

```rust
mod routes;
```

[`examples/file_routes`](https://github.com/leptoskit/leptoskit/tree/main/examples/file_routes) is a complete app built this way — the shape `leptoskit new` produces.

## Names are URLs

| Name                   | Meaning                                                               | URL                   |
| ---------------------- | --------------------------------------------------------------------- | --------------------- |
| `index.rs`             | the directory's own route                                             | `/notes`              |
| `map.rs`, `sign-in.rs` | a static segment; kebab-case is fine                                  | `/sign-in`            |
| `[note].rs`, `[note]/` | one dynamic segment                                                   | `/notes/42`           |
| `[[lang]]/`            | an optional segment                                                   | `/about`, `/fr/about` |
| `[...topic].rs`        | one or more segments                                                  | `/help/sync/ios`      |
| `[[...topic]].rs`      | any number of segments                                                | `/help`, `/help/sync` |
| `(tabs)/`              | a group: it shapes the tree and adds nothing to the URL               |                       |
| `_layout.rs`           | the directory's layout                                                |                       |
| `_note_card.rs`        | a private module beside the routes that use it                        |                       |
| `+not-found.rs`        | URLs nothing else matches, at or below its directory                  |                       |
| `+html.rs`             | the server-rendered document shell; it lives at the top of the routes |                       |

The generator picks every Rust module name, so file names don't have to be Rust identifiers: `[note].rs` becomes `pub mod note` through `#[path]`, and `sign-in.rs` becomes `pub mod sign_in`. A name that still isn't one is escaped the same way for its module and its `Route` variant: a leading digit gets a leading `_`, and a Rust keyword gets a trailing `_`. So `404.rs` is `pub mod _404` and `Route::_404`, and `self.rs` is `pub mod self_` and `Route::Self_`; declare a `#[derive(Route)]` struct to give such a route a better name. Parameter names become struct fields, so they are identifiers to begin with: `[note_id]`, not `[note-id]`.

When two routes could match a URL, the more specific one wins, segment by segment: a static segment beats a parameter, which beats a catch-all. An optional segment counts as present or absent, whichever the URL has. `/about` matches `[[lang]]/about.rs` with no language, as a static segment, before `[section].rs` can read it as a section; `/fr/about` starts with a parameter, so a `fr/[page].rs` would win that one. Two files that match exactly the same URLs, such as `(shop)/cart.rs` and `(store)/cart.rs`, or `[[a]]/[b].rs` and `[c]/[[d]].rs`, are an error.

## Items are behaviour

Prefer a PascalCase `#[component]` function for pages and layouts. The router also accepts lowercase plain functions for compatibility. It returns anything that implements `IntoView`:

```rust
#[component]
pub fn Page() -> Element {
	Text("Notes")
}
```

A layout wraps every route in its directory and below. It takes `children` and places them; the router passes the page, or the layout nested inside it:

```rust
#[component]
pub fn Layout(children: Children) -> Element {
	View()
		.class("flex-1 bg-white dark:bg-slate-950")
		.children(children)
}
```

The generator reads these names from each file without running it:

| Item                                        | In           | Does                                         |
| ------------------------------------------- | ------------ | -------------------------------------------- |
| `page` or `#[component] Page`               | route files  | the screen; required                         |
| `layout` or `#[component] Layout`           | `_layout.rs` | chrome around the directory's routes         |
| `loading`, `error`, `head` (or capitalised) | any          | pending UI, the error boundary, web metadata |
| `html` or `#[component] Html`               | `+html.rs`   | the document shell                           |
| `#[derive(Route)] pub struct`               | route files  | the route's name and typed parameters        |
| `load`, `prerender`                         | route files  | data and static parameters                   |
| `navigator`, `redirect`                     | `_layout.rs` | the directory's navigator and guard          |

Only `pub` items are exports: a private function is the file's own helper, whatever its name. A capitalised export without `#[component]`, both spellings in one file, or a `_layout.rs` without a `layout`, is an error. The router renders `page`, `layout`, `navigator`, and a top-level `+html.rs` document shell today (`routes::html_shell(&navigation, view)` and `routes::render_html(&navigation)`); `redirect`, `load`, and the other hooks are recognised and checked now, and the router uses them as it gains those features.

## Navigators

A `(tabs)/` folder only groups routes; it does not pick a tab bar by itself. Export `navigator` from that directory's `_layout.rs` to choose Stack, Tabs, or Drawer. Roots are typed routes, not string names:

```rust
use leptoskit_router::navigators::Tab;
use leptoskit_router::navigators::Tabs;

use crate::routes::Map;
use crate::routes::Route;
use crate::routes::Today;

pub fn navigator() -> Tabs<Route> {
	Tabs::new([
		Tab::root(Today).title("Today"),
		Tab::root(Map { near: None }).title("Map"),
		Tab::root(Route::Notes).title("Notes"),
		Tab::root(Route::You).title("You"),
	])
}
```

The layout still wraps the page for theme and spacing; the navigator adds the chrome around that layout's output. Switching tabs calls `replace` to go to the tab's root so nested history under another tab is not left on the stack. A tab root matches itself and routes under it by href; `/` matches only `/`, so a Today tab does not steal `/notes`.

The screen gets the room the bar leaves. Return a `ScrollView` from the layout, and a screen that is too tall scrolls above the bar, on a small phone or when someone has large text turned on:

```rust
#[component]
pub fn Layout(children: Children) -> Element {
	ScrollView().class("flex-1 min-h-0").children(children)
}
```

Each tab has its own copy of the layout, so a tab opens at the top wherever the last one was scrolled to. `Tabs::class` colors the screen and the bar together, such as `.class("bg-slate-950 text-white")`. When the tabs are the outermost part of your app, a phone also paints that background behind its status bar and home indicator.

A screen reader hears that the bar is navigation and which tab is the current one, and the same for a drawer's rows. A drawer's button also says whether the panel is open.

A stack at the root of the app presents some routes as a sheet or modal above the previous screen, and can offer an edge hit target for Back where a true UIKit interactive-pop gesture is not available yet:

```rust
use leptoskit_router::navigators::Presentation;
use leptoskit_router::navigators::Stack;
use leptoskit_router::navigators::StackGesture;

pub fn navigator() -> Stack<Route> {
	Stack::new()
		.gesture(StackGesture::EdgeSwipe)
		.present(Presentation::Sheet, |route| {
			matches!(route, Route::Compose(_))
		})
		.present(Presentation::Modal, |route| matches!(route, Route::Photo(_)))
}
```

The built-in tab bar is a plain row of titles with the current one in bold, and sheets sit on a plain white layer. Give them your app's look with `bar` and `surface`. `bar` receives every tab and whether it is selected; wrap what you draw for each tab in `bar.link`, which switches tabs the same way the built-in bar does:

```rust
use leptoskit::native::Current;
use leptoskit_router::navigators::Tab;
use leptoskit_router::navigators::TabBar;
use leptoskit_router::navigators::Tabs;

pub fn navigator() -> Tabs<Route> {
	Tabs::new([
		Tab::root(Route::Today).title("Today"),
		Tab::root(Route::Notes).title("Notes"),
	])
	.bar(|bar: &TabBar<'_, Route>| {
		let tabs = bar.items().map(|(tab, selected)| {
			let link = bar.link(tab, Text(tab.label().to_owned()));

			if selected {
				link.class("font-bold").aria_current(Current::Page)
			} else {
				link.class("opacity-60")
			}
		});
		View()
			.role(Role::Navigation)
			.class("flex-row justify-around border-t p-2")
			.children(tabs.collect::<Vec<_>>())
	})
}
```

Your bar decides how the current tab looks, so mark it with `aria_current` too: a screen reader reads that out.

On a page the bar is navigation with links. In an app of its own, a bar that holds nothing but its tabs is the platform's tab bar to a screen reader, which counts them: "Notes, tab, 2 of 3".

`surface` receives the presentation and the route's screen, and returns the whole layer:

```rust
Stack::new()
	.present(Presentation::Sheet, |route| {
		matches!(route, Route::Compose(_))
	})
	.surface(|_, screen| {
		View()
			.class(
				"absolute inset-x-0 bottom-0 top-16 rounded-t-3xl bg-amber-50",
			)
			.child(screen)
	})
```

A drawer lists typed roots in a side panel. Open state lives on the router, so it survives re-renders. [`examples/file_routes`](https://github.com/leptoskit/leptoskit/tree/main/examples/file_routes) uses Stack at the root, Tabs under `(tabs)/`, and a Drawer under `settings/`.

Two built-in labels are in English. In another language, set the words on the drawer's button with `Drawer::menu_title`, and what a screen reader calls the stack's edge target with `Stack::back_title`.

### Deep links and system Back

`Navigation::open_url` turns an incoming URL into a typed route: `myapp://notes/42` and `/notes/42` both reach `Route::Note`. Custom schemes treat the host as the first path segment; `http(s)` uses the URL path and query. Prefer `open_url_with(..., OpenMode::Replace)` on cold start so Back leaves the app. Drain a host deep-link queue with `apply_activations` and the same open modes.

On native mounts, call `navigation.bind_system_back()` and export `leptoskit_system_back` so Android's Back gesture and Back button pop one route (`leptoskit new` wires both automatically). On the first route, Back leaves the app. Only Android sends system Back today; on other platforms the export is never called. Packaging still has to declare URL schemes; mobile inbound handlers beyond the host push queue remain a platform gap (see the [plugin inventory](../platforms/plugin-inventory.md)).

### Props

Pages and layouts receive props by name. Declare the ones you need, in any order, by reference or by value:

| Prop         | Page                                | Layout               |
| ------------ | ----------------------------------- | -------------------- |
| `route`      | the route's struct, such as `&Note` | the whole `Route`    |
| `navigation` | `&Navigation`, to navigate and link | `&Navigation`        |
| `children`   |                                     | `Children`; required |

A page whose route has no `#[derive(Route)]` struct has no `route` to receive. Any other parameter name is an error that names the file and line.

### Lazy routes and code splitting

Keep startup and primary screens eager, and annotate heavier route pages with `#[lazy]` (or `pub async fn page`) to split them into deferred `wasm-split` chunks on the web:

```rust
use leptoskit::prelude::*;

use crate::routes::Navigation;

#[derive(leptoskit_router::Route, Clone, Debug, PartialEq)]
pub struct Report {
	pub id: u64,
}

#[lazy]
pub fn page(route: Report, navigation: Navigation) -> Element {
	View().child(Text(format!("Report {}", route.id)))
}

#[component]
pub fn Loading(route: &Report) -> Element {
	Text(format!("Loading report {}…", route.id))
}
```

Lazy pages take `route` and `navigation` by value so their futures stay `'static`. While a chunk is loading in the browser, `Render::render` keeps outer layouts interactive, shows the route's `loading` / `#[component] Loading` export (or an empty `View()`), and discards stale completions if the person navigates away before the chunk finishes. When at least one route is lazy, `routes.rs` also emits `Route::is_lazy(&self)` and `Route::render_async(&self, &Navigation)` so SSR can `.await` lazy pages directly and preload their `wasm-split` chunks before streaming the response. On native targets without dynamic chunk loading, `#[lazy]` / `async` pages still resolve through the same router API.

## Typed parameters

A route with parameters declares one struct with `#[derive(Route)]`. Its name becomes the route's variant. A field named after a `[segment]` comes from the path; every other field comes from the query string:

```rust
use leptoskit_router::Route;

/// `src/routes/(tabs)/notes/[note].rs`, matching `/notes/:note`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Note {
	pub note: u64,              // the [note] segment
	pub highlight: Option<u32>, // ?highlight=
}
```

A field's type decides how it reads:

- `Option<T>` may be absent and is left out of the URL when it is `None`; an optional segment like `[[lang]]` needs one. A field named after a segment only ever reads from the path, so `/about?lang=fr` has no language.
- `Vec<T>` takes every value: the segments of a catch-all like `[...topic]`, or each repeat of a query key.
- Any other `T` is required, unless the field is `#[route(default)]`, which reads `T::default()` when the value is absent.

Every `T` implements `FromStr` and `Display`. The path decides whether a route matches: a path value that doesn't parse means the URL doesn't match that route, so `/notes/draft` falls through to `+not-found.rs` when `note` is a number. A query value that doesn't parse is ignored, as if it were absent, so `/notes/42?highlight=x` is note 42 with no highlight. A required query field, one that isn't an `Option`, a `Vec` or `#[route(default)]`, still needs a value that parses, or the route doesn't match. Route structs derive `Clone`, `Debug` and `PartialEq`, because the `Route` enum does.

A static route doesn't need a struct; its name comes from its path, so `/sign-in` is `Route::SignIn` and `/` is `Route::Index`. Declare a unit struct to choose another name: `pub struct Today;` in `(tabs)/index.rs` makes `/` `Route::Today`.

## Using the routes

```rust
use leptoskit_router::Routable;

use crate::routes::Compose;
use crate::routes::Note;
use crate::routes::Route;

let route = Route::parse("/notes/42?highlight=3")?;
assert_eq!(
	route,
	Route::Note(Note {
		note: 42,
		highlight: Some(3)
	})
);

let reply = Route::from(Compose { reply_to: Some(42) });
assert_eq!(reply.href().as_str(), "/compose?reply_to=42");
```

`Route::parse` reads any URL the way a browser does, so a link someone typed or shared always reaches a route: a stray `%`, as in `/map?near=100%`, stays as it is, escapes that aren't UTF-8 become `�`, and `.` and `..` segments are resolved.

A URL path can't hold an empty segment, `.` or `..`: browsers drop or resolve them. So `href` never writes one, and never starts with `//`, which would name another site. An optional segment holding such a value is left out, so `About { lang: Some(String::new()) }` links to `/about`; a required segment or catch-all value holding one ends the path there, so `Section { section: String::new() }` links to `/settings`.

`routes.rs` also checks that each route struct still has a field for every segment of its file name. Rename `[note].rs` without renaming the field, and the build fails with "`Note` needs a field named `note`" before anything runs.

## Rendering and navigating

`routes.rs` defines `Navigation`, the app's router. It holds the current route, and `render` returns that route's page inside its layouts:

```rust
use crate::routes::Navigation;
use crate::routes::Note;
use crate::routes::Route;

let navigation = Navigation::new(Route::Notes);
let screen = navigation.render();

navigation.navigate(Note {
	note: 42,
	highlight: None,
}); // remembers /notes
navigation.replace(Route::You); // in place
navigation.back(); // returns to /notes
```

A link is a pressable that navigates. On the web it renders as an `<a href>`, so it can open in a new tab and crawlers can follow it, while a plain click stays in the app:

```rust
#[component]
pub fn Page(navigation: &Navigation) -> Element {
	navigation
		.link(
			Note {
				note: 42,
				highlight: None,
			},
			"Open note 42",
		)
		.child(Text("Note 42"))
}
```

The current route is a reactive signal. Natively, the host renders again after each event, so give it the router's render function: `leptoskit::guest::mount(move || navigation.render())` (or `UIKitHost::new(mtm, move || navigation.render())` when embedding a backend directly). Earlier routes stay in memory for `back`.

In the browser, turn on `leptoskit_router`'s `web` feature and start from the page's URL. The router then adds a history entry for each navigation and follows the back and forward buttons:

```rust
let navigation = Navigation::from_browser()?;
leptoskit::web::mount_element_to_body(move || navigation.render()).forget();
```

`leptoskit::web::mount_element_to_body` tracks reactive signals read inside the closure, updates the DOM in place when the route or app state changes, and keeps what each screen [remembers](shared/state.md#keep-a-screens-own-state-across-rebuilds) until you leave it.

`from_browser` fails only when the page's URL matches no route, which can't happen with a root `+not-found.rs`.

To serve the app under a sub-path, such as `/app/` on a shared domain, name it with a `<base href>` in the page's `<head>`, ending in `/`:

```html
<base href="/app/" />
```

The router then matches the part of the path after it, so `/app/notes/42` is the `Note` route, and every link it renders and every history entry it adds starts with `/app/`. Load your own files with relative URLs, such as `pkg/app.js`, so they resolve against the base too. Without a `<base>`, the app is at the root of its site. This only applies in a browser: native apps have no URL.

### The tab's title

Give every screen a name with `leptoskit_router::set_title`, right where the app renders the current route:

```rust
fn title(route: &Route) -> &'static str {
	match route {
		Route::Kit => "Kit · Field",
		Route::Platforms => "Platforms · Field",
		_ => "Field",
	}
}

leptoskit_router::set_title(title(&navigation.current()));
leptoskit::web::render(navigation.render())
```

On the server that is the page's `<title>`, in place of the one the app's shell set before. In the browser it follows the route, so the tab and its history entries say where the person is. Native windows keep the title they were opened with for now, and phones show none.

### Say which screen it is

When a screen changes, someone who doesn't see it has to be told where they are. The router does that, and a screen needs only a title and a level 1 heading, `Heading(1, "Kit")`:

- **Web:** a browser has a screen reader say the title of each page it loads, but going from one route to another loads nothing. Once the new screen shows, the router has its title said, or its level 1 heading when the title stays the same. It says nothing for a screen whose heading your app focuses, because that is read out already.
- **iOS and Android:** the cursor of VoiceOver or TalkBack moves to the new screen's level 1 heading. After a press on a tab it stays on the tab, as in the phone's own tab bars. After going back it moves to the link that was followed from the screen, if that is still there, so someone in a long list goes on from where they were.
- **macOS, Windows and Linux:** the screen reader says the heading, and the keyboard stays where it is.
- **Terminal:** the cursor waits on the heading until the next key.

A heading that shows once its data is there is said then. A change of the query alone, such as a filter, says nothing.

## Generating `routes.rs`

`leptoskit dev`, `leptoskit build` and `leptoskit native` regenerate `routes.rs` before they compile, and write it only when the routes changed. After adding a route outside those commands, run the router plugin's command:

```bash
leptoskit plugin:router routes
```

It writes the module and lists every route, most specific first. The file is committed, so a fresh clone compiles with plain `cargo build`, and rust-analyzer sees ordinary Rust. In CI, fail when someone forgot to regenerate it:

```bash
leptoskit plugin:router routes --check
```

Formatting doesn't count as a change, so rustfmt can format `routes.rs` like any other file. leptoskit never overwrites a `routes.rs` it didn't write.

Per-platform route files and folders, such as `index.web.rs` or `home.ios.rs`, are planned as an opt-in extension and are rejected for now.
