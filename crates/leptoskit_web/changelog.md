# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-05)

### Features

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

#### Add `leptoskit_web` zero-Tachys DOM, SSR, and Axum runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1176](https://github.com/leptoskit/leptoskit/pull/1176)

Introduces `leptoskit_web` as the owned web runtime for `leptoskit`, with zero dependency on `leptos`, `tachys`, `leptos_meta`, `leptos_axum`, `reactive_graph`, `hydration_context`, or `any_spawner`:

- **DOM & Reconciliation (`dom`, `vdom`, `semantics`, `styles`):** Compiles `leptoskit_native::Element` directly to semantic HTML, ARIA attributes, `<label for>`, inline SVG drawings, and deterministic scoped Tailwind CSS with a keyed LIS reconciler, `Element::memo` subtree short-circuiting, controlled input restoration, and both a browser `web_sys` backend (`csr`/`hydrate`) and a host-testable `MemoryDom` driver.
- **Async SSR & Hydration (`ssr`, `suspense`, `html`):** Provides XSS-safe HTML/attribute/JSON script escaping, `ShellOptions` with CSP nonces, `MetaContext`, `SuspenseContext` + `ErrorBoundary`, `MemorySharedContext::wait_idle()` settling, and single-pass hydration with `FlightRecorder` mismatch breadcrumbs.
- **Islands & Code Splitting (`islands`, `split`):** Global island registry, `<lk-island>` SSR serialization, eager and lazy hydration, and fallible `SplitLoaderError` helpers.
- **Axum 0.8 Integration (`axum`):** Direct `ResponseOptions`, `RequestParts`, `redirect`, `render_app_async`, and `LeptoskitRoutes` without `leptos_axum`.

#### Add native Form, HiddenInput, and named form controls

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1254](https://github.com/leptoskit/leptoskit/pull/1254) · _Closed issues:_ [#763](https://github.com/leptoskit/leptoskit/issues/763)

Adds first-class cross-platform form primitives and HTML form attributes so forms round-trip cleanly through web SSR/CSR (including progressive enhancement without JavaScript) and coordinate submission natively:

- `Form()` (`NativeKind::Form`) renders `<form>` on web with safe `action`, `method` (`FormMethod`), `enctype` (`FormEnctype`), `novalidate`, and `on_submit` (preventing default only when handled). On native surfaces, pressing a descendant `Button::submit()` dispatches `NativeEvent::Submit` to the enclosing `Form`.
- `HiddenInput(name, value)` (`NativeKind::HiddenInput`) renders `<input type="hidden">` on web and stays non-visual on native hosts.
- `Button::submit()` / `Button::button_type(ButtonType::{Button, Submit, Reset})` and `name`/`value` support on `Button`.
- `.name(...)`, `.required(...)`, `.pattern(...)`, `.value(...)` (for `Checkbox`, `Radio`, `Switch`, `HiddenInput`, `Button`, including checkbox groups like `repositories[]`), and `.indeterminate(...)` on `Checkbox` (`aria-checked="mixed"` + live DOM `.indeterminate`).
- Upgrades `leptoskit_form` (`input`, `submit_button`, and new `form_element`) to emit named, required inputs, `<button type="submit">`, and `<form>`.

#### The web renderer keeps memoized rows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1236](https://github.com/leptoskit/leptoskit/pull/1236)

A browser screen built again keeps every `Element::memo` subtree it already shows when its dependencies are unchanged, as the native guest does. It neither builds, compiles nor compares the subtree. A scrolled virtual list now does the work of the rows that scroll in rather than of every row it shows: in the web arena's autoscroll, script time is down 31% and total time 11%.

A subtree tied to the rest of the screen is always built: one holding a value bound with `text_from`, an id, a text field or other input, a focus, scroll or reveal request, or an overlay. So is one whose parent now disables or hides it. A memoized element that a disabled or hidden parent wraps now shows that state, which it did not when only its dependencies were compared.

Only an element that can scroll listens for scroll events, rather than every element inside one with a scroll handler. Scroll events reach only the element that scrolls, so every row of a list attached and detached a listener it never used.

`leptoskit_native::memo` is public for renderers that keep what they show. `memo::keep` opens a render that skips the elements it names, and `memo::release` closes it. `Element::shown_memo` names an element for the next render. `Tailwind::may_scroll` is now public.

- **Web style scopes are classes.** An element's style scope is now a class (`class="… lk-<hash>"`), and its rules select `.lk-<hash>`. `data-lk-style` stays on every styled element as a bare marker. A browser that adopts a sheet of new attribute rules restyles every element with that attribute, while new class rules restyle only the elements with those classes. A scrolled list adds a sheet for the rows that scroll in, so it restyled the whole screen on every step: in the web arena's autoscroll, style time is down 32% and total time 6%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1252](https://github.com/leptoskit/leptoskit/pull/1252)

### Fixes

#### Restore browser overlays, focus, and radio scoping

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1253](https://github.com/leptoskit/leptoskit/pull/1253)

`leptoskit_web`'s browser renderer now executes the post-commit pass flagged by `TreeScan` after every mount, hydration, and reactive patch:

- `Modal` dialogs open and close in the browser's top layer (`showModal()` / `close()`), trap Tab focus inside the dialog, focus `initial_focus` elements, and dispatch `NativeEvent::Dismiss` on Escape (`cancel`), browser-initiated `close`, and backdrop clicks.
- `Popover` surfaces synchronize with `showPopover()` / `hidePopover()`, position beside their anchor with RTL mirroring and viewport scroll/resize tracking, bind anchor buttons with `popoverTargetAction="hide"`, and dispatch `NativeEvent::Dismiss` on light-dismiss `toggle`.
- `focused`, `focus_request`, `scroll_offset`, and `reveal` directives run in browser post-commit passes, respecting `prefers-reduced-motion`.
- Unnamed `Radio` inputs carrying `data-lk-radio-group` receive per-root scoped `name` attributes and restore sibling checked state on controlled updates, while preserving any explicit `name` attribute.

#### Web labels lay out as blocks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1233](https://github.com/leptoskit/leptoskit/pull/1233)

A `Text` holding only its own words now renders with `display:block` instead of as a flex container, unless something arranges its words: a typed or utility flex direction, wrap, gap, justification, child or content alignment, or a grid. As a flex container its words sat in an anonymous flex item, one more layout object for every label. The two lay out the same, because that item stretched across the label as a block's lines do. A screen of changing labels now lays out a third faster: in the web arena's ticker, layout time is down 33% and total time 17%, level with React Native Web's layout.

`Tailwind::arranges_children` tells whether any utility in a class list arranges an element's children rather than the element itself.

#### Browser renders add only new styles and keep listeners

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1230](https://github.com/leptoskit/leptoskit/pull/1230)

A browser root mounted with `mount_element_to`, `mount_element_to_body`, or `hydrate_element_body` no longer rewrites the whole `<style data-lk-styles>` element on every render. Each style scope is parsed once: the scopes a render adds go into one new constructed stylesheet adopted after the others, and a render skips building CSS for scopes the page already has. The root keeps the scope it first rendered with, so its base defaults no longer change, and restyle the whole page, when a scope comes or goes. A browser without constructed stylesheets still gets one `<style data-lk-styles>` element.

Elements keep their DOM listeners across renders: a render that brings new handlers swaps what the listeners call instead of removing and adding them. Children are only reordered when a render moved or inserted one.

In the web arena against the previous renderer, autoscroll spends 60% less time on style and 20% less in total, and the ticker 11% less in script.
