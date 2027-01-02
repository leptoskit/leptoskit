# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Page views no longer store the page's address

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1936](https://github.com/leptoskit/leptoskit/pull/1936)

Product analytics kept the full address of every page view, with its query, its title, and the full address of the page someone came from. Those can hold ids, names, and what someone searched for. Now a view says which route was shown, such as `/notes/:note`, and nothing about which note.

Name the route when the client starts:

```rust
web::init(web::Options {
	route: leptoskit_router::page_pattern::<Route>,
	..web::Options::default()
});
```

Until an app does that, its views are counted without a page. The service also drops addresses that arrive from older clients and scripts, so updating the service is enough to stop storing them. A script that records pages sends the route's pattern as `$lk_route`. It is stored as `$pathname`, so saved insights and filters keep working.

**Addresses that are already stored stay as they are.** To remove them, run this on the analytics database. It can't be undone, and top pages from before then are lost. On SQLite:

```sql
UPDATE events SET properties = json_remove(properties, '$."$current_url"', '$."$pathname"', '$."$title"', '$."$referrer"');
UPDATE sessions SET entry_url = '', exit_url = '', entry_pathname = '', exit_pathname = '';
```

On Postgres:

```sql
UPDATE events SET properties = (properties::jsonb - '{$current_url,$pathname,$title,$referrer}'::text[])::text;
UPDATE sessions SET entry_url = '', exit_url = '', entry_pathname = '', exit_pathname = '';
```

One load of a page also counted as two views in an app that uses `leptoskit_router`, because the router rewrites the page's history entry when it starts. A view now counts when the path changes, so changing only the query is no longer a view either. Expect page view counts to fall by about half for such apps, and bounce rates to rise to what they really are.

`Href::pattern` and `leptoskit_router::page_pattern` name a route without its parameters.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

#### Native apps say which screen you came to

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1649](https://github.com/leptoskit/leptoskit/pull/1649)

Going to another screen, or back, said nothing to someone who doesn't see it. Now the new screen's level 1 heading is where a screen reader goes. On iOS and Android, VoiceOver and TalkBack move to it. On macOS, Windows and Linux the screen reader says it, and in a terminal the cursor waits on it. A press on a tab leaves the screen reader on the tab, as in a phone's own tab bars.

`Element::focus_on` does the same for any `Text` on a computer, where it did nothing before. A router of your own can provide `leptoskit_native::Arrival` as context for the same effect.

- **A native app's tab bar is one to screen readers.** The router's tabs were links to VoiceOver, TalkBack and the screen readers of computers, as they are on a page. In a native app they are tabs now, in a tab bar that says how many there are and which one is selected: "Notes, tab, 2 of 3". A bar of your own gets the same as long as it holds nothing but its tabs. On the web nothing changes: the bar is navigation with links. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1650](https://github.com/leptoskit/leptoskit/pull/1650)
- **`set_title` titles a server-rendered page too.** `leptoskit_router::set_title` did nothing on the server, so an app had to title its page a second way there or serve every page under one name. With the `ssr` feature it now writes the `<title>` of the page that is being rendered. Call it where the app renders the current route, and the server and the browser agree on the name of every screen. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1639](https://github.com/leptoskit/leptoskit/pull/1639)

#### Tab bars and drawers tell screen readers where you are

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1584](https://github.com/leptoskit/leptoskit/pull/1584)

A screen reader now hears that the built-in tab bar and drawer are navigation and which entry is the current one, and a drawer's button says whether its panel is open. The current entry is also in bold, not only brighter.

Each tab opens at the top. A layout with one `ScrollView` around every screen used to open the next tab as far down as the last one was scrolled, with its title out of sight.

A screen that is taller than the room above the bar no longer runs under the bar when the layout is a `ScrollView`.

New: `Tabs::class` colors the screen and the bar together, `Drawer::menu_title` and `Stack::back_title` change the two English labels, and the stack's edge target is on the right in right-to-left languages.

- **Screen readers hear which route you came to.** When a web app goes to another route, the browser loads nothing and tells a screen reader nothing, so a pressed link seemed to do nothing. The router now has it say the title of the new screen, or its level 1 heading when the title stays the same. It waits up to a second for a screen that loads its data first, and says nothing when only the query changes or when the app focuses the new heading, which is read out anyway. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1638](https://github.com/leptoskit/leptoskit/pull/1638)

### Fixes

#### Going back leads to the link that was opened

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1754](https://github.com/leptoskit/leptoskit/pull/1754)

In a native app, going back moved a screen reader's cursor to the heading of the screen, and someone in a long list had to find their place again. It now moves to the link they had followed, or to the heading when the link is gone. Links in a `For` are built later, and there it is still the heading.

`Arrival::lead_to` is new, for an app with a router of its own.

#### Each page keeps its own remembered state

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1747](https://github.com/leptoskit/leptoskit/pull/1747)

A component that calls `remember` and is used on two pages carried its value from one page to the next: text typed into a search box on one page showed up in the box on another, and an open menu stayed open. Generated routes now keep a value for each page, and a layout keeps its own as before. Run `leptoskit routes` once to update `routes.rs`.

An app that writes its `Render` by hand can wrap each page in the new `remember::within`.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Features

#### Cut Wasm bundle size and runtime overhead across crates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1466](https://github.com/leptoskit/leptoskit/pull/1466)

Reduces Wasm binary size and runtime overhead across the LeptosKit stack:

- Removes `url` (`idna` / ICU tables) from `leptoskit_router` and `leptoskit_plugin_http` on `wasm32`, and removes `parking_lot` from `leptoskit_reactive` and `leptoskit_web` on `wasm32`.
- Gates `#[track_caller]`, `flight_recorder`, and arena tombstones in `leptoskit_reactive` behind the opt-in `diagnostics` feature, switches `SourceSite::file` to `Cow<'static, str>`, and avoids `Vec` allocations on `Store` field hits.
- Fixes `leptoskit_web` hydration SSR style duplication, latches `lift_splash_after_render`, gates `MemoryDom` out of `wasm32`, fixes `props_changed` / `bindings.text` / allocation-free hydration child walking, and outlines `Pattern::href` and high-fanout `Element` builders.
- Adds a release guest `Tailwind::from_guest_raw` fast path, drops workspace-wide `serde_json/float_roundtrip`, caches `leptoskit_skribble` rough drawings, inlines simple `leptoskit_l10n` plural rules, gates `leptoskit_agent_ui` prompt docs behind `reference`, and tightens `leptoskit_cli` release/guest profiles and `.ttf`/`.otf` precompression.

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Breaking changes

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

### Features

#### Port reactive runtime and wire causal observability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1173](https://github.com/leptoskit/leptoskit/pull/1173)

Core UI, routing, hooks, plugin, and app crates now run on `leptoskit_reactive` instead of `reactive_graph`, `reactive_stores`, and `any_spawner`, removing `wasm-bindgen` imports completely from native Wasm guests (verified on `hooks_guest_probe`, `agent_ui_guest_probe`, `soundboard_example`, and `leptoskit` with `guest,devtools`).

Causal reactive graph snapshots and zero-PII flight-recorder breadcrumbs are now wired end to end:

- `leptoskit_log` panic reports include recent reactive flight-recorder breadcrumbs with exact `file:line:col` call sites and zero signal values.
- `leptoskit_apm` snapshots carry zero-PII `ReactiveEvidence` breadcrumbs.
- `leptoskit_devtools_protocol`, `leptoskit_plugin_devtools`, and `leptoskit_devtools` expose live reactive graph nodes, edges, causal execution triggers, dependency cycles, disposal records, use-after-dispose violations, and flight-recorder trails.
- `leptoskit mcp` adds `inspect_reactive_graph`, `why_rendered`, and `flight_recorder` tools and surfaces reactive cycles and use-after-dispose faults in `runtime_errors`.
- `leptoskit_reactive` adds `ArcField<T>`, `From<T>` / `From<&str>` conversions on `Signal<T>`, callable write syntax on `WriteSignal` / `ArcWriteSignal`, and a transitional `leptos-bridge` feature (enabled only for web/query builds, never for native guests).

#### Support #[lazy] and async pages in file routes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1322](https://github.com/leptoskit/leptoskit/pull/1322) · _Closed issues:_ [#771](https://github.com/leptoskit/leptoskit/issues/771)

- Add `leptoskit_router::__private::render_lazy` with instant noop-poll for already-loaded chunks, reactive completion updates, and stale-navigation cancellation.
- Recognise `#[lazy]`, `#[leptos::lazy]`, `#[wasm_split]`, and `async fn` on route `page`/`Page` exports in `leptoskit_router_codegen`, wiring optional `loading`/`Loading` fallbacks in `Render::render` and emitting `Route::is_lazy` and `Route::render_async` for SSR `wasm-split` chunk preloading.
- Report a clear diagnostic when a lazy/async page takes `route` or `navigation` by reference instead of by value.

### Fixes

- **Stack sheets and modals keep readable text in dark.** The stack navigator's sheet and modal layers set their text colour with their background (`text-slate-900`, `dark:text-slate-100`), so a screen they present no longer inherits the platform's default dark text on the dark layer. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1446](https://github.com/leptoskit/leptoskit/pull/1446)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### File-route navigators, deep links, and system Back

_Owner:_ Ifiok Jr. · _Introduced in:_ [bbc358b](https://github.com/leptoskit/leptoskit/commit/bbc358babf47a0c482e74527c7011408f620dfe8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Layouts can export `navigator()` returning a typed `Stack`, `Tabs`, or `Drawer`. Folder groups like `(tabs)/` stay URL-less; the navigator return value chooses the chrome. Tab and drawer roots are `impl Into<Route>`, not string names. Stacks can present matched routes as a sheet or modal above the previous screen, and optionally offer an edge hit target for Back.

`Navigation::open_url` / `open_url_with` turn incoming URLs into typed routes (custom schemes and `http(s)`). `apply_activations` drains a host deep-link queue into the router. `bind_system_back` and `leptoskit_system_back` let Android system Back pop router history when the host offers it. Generated Android activities call into that path before finishing.

[`examples/file_routes`](https://github.com/leptoskit/leptoskit/tree/main/examples/file_routes) shows Stack + Tabs + Drawer, deep links, and Back. True UIKit interactive-pop and AppKit history swipe still need host presentation; the guide names those gaps.

- **Your own tab bar and sheet surface.** `Tabs::bar` draws the tab bar with your own components instead of the built-in row of titles. It receives a `TabBar` with each tab and whether it is selected, and `TabBar::link` wraps whatever you draw in a link that switches tabs the same way the built-in bar does. `Stack::surface` draws the layer a modal or sheet route sits on, so it can use your app's paper and corners instead of plain white. Both keep the built-in test ids. `Tabs`, `Navigator`, and `IntoNavigator` now require `'static` route types, as `Router` already did. _Owner:_ Ifiok Jr. · _Introduced in:_ [f2e45e3](https://github.com/leptoskit/leptoskit/commit/f2e45e355aedd42747a69086a8925e37380fdb9c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Set the browser tab's title.** `leptoskit_router::set_title("Plans · Admin")` names what the person is looking at. On the web it sets the document's title, so the tab and the history entry follow the screen as the person moves around without a page load. A server-rendered page still writes its first title in its own `<title>`. Native windows keep the title they were opened with for now, and on a phone it does nothing. _Owner:_ Ifiok Jr. · _Introduced in:_ [edcb32f](https://github.com/leptoskit/leptoskit/commit/edcb32f5b4424abc33d17a784c8afb896ea06a14) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

### Fixes

- **Keep the file router's SSR module and Axum dependencies on native targets, so enabling all features in browser and Wasm guest builds does not pull in native networking.** _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **SSR apps now register every file route with `leptos_axum`, and the server render reads the request URL instead of always opening on Home.** _Owner:_ Ifiok Jr. · _Introduced in:_ [363c36e](https://github.com/leptoskit/leptoskit/commit/363c36ed87c461f093d2a4c53a090ef8606f9228) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_router: typed file routes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_router` is the runtime behind leptoskit file routes: each file in `src/routes/` becomes a variant of one generated `Route` enum, so URLs are parsed into typed values and links are written from them, and the two cannot drift apart.

`leptoskit dev`, `leptoskit build`, and `leptoskit routes` generate the enum; the app then holds a `Router` to read the current route, `navigate`, `replace`, go `back`, and build links that render as real `<a href>` links on the web. Each page renders inside the layouts of the folders above it. Natively the history lives in memory; the `web` feature keeps the browser's address bar and back button in step. Routes match from most to least specific, and parameter structs use `#[derive(Route)]`.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
