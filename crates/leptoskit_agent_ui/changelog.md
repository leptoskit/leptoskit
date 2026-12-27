# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_agent_ui` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Give agent interfaces a grammar the server understands

_Owner:_ Ifiok Jr. · _Introduced in:_ [3366ade](https://github.com/leptoskit/leptoskit/commit/3366ade3771d1d509a4487659316babe8d95f3ca) · _Last updated in:_ [29386e6](https://github.com/leptoskit/leptoskit/commit/29386e67d9191c32dca980b00e6807cb3f90334d)

An app can now declare the actions a document's buttons may send, check a document before showing it, and compose for the app version the user has installed. Nothing an existing app calls has changed.

- `AgentUi::action(ActionSpec)` declares an action and the fields it takes. The reference teaches the agent each one, a button that names anything else is refused, and a button whose value does not fit yet waits disabled. `ActionSpec::check` checks the value again on a server.
- `AgentUi::inspect` reads a whole document without rendering it, hidden branches included: the actions, data, functions, links, and words it uses, and what is wrong with it.
- `AgentUi::capabilities` is a short text an app sends its server. `AgentUi::narrowed` limits the server's reference and checks to it. `AgentUi::grammar` returns the reference as data.
- New components: `Each`, `Item`, `Tabs` with `Tab`, `Details`, `Badge`, `Gauge`, `Sparkline`, `Heatmap`, `Select`, `DateField`, `Checklist`, and `EditList`, which edits a number beside every name and sends only what changed.
- `Chart` draws `rows`, stacks its series with `stacked`, and compares them with a `target`. `Stat` takes a `trend`, `NumberField` takes `min`, `max`, and `format`, `TextField` takes `max`, and `DataTable` takes `dates`.
- Formulas take records, `{from: account, amount: 20}`, and gain `take`, `where`, `find`, `sort_by`, `totals`, `keys`, `values`, `date`, and `days_between`. `date` writes a whole date, a month, or only the day, for a chart of a month's days.
- Reading a field of `null` gives `null`, `<Show>` evaluates its content only while its condition holds, and `date` takes a list, so a document copes with data that has no rows yet. `sum`, `avg`, `min`, and `max` leave `null` out, and nothing is above or below it.
- `AgentUi::currency` fixes the currency every amount shows in, `AgentUi::finish` restyles what a built-in component draws, `AgentUi::pickers` uses the platform's own picker for `Select`, and `Prop` takes `one_of`, `range`, `whole`, and `max_chars`.
- A button's label works out the formulas in it, `Move {money(amount)}`, and follows them. `Component::label` gives an app's own component the same.
- A long name under a chart is cut to its bar's width instead of running into the next one.
- Month names under a narrow chart are written under every second or third bar instead of being cut to a letter or two.
- A bar below zero has its value written above the line, and a row below zero has a colour of its own. A chart with a `target` leaves out the values its line would cross.
- `Heatmap` ranks its squares, so one large day no longer leaves the rest alike, and `<Row equal>` gives its items one height as well as one width.
- `<Each wrap>` inside a `<Row>` wraps instead of running off a phone's edge, and a pie of percentages writes each one once.
- A `Stat` whose `delta` is zero shows it quietly, without an arrow.
- A long sentence with a formula or a link in it wraps inside its card, and a `NumberField` for money starts as `4.50`.
- A document that grows when the user presses something now stays within `Limits::max_nodes` too.
- `Text` tags in a `<Row>`, one to a line, are the row's items, so a heading written that way stands above its column. A `class` such as `flex-1` also holds for a component that follows a variable.
- A `DataTable` gives a column with long words more of the width and sets amounts to the right, `Progress` and `Gauge` write a share once as `42%`, and an input inside a `Card` has a line around it.
- `AgentUiViews` draws the new inputs in MCP Apps hosts.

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

### Features

- **Formulas are held to a total size, not just a step count.** A formula such as `repeat(repeat(range(1000), 1000), 1000)` used to make the evaluator build each clone before any limit was checked, so a short formula in a document from an agent could ask the host for gigabytes of memory and crash the app. The evaluator now counts every value a formula builds against a total byte budget and refuses the formula, as a diagnostic, before anything is cloned or joined. The budget is the new `Limits::max_formula_bytes` field, 64 KiB by default (16× the largest value an input may hold), which you can raise or lower per `AgentUi`. Formulas that stay within the existing limits evaluate exactly as before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1285](https://github.com/leptoskit/leptoskit/pull/1285)

#### Show agent interfaces inside AI chat apps

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1430](https://github.com/leptoskit/leptoskit/pull/1430)

An agent connected over MCP can now show the person the same interfaces it writes in your app: figures, charts, and sliders that explore a what-if, drawn inside the conversation by any MCP Apps host.

- `leptoskit_mcp`'s new `agent-ui` feature (`mcp-agent-ui` in `leptoskit`) adds `AgentUiViews`. `ServerBuilder::agent_ui` registers its widget and render tool, `.ui(views.uri())` links a tool to it, and `AgentUiViews::result` builds the tool's result. The server renders the document to HTML, because these hosts do not run WebAssembly, and the widget asks it to render again when the person changes an input. Buttons with `action="ask"` send their value to the conversation. The HTML travels in the result's `_meta`, which hosts keep out of the model's context, and problems in the document go back to the agent in the result's text.
- The widget completes the MCP Apps handshake (`ui/initialize`, then `ui/notifications/initialized`), follows the host's light or dark theme and its colour variables, and reports its height with `ui/notifications/size-changed`.
- `DynamicTool::visibility(ToolVisibility::App)` sends `_meta.ui.visibility: ["app"]`, so hosts keep a tool that only a widget calls out of the model's list.
- `format="money"` no longer assumes dollars: `<Stat>`, `<Chart>`, `<Slider>`, `<Stepper>`, `<Progress>` and `<DataTable>` take a `symbol` prop, such as `symbol="£"`, so a chart of pounds says so on its axis.
- `AgentUi::set_input` sets an input variable as a control would, and `Value::to_json` writes a value as JSON.
- Controls in agent documents name what they change in `data-agent-bind`, `data-agent-set`, `data-agent-to`, `data-agent-action`, and `data-agent-value`, which `Element::data` adds to server-rendered HTML. Native backends and the wasm client leave them out.

#### Port reactive runtime and wire causal observability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1173](https://github.com/leptoskit/leptoskit/pull/1173)

Core UI, routing, hooks, plugin, and app crates now run on `leptoskit_reactive` instead of `reactive_graph`, `reactive_stores`, and `any_spawner`, removing `wasm-bindgen` imports completely from native Wasm guests (verified on `hooks_guest_probe`, `agent_ui_guest_probe`, `soundboard_example`, and `leptoskit` with `guest,devtools`).

Causal reactive graph snapshots and zero-PII flight-recorder breadcrumbs are now wired end to end:

- `leptoskit_log` panic reports include recent reactive flight-recorder breadcrumbs with exact `file:line:col` call sites and zero signal values.
- `leptoskit_apm` snapshots carry zero-PII `ReactiveEvidence` breadcrumbs.
- `leptoskit_devtools_protocol`, `leptoskit_plugin_devtools`, and `leptoskit_devtools` expose live reactive graph nodes, edges, causal execution triggers, dependency cycles, disposal records, use-after-dispose violations, and flight-recorder trails.
- `leptoskit mcp` adds `inspect_reactive_graph`, `why_rendered`, and `flight_recorder` tools and surfaces reactive cycles and use-after-dispose faults in `runtime_errors`.
- `leptoskit_reactive` adds `ArcField<T>`, `From<T>` / `From<&str>` conversions on `Signal<T>`, callable write syntax on `WriteSignal` / `ArcWriteSignal`, and a transitional `leptos-bridge` feature (enabled only for web/query builds, never for native guests).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Changed

#### No package-specific changes were recorded; `leptoskit_agent_ui` was updated to 0.4.0 as part of group `release`.
