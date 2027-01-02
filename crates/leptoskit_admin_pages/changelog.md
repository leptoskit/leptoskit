# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### See and resolve crashes in the admin and with `lk crashes`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1970](https://github.com/leptoskit/leptoskit/pull/1970)

The admin's Analytics area has a Crashes page. It lists the crashes your app reported, grouped by cause, the latest first. A crash's page shows its stack, its versions, and its newest reports, and there you can resolve, ignore, or delete it.

`lk crashes` shows the same in the terminal while `leptoskit dev` runs in your project:

```sh
lk crashes
lk crashes show <id>
lk crashes resolve <id> --version 1.4.1
```

`lk mcp` has a `crashes` tool, so your coding agent can read them. It can't change them.

### Fixes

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

### Fixes

- **Wrap admin toolbar controls on narrow phones.** The admin toolbar wraps its controls onto another row when they need more room on narrow phones. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1469](https://github.com/leptoskit/leptoskit/pull/1469)
- **Match the admin to Skribble's Notebook look.** The admin now uses the same colours and lettering as the website, docs and Cloud: white paper, indigo ink, a yellow main button, and Skribble Noto for everything you read. Text is a little larger, the edges of inputs and buttons are easier to see, and the focus ring is a dashed line clear of the control. A device that asks for more contrast gets its own system lettering. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1542](https://github.com/leptoskit/leptoskit/pull/1542)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_admin_pages` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

- **Compose a notification to everyone except some people.** In the notification composer, a sentence made only of _unless_ clauses ("Everyone, unless subscribed to `terms.accepted` or whose plan is free") now saves as `SendTarget::EveryoneExcept`, and so does a condition written by hand as one `!( … )` around the whole. It is a broadcast whatever it counts to: the meter says it needs the broadcast role, and sending needs that role, a fresh sign-in and the count typed. The Workings, the copied Rust, the send list and the results say who it leaves out. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1200](https://github.com/leptoskit/leptoskit/pull/1200)

#### The admin's Users area uses the shared operator screens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1378](https://github.com/leptoskit/leptoskit/pull/1378)

The admin's Users pages are now `leptoskit_auth_ui`'s operator screens, the same ones LeptosKit Cloud's console shows for an app it hosts, and the admin gains Organizations pages beside them.

- `/_leptoskit/admin/users`, `/users/{id}`, `/organizations` and `/organizations/{id}` mount `operator::Users`, `User`, `Organizations` and `Organization`. The rail and search have Organizations, and a main site without organizations says how to turn them on.
- The screens call `/_leptoskit/admin/api/operator/*`, which passes each call on to the main site's `/auth/operator/*` with the signed-in admin's own access token. Only an admin may call it, and only for paths of plain segments. A change must come from the admin's own pages and needs a sign-in from the last five minutes. When it's older, or the main site asks for a fresh sign-in, the answer is `reauthenticate`, and the screens' **Sign in again** goes to the main site and back to the page.
- `POST /_leptoskit/admin/api/users/{id}/{action}` is gone, with the pages' server-drawn account model (`model::users::Account`, `UserRow`, `Action`, `ActivityRow`). `model::users::Users` now says which screen and whether the admin can reach the main site.

#### The admin's Users area helps people with their accounts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1262](https://github.com/leptoskit/leptoskit/pull/1262)

The admin has a **Users** area: search the main site's accounts by address or ID, open one to see how it signs in, its devices with places, and its recent activity, and act on it as support: disable it with a reason for a while or until enabled, enable it, unlock it, reset its two-step verification, delete it once its address is typed, or sign in as its owner for an hour to see what they see.

- The admin keeps no copy of the accounts. It calls the main site's `/auth/operator/*` routes with the signed-in admin's own access token, so the main site checks they're one of its operators on every call.
- Turn it on with `MainSite::operate(true)`, or `lk admin serve --operate`, once the admin's registration has the `operate` scope. The admin then asks for the scope and keeps the token, sealed, beside its session. Until then the area explains what to set.
- Every change asks for a sign-in at the main site from the last five minutes first, as a broadcast does. Operators' own accounts offer nothing to do, and what support did shows in the account's activity as **by support**.
- Each card's Workings drawer shows the call behind it and the `Operator` method that does the same from the main site's code.
- The confirm sheet can keep its line of text for every choice (`Ask::for_every_choice`), for a reason asked whatever the period.

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

### Fixes

#### Prefix the notifications service's tables

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1204](https://github.com/leptoskit/leptoskit/pull/1204)

Four of the notifications service's tables had names an app could easily have used for one of its own. They are renamed:

| Before                 | After                               |
| ---------------------- | ----------------------------------- |
| `notifications`        | `notification_messages`             |
| `sends`                | `notification_sends`                |
| `wakes`                | `notification_wakes`                |
| `category_preferences` | `notification_category_preferences` |

Apps pick the rename up on their next migrate: the service's migration `prefix_notification_tables` renames the tables in place when it starts, on SQLite and on Postgres, and every row stays where it was. Nothing is copied. On Postgres the indexes and constraints are renamed too, which takes a moment however large the tables are. SQLite can't rename an index, so there the migration builds the renamed tables' indexes again; on a large database, writes wait while it does. A hosted service on LeptosKit Cloud renames them the next time it opens your database.

Nothing changes for code that calls the service. If you wrote SQL of your own against the service's database, such as a report or a dashboard query, change it to the new names. It fails against the old ones once the service has started on this version.

The admin's Workings now names the `notification_sends` row.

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

### Features

- **The analytics charts and builders move to the pages crate.** `leptoskit_admin_pages::analytics` now holds the analytics area's drawing: number and date formatting, a query as an address (`params`), the trend, funnel and retention charts, and each builder's controls. The admin's server still runs the queries and draws these pages itself for now; the move lets the next change hydrate them. Nothing on screen changes. _Owner:_ Ifiok Jr. · _Introduced in:_ [5015d6e](https://github.com/leptoskit/leptoskit/commit/5015d6e05a9adb1f67bb78dc7234ed0972b528a2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### The analytics builders run as the pages' own Rust

_Owner:_ Ifiok Jr. · _Introduced in:_ [72186b6](https://github.com/leptoskit/leptoskit/commit/72186b64efbc38f26112c16423fe5661dd808290) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Trends, Funnels, Retention and a saved insight are now pages the admin's Wasm client picks up. A builder control changes the page in place: the client asks the same address for the page's model (`x-admin-page: json`), keeps focus and the open Workings drawer where they were, marks the code lines the change changed, says which in the drawer, and scrolls to the first; Back and Forward work the same way. The `+ Add series`, `Breakdown` and `Change` menus are `leptoskit::aria::Menu`s. Save and Add to dashboard ask through the confirm sheet, which can now start a field with a value and offer choices (`Ask::named`, `Ask::choices`, and an `Answer` for what was chosen). A builder opens with its Workings showing from `?workings=<kind>`, and the Ask tabs are a `Tabs` set. The confirm sheet now gives focus back to the control that opened it even when that control never had focus, such as after a pointer press in Safari.

The builders no longer re-read themselves as new events arrive; that comes back with Live's event stream.

- **Dashboards and actors run as the pages' own Rust.** A dashboard, the people behind a point of a chart, and the pages an analytics screen shows instead of its data (connect the service, the service didn't answer, waiting for the first event) are now pages the admin's Wasm client picks up (`Page::Dashboard`, `Page::Actors`, `Page::Notice`). A dashboard and a page waiting for its first event read themselves again in place when the analytics stream has newer events, at most every ten seconds; the waiting page turns into its builder once events exist. _Owner:_ Ifiok Jr. · _Introduced in:_ [1b2dfab](https://github.com/leptoskit/leptoskit/commit/1b2dfab691289e6ebcbf3b3c49d24f08449c4380) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **A project's Health tab runs as the pages' own Rust.** A project's Health tab is now a page the admin's Wasm client picks up (`Body::Health`), like its other tabs: the health check with its Run button, and the fleet's last hour of host, export and latency charts. The pages crate turns on leptoskit's `apm` feature to draw them. _Owner:_ Ifiok Jr. · _Introduced in:_ [2a3d73d](https://github.com/leptoskit/leptoskit/commit/2a3d73dfcf478704fd3576501b7c98a8ca4eb7a5) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Projects, operations and Workings drawers run in Rust

_Owner:_ Ifiok Jr. · _Introduced in:_ [2685e5b](https://github.com/leptoskit/leptoskit/commit/2685e5bfb10ed119600dccfd0316bf9efc0612d4) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The Projects page and each operation's page now come from `leptoskit_admin_pages` and hydrate in the browser, with no `admin.mjs`. Their Workings drawers are Rust too: opening one moves focus to its Close button, closing it returns focus, `W` toggles it, Escape closes it, and Copy uses the clipboard plugin. Link to an open drawer with `?workings=<id>`.

A running operation is followed live over the admin's own live connection at `/_leptoskit/admin/live`, which only a signed-in admin can open. The old `/infra/operations/{id}/events` endpoint is gone.

- **The admin's Learn hub and lessons run in Rust.** The Learn hub and every lesson page now come from `leptoskit_admin_pages` and hydrate in the browser, like the Glossary. They load no `admin.mjs`. Each lesson is still checked against your project's real state on the server, and the page shows the result. _Owner:_ Ifiok Jr. · _Introduced in:_ [10b163d](https://github.com/leptoskit/leptoskit/commit/10b163d3e4e540eadb7ba50d865228cf9859c10e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Live, the pulse and the builders follow an rpc stream

_Owner:_ Ifiok Jr. · _Introduced in:_ [d2e310d](https://github.com/leptoskit/leptoskit/commit/d2e310da369a6ffa9109362bd7e89cf1ad9dfca5) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The Live page is now a page the admin's Wasm client picks up. The admin's analytics stream is an rpc stream, `ops::analytics_live`, served on the admin's own live connection beside an operation's progress: it sends the pulse about once a second and, on Live, each event as it arrives. Live adds each event at the top (keeping 200), holds them while paused and shows how many wait on `Resume (n)`, narrows the list by name as you type, and opens a row to its properties. The rate card and the top bar's pulse follow the stream on every page. The builders read themselves again when there are newer events, at most every ten seconds, unless a menu, a row, the confirm sheet or a field is open.

`model::Pulse` gains `per_minute`, `reason` and `latest`; all three default when absent.

- **Write a notification from a row of Audiences.** Every topic and attribute value on **Messaging → Audiences** offers **Write a notification to this** to who may write: it starts a draft already addressed to that topic, or to the people who hold that value. `compose_new` takes an optional `audience`, which the admin's server checks with `check_target` before anything is made. _Owner:_ Ifiok Jr. · _Introduced in:_ [a043a8d](https://github.com/leptoskit/leptoskit/commit/a043a8d2b4470eaea42bfbf9ac5f596ee662bfd7)

#### The admin reads your notifications service

_Owner:_ Ifiok Jr. · _Introduced in:_ [38de332](https://github.com/leptoskit/leptoskit/commit/38de3321ec0e87eac83e8446a55a319f7b7978c0)

The admin has a **Messaging** area, in the rail and in the phone's tab bar, with a **Notifications** page. Connect it with `lk admin serve --notifications-url <address>` and `LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN` (or `LEPTOSKIT_SERVICE_NOTIFICATIONS_URL`), or with `.notifications(NotificationsService::new(url, token))` on the builder. The admin's server calls the service as the app, as your site's server does, and the token never reaches a page.

Once connected, the page shows four figures read from the service: the people a send to everyone reaches, the people with a live device on APNs, FCM and Web Push, the sends of the last seven days, and how much of the last 30 days' inbox rows were read. Before it's connected it names the variables to set, and when the service doesn't answer it says so instead of guessing.

`.notification_roles(NotificationRoles::default())` sets who may read, compose, send, and broadcast. By default the admin roles may read, compose and send, and sending to everyone or to more than 10,000 people also needs `notifications.broadcast`, a role your site gives nobody until you decide who should have it. `Admin::may` and `NotificationRoles::needed_to_send` answer those questions for the screens that send.

`leptoskit_admin_pages` gains `Page::Notifications`, `Section::Notifications` and the `model::notifications` types the page is drawn from.

#### A Notifications track in Learn, and its glossary

_Owner:_ Ifiok Jr. · _Introduced in:_ [a043a8d](https://github.com/leptoskit/leptoskit/commit/a043a8d2b4470eaea42bfbf9ac5f596ee662bfd7)

Learn has a Notifications track for admins who may read notifications: write a draft, address it, read its Workings, send a test to your own device, schedule or send it, and read its results. Each lesson ticks itself from what the notifications service holds of your own campaigns and their trails, read as the app on the admin's server, and from what you did in the admin; each points at the control on the composer or the results where it's done. A lesson that needs the role to write or send says so for someone without it. When the admin isn't connected to the service the track says which variables to set, and when the service doesn't answer it says that.

The Glossary has a Notifications card: topic, condition, registry, fanout, opt-out, provider acceptance and silent message.

#### Notifications Workings and Copy as Rust in the admin

_Owner:_ Ifiok Jr. · _Introduced in:_ [aca5210](https://github.com/leptoskit/leptoskit/commit/aca52102b0210bd6c56703aaa7b82019cbaf0ad2)

The notification composer has a Workings drawer with five stations, Write, Address, Check, Fan out and Deliver, each showing the draft's real values as the admin's server saved it: the `SendSpec` and `SendTarget` as Rust, which index the fanout walks, the service's checks and each provider's bytes, the batches and devices, and the launch call. It is drawn again after each save, with what changed washed mint. Each card has a mint tab to its station.

The review card shows the Workings in five lines and the `Send` launching makes as Rust, from `leptoskit_admin_pages::send_code`, which writes `call_as_app(leptoskit_notifications::Send { … })` with every field, `options` included. A send's results page shows the Workings of what was sent.

#### The admin's pages start moving to Rust in the browser

_Owner:_ Ifiok Jr. · _Introduced in:_ [7af0a28](https://github.com/leptoskit/leptoskit/commit/7af0a28a094034a9ef5649ac6fee38e6c4eecf93) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The admin's pages now live in a new crate, `leptoskit_admin_pages`, which builds for the server and for Wasm. `leptoskit_admin` renders a page there from a small model, and the browser hydrates the same component tree, so the page's behaviour is Rust instead of the hand-written `admin.mjs`.

The Glossary is the first page to move. Its theme switch, account menu, search, ⌘K (Ctrl+K elsewhere) to find a screen, and Shift+W for Workings mode all run in Wasm. Every other page still uses `admin.mjs` for now.

Build the client with `leptoskit build --release --platform web` in `crates/leptoskit_admin_pages`, and give the admin its output directory with the new `AdminBuilder::client_dir`, or `lk admin serve --client-dir` (also read from `LEPTOSKIT_ADMIN_CLIENT_DIR`). The admin serves it from `/_leptoskit/admin/pkg/`. Without it, moved pages render but don't respond to presses.

`Environment` now comes from `leptoskit_admin_pages` and is re-exported as before. Parsing one fails with `UnknownEnvironment` instead of `AdminError::Config`.

#### The composer's audience card and operations

_Owner:_ Ifiok Jr. · _Introduced in:_ [8e28eb5](https://github.com/leptoskit/leptoskit/commit/8e28eb5e4191e74a94442ff1415d13f8aa8c589f)

`Draft` gains `audience` (`AudienceFields`: the kind, the topic, a `Sentence` of `Clause`s, the condition written by hand, and pasted ids), `offered` (the first topics and attribute keys as `Choice`s), `estimate` (an `Estimate`, counted as a `Reach` or why not) and `most_people`.

`audience` holds the card's pure half: `write` renders a `Sentence` exactly as the service's `Condition` displays and parses it back, keeping the parser's byte offset; `sentence_of` maps a parsed condition back onto the builder when it fits; `target_of` and `fields_of` go between the card and a `SendTarget`; `people_of` checks pasted ids.

`ops` adds `ComposeEstimate` and `ComposeChoices`, and `ComposeSave` takes an optional `audience`, which saves the draft's target; without one, the draft keeps the target it has. `Compose` gains `estimate` and `choices`, and its `save` takes the audience. The crate now depends on `leptoskit_notifications` for the shared target and condition types.

#### The composer's page and operations

_Owner:_ Ifiok Jr. · _Introduced in:_ [66e11c8](https://github.com/leptoskit/leptoskit/commit/66e11c84590a4d79677617230d68727788cc5e88)

`Page::Composer` shows `model::notifications::Composer`: a `Draft` with its `MessageFields`, the service's `Limits`, and the `Proofs` the service measured, one `Meter` per `Provider`. A save answers `Saved`: the new revision, a conflict naming who changed the draft, or why it was refused.

`ops` adds the typed operations `ComposeNew`, `ComposeSave`, `ComposePreview`, `ComposeDuplicate` and `ComposeArchive`. With `ssr`, each runs against a `ComposePort`, the `Compose` implementation the admin's server puts in the call's context.

`SendList::compose` says whether the viewer may write, and `SendRow::source` names what a row's **Duplicate** copies. The crate now enables `leptoskit`'s `clock` feature, used to debounce saves and previews.

#### Pages for the send list, results, and audiences

_Owner:_ Ifiok Jr. · _Introduced in:_ [d764c26](https://github.com/leptoskit/leptoskit/commit/d764c26258ba02e8c6d3a793738bb99d5937fd65)

`Page::NotificationResults` and `Page::Audiences` join `Page::Notifications`, with `Section::Audiences` for the new rail entry. `model::notifications` describes them: `State<T>` (not configured, unreachable, missing, or connected), the send list's `SendList`, `Tab`, `TabLink` and `SendRow`, a send's `Results` and `Ledger`, and the audiences' `Catalogue` and its listings.

`Notifications::state` is now a `State<SendList>`, which holds the figures and the tab shown under them, and `Notifications` is `PartialEq` but no longer `Eq`.

#### The composer's delivery, test, and review cards

_Owner:_ Ifiok Jr. · _Introduced in:_ [a4ec931](https://github.com/leptoskit/leptoskit/commit/a4ec9314b7d1696c9c97ba4db7804dacd0ed6508)

`Draft` gains `delivery` (`Delivery`: the `DeliveryFields` with `When`, the zones to pick from, the earliest time, your devices) and `sending` (`Sending`: whether your account may send and broadcast). `Ledger` gains `cancel`, set for a scheduled campaign that may be cancelled.

`compose_save` takes an optional `delivery`. New typed operations: `compose_devices`, `compose_test` (answering `TestOutcome`s), `compose_check` (answering `Checked`), `compose_launch` (answering `Launched`) and `compose_cancel`, with the matching `Compose` methods. The shell now draws the confirm sheet on the Notifications, results and composer pages, so Archive on the send list asks as it should.

- **Library, People and a person's page run in Rust.** The analytics Library, the People list and each person's page now come from `leptoskit_admin_pages` and hydrate in the browser, with no `admin.mjs`. Search and filter build the list's address in Rust. Export asks first, and its confirm button is a download link, so the browser downloads the server's attachment itself. Delete asks for the person's name and keeps its button disabled until the name matches. _Owner:_ Ifiok Jr. · _Introduced in:_ [70f15bb](https://github.com/leptoskit/leptoskit/commit/70f15bbb7593bc69fa743ec4c330fc7a9faac3b7) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **A project's tabs and actions run in Rust.** A project's Overview, Changes, Releases, Operations, Backups and Config tabs now come from `leptoskit_admin_pages` and hydrate in the browser, with no `admin.mjs`. Their actions ask through a confirm sheet built on leptoskit's `Modal`, which keeps focus inside it and gives it back to the button that asked. Pressing a plan row opens the plan's Workings with the lines that cause it marked. Health is still drawn by the server for now. _Owner:_ Ifiok Jr. · _Introduced in:_ [535aa35](https://github.com/leptoskit/leptoskit/commit/535aa353b341e4e4479d5c9ce19f2b407dbf7b55) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Sign-in and refusal run as the pages' own Rust.** The admin's sign-in page, and the page that turns away someone who isn't an admin, are now `Page::SignIn`, drawn without the shell and picked up by the admin's Wasm client. Continue and Switch account start sign-in with `leptoskit::auth::client::sign_in_with_provider` (Switch account asks with `Prompt::Login`), and a main site that can't start says why on the card. _Owner:_ Ifiok Jr. · _Introduced in:_ [3f87203](https://github.com/leptoskit/leptoskit/commit/3f8720317586bf893da312f223e99b8dfd0cc6df) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **The web overview runs as the pages' own Rust.** The web overview is now a page the admin's Wasm client picks up (`Page::Web`). Its range, compare and filter chips and its table rows change it in place, the way a builder's controls do, and it reads itself again as events arrive. Add to dashboard asks through the confirm sheet. _Owner:_ Ifiok Jr. · _Introduced in:_ [a8220d3](https://github.com/leptoskit/leptoskit/commit/a8220d3b0ace6e1d3f320e5a83112745f408ddee) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

### Fixes

- **Composer warnings and a limit on test sends.** The composer's delivery card warns when a schedule is more than 30 days ahead, and when an expiry comes less than an hour after it shows. Tests on your own devices are limited to 10 per admin in any 10 minutes on the admin's server, answered with how long to wait. A scheduled draft's composer no longer fails to draw: its time zone list used a class leptoskit doesn't support. _Owner:_ Ifiok Jr. · _Introduced in:_ [a043a8d](https://github.com/leptoskit/leptoskit/commit/a043a8d2b4470eaea42bfbf9ac5f596ee662bfd7)

#### The APM infra plugin is now `[infra.plugins.apm]`

_Owner:_ Ifiok Jr. · _Introduced in:_ [a2c1046](https://github.com/leptoskit/leptoskit/commit/a2c1046eefd13e501c0f9b8b0b0f6b8290ffb285)

Route metrics and product analytics shared the name "analytics". The infra plugin that turns on route metrics, its settings and its command now say `apm`, so "analytics" means product analytics only:

| Before                       | Now                    |
| ---------------------------- | ---------------------- |
| `[infra.plugins.analytics]`  | `[infra.plugins.apm]`  |
| plugin `leptoskit.analytics` | plugin `leptoskit.apm` |
| `LEPTOSKIT_ANALYTICS_*`      | `LEPTOSKIT_APM_*`      |
| `lk infra analytics`         | `lk infra apm`         |

Rename the table in `leptoskit.toml`, and rename `LEPTOSKIT_ANALYTICS_READ_KEY` and `LEPTOSKIT_ANALYTICS_WRITE_KEY` wherever you keep them, such as your CI secrets.

The old names keep working until the next release, and each one prints a warning naming the new one. Setting both tables is an error. Until then, generated deployments also give the app the old variable names, so an app still on the previous `leptoskit_apm` keeps reporting. The generated CI workflow reads each key from its new secret name, or else its old one.

`leptoskit_config::infra::InfraAnalytics` is now `InfraApm`. The old name is a deprecated alias. Read the plugin with `InfraPlugins::apm()`, which takes either table.
