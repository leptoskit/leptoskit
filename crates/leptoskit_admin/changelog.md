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

#### The admin's buttons, search, and theme work again

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1974](https://github.com/leptoskit/leptoskit/pull/1974)

In 0.5.0, 0.5.1, and 0.5.2 the admin's pages opened but didn't respond. The theme switch, the account menu, search, and every button did nothing. The browser half of the pages imports small JavaScript files from `pkg/snippets/`, and the admin didn't have them.

- **`leptoskit-admin` and `.embedded_client()`** left those files out without saying so. They're now built in.
- **`--client-dir` and `.client_dir(…)`** refused a client that has them, with "is not a regular file". They now accept it.

A client that lacks a file its JavaScript imports is now an error that names the file, when `leptoskit_admin` is built or when the admin starts.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Fixes

- **Show the minute under way on the Health page.** In the first second of every minute, the admin's Health page and the deployment console left out the minute that had just begun, so an app with no older measurements showed none. `Service::last_hour` gives the hour up to a moment with that minute, and the analytics API's default range now holds it too. A range you ask for yourself still ends before its `to`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1611](https://github.com/leptoskit/leptoskit/pull/1611)
- **Match the admin to Skribble's Notebook look.** The admin now uses the same colours and lettering as the website, docs and Cloud: white paper, indigo ink, a yellow main button, and Skribble Noto for everything you read. Text is a little larger, the edges of inputs and buttons are easier to see, and the focus ring is a dashed line clear of the control. A device that asks for more contrast gets its own system lettering. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1542](https://github.com/leptoskit/leptoskit/pull/1542)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_admin` was updated to 0.5.1 as part of group `release`.**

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

#### Organizations sync their people over SCIM 2.0

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1303](https://github.com/leptoskit/leptoskit/pull/1303)

With `leptoskit_auth`'s new `scim` feature (`auth-scim` in `leptoskit`), an organization's identity provider, such as Okta or Entra ID, adds its people, changes them, and turns them off over SCIM 2.0.

Someone with `sso:manage` reads `Auth::organization_directory` for the base URL, `/auth/scim/{organization}/v2`, and makes a bearer token with `Auth::create_directory_token` after a fresh sign-in.

The token starts with `lkscim_`, is shown once, and replaces the older one at once; `Auth::remove_directory` turns sync off.

The routes are `GET` and `DELETE /auth/organizations/{id}/directory` and `POST /auth/organizations/{id}/directory/token`.

The endpoint serves discovery and `Users`: pages with `eq` filters, create, read, `PUT`, `PATCH` (with Entra ID's capitalised ops and string booleans), and `DELETE`.

`Groups` lists none and refuses changes with `501`.

`Auth::scim` answers a `ScimRequest` for servers on other frameworks.

Active users at the organization's DNS-proven domains are joined to the account with the address, or a new one, and join with the default role.

Turning a user off disables an account the organization manages and ends its sessions, keeping its role for when it's turned back on; any other account leaves the organization, never its last owner.

Two tables, `auth.scim_directories` and `auth.scim_users`, and four event kinds come with it: run the new migration.

#### Verified domains: people at a company join its organization

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1271](https://github.com/leptoskit/leptoskit/pull/1271)

An organization can claim the email domain its people use, such as `acme.com`.

Someone with the new `domains:manage` permission (owners and admins) adds it with `Auth::add_organization_domain` or `POST /auth/organizations/{id}/domains`, and proves it by an address there: one already confirmed on their account, or a code `send_domain_code` emails to one (`EmailRenderer::domain_code`) and `confirm_domain` takes.

Or they prove the organization controls the domain with a DNS `TXT` record (`DomainInfo::record`, `check_domain_record`), read over DNS-over-HTTPS from Cloudflare's resolver unless `[auth.organizations] dns_resolver` names another; `AuthBuilder::domain_records` (`DomainRecords`, `DnsOverHttps`) reads records another way.

Public email domains, such as `gmail.com`, and throwaway ones can't be claimed.

Each proven domain's `DomainEnrollment` says what people with a confirmed address there may do: nothing more (`manual`, the default), join at once with the default role (`automatic_invitation`), or ask to join (`automatic_suggestion`), which someone with `members:manage` accepts or declines.

`GET /auth/organizations/suggestions` lists what a person may join, `POST /auth/organizations/{id}/join` joins or asks (`JoinOutcome`), and `GET /auth/organizations/{id}/requests` lists the requests.

Someone declined or removed isn't offered the organization again by its domains until an invitation.

Several organizations may have one domain, but once one proves it by DNS only its enrollment applies, and the latest DNS proof wins.

The client has a query or a change for each: `organization_domains()`, `membership_requests()`, `organization_suggestions()`, `add_domain()`, `remove_domain()`, `set_domain_enrollment()`, `send_domain_code()`, `confirm_domain()`, `check_domain_record()`, `join_organization()`, `accept_membership_request()`, and `decline_membership_request()`.

Auth tables gain `organization_domains` and `membership_requests`, with event kinds for verifying and removing a domain and asking to join: run `lk db migration create` in apps with their own migrations.

LeptosKit Cloud has its migration.

#### Organizations sign their people in with their own SSO

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1280](https://github.com/leptoskit/leptoskit/pull/1280)

With `oauth` and `organizations`, an organization can have its people sign in at their company's identity provider, such as Okta, Entra ID, or Google Workspace, over OpenID Connect.

Someone with the new `sso:manage` permission (owners only, unless the app gives it to another role) registers the app at the provider with the redirect URI that `Auth::organization_sso` (`OrganizationSso`) gives, then saves its issuer, client ID, and secret after a fresh sign-in, with `Auth::save_organization_sso` or `POST /auth/organizations/{id}/sso` (`SaveSsoConnection`).

A new issuer or client ID forgets the identities the old one gave.

Saving reads the issuer's discovery document and fails with `sso_issuer` when it doesn't check out.

Organizations' providers are reached only over `https` at public addresses: never `localhost`, a private or link-local address, or a name that resolves to one.

The secret is sealed with the server's keys.

It signs people in only for the domains the organization proved by DNS.

`POST /auth/sso/lookup` (`Auth::sso_for_email`, `SsoRoute`) says where someone typing such an address signs in, and the provider flow starts with its provider, `sso-` and the organization's ID, as with any other.

The address the provider vouches for must be at one of those domains.

The identity joins the account with that address, confirmed, or makes a new one.

The person joins the organization with the default role, and the session works in it.

The account's own second step is still asked for unless the connection sets `trust_idp_mfa` and the ID token's `amr` says the provider asked for more than one factor.

Single sign-on signs people in only; it can't be connected to an account.

The client has `organization_sso()`, `save_organization_sso()`, `remove_organization_sso()`, and `sso_lookup()`.

Auth tables gain `sso_connections`, with event kinds for saving and removing one: run `lk db migration create` in apps with their own migrations.

LeptosKit Cloud has its migration.

#### Organizations: teams, roles, and invitations by email

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1264](https://github.com/leptoskit/leptoskit/pull/1264)

`leptoskit_auth`'s new `organizations` feature (`auth-organizations` in `leptoskit`) and `[auth.organizations]` (or `AuthBuilder::organizations` with `OrganizationOptions`) let people make organizations, invite others by email, and give each member a role.

`owner` may do everything, `admin` may change the organization and its members, `member` may see who else is there, and `[auth.organizations.roles]` adds the app's own roles and permissions, such as `billing = ["billing:manage"]`; `Auth::organization_allows` checks one.

Every organization keeps an owner: its last one can't leave, step down, or delete their account while others are in it.

An invitation's emailed link (`EmailRenderer::organization_invitation`) opens the app's `invitation_page` (`/join` by default), works once for `invitation_days` (7), and only for someone signed in with the invited address.

Each session works in one organization, which `GET /auth/session` reports as `organization` with its role and permissions; `POST /auth/session/organization` switches it, and a new sign-in starts where the last one was.

Deleting an account deletes the organizations it was alone in, and merging accounts moves memberships.

The routes live under `/auth/organizations`, `/auth/invitations`, and `/auth/session/organization`, and exist only when the app has organizations.

`lk generate auth` turns `auth-organizations` on for the server when the table is there.

Auth tables gain `organizations`, `memberships`, `invitations`, and `sessions.organization_id`, with new event kinds for making, deleting, joining, leaving, removal, role changes, and invitations: run `lk db migration create` in apps with their own migrations.

LeptosKit Cloud has its migration.

#### The platform hosting an app can act on its accounts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1356](https://github.com/leptoskit/leptoskit/pull/1356)

With `leptoskit_auth`'s new `platform` feature (`auth-platform` in `leptoskit`), an app trusts the platform hosting it, such as LeptosKit Cloud, to act on its accounts as its operators do: `AuthBuilder::platform(Platform { issuer, audience, name })`, or `LEPTOSKIT_PLATFORM_ISSUER` and `LEPTOSKIT_PLATFORM_AUDIENCE` for `Auth::from_config`.

The platform calls the `/auth/operator` routes with a token in the `leptoskit-platform` header (`PLATFORM_HEADER`): a JWS of type `lk-platform+jwt`, signed with a key its OpenID discovery document publishes, whose `PlatformClaims` name this deployment, one `PlatformOperation`, and the person acting, and which works once and lives five minutes at most.

A refused token answers `401` with `platform_token` (`AuthError::PlatformToken`).

Changes keep an operator's rules: a sign-in at the platform in the last five minutes, never an operator's account, and the app's own hooks.

Events gain `actor_name`, such as "LeptosKit Cloud: Ana Lima", which operators see on `Activity`; owners see only `by_operator`.

Sessions gain a private `impersonator_name`.

The platform's impersonation link needs no session and keeps its reason as the event's detail, so `Auth::impersonate_with` takes `Option<&SignedIn>`, and `Operator::account` is an `Option`.

Cloud and Huddle gain a migration for each database, and the admin shows who acted for the platform in an account's activity.

#### Owners send their IT admin a setup link

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1312](https://github.com/leptoskit/leptoskit/pull/1312)

Someone with `sso:manage` makes a setup link for their organization's IT admin with `Auth::create_setup_link`, after a fresh sign-in, naming what it sets up: the domains, single sign-on, directory sync, or several.

It's emailed when it names an address and shown once either way, works for seven days, and replaces the organization's older link.

`Auth::setup_link` reads it and `Auth::revoke_setup_link` ends it, at `GET`, `POST`, and `DELETE /auth/organizations/{id}/setup-link`.

The IT admin signs in and opens it: `POST /auth/setup/lookup` says what it asks, even signed out, and `POST /auth/setup/claim` opens it, each with the token in the body.

The first person to open it holds it, and a link sent to an address needs that address confirmed.

They then set up what it covers through the usual routes, without joining the organization, so the app's own membership checks keep its data from them.

Removing domains and choosing how people there join stay the owners'.

`POST /auth/organizations/{id}/setup/finish` ends the link when they're done.

`[auth.organizations] setup_page` (`/setup` by default) is the page the link opens, and `setup` can't name an app's role.

`EmailRenderer::setup_link` renders the email.

A new table, `auth.setup_links`, and four event kinds come with it: run the new migration.

#### Test single sign-on before turning it on

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1321](https://github.com/leptoskit/leptoskit/pull/1321)

`Auth::test_organization_sso` (`POST /auth/organizations/{id}/sso/test`) starts a test sign-in through an organization's single sign-on, on or off, for anyone who may set it up, an IT admin with a setup link among them.

The browser signs in at the identity provider and comes back to the page it started on with `auth=sso_tested` (`ProviderOutcome::SsoTested`).

No one is signed in and nothing else changes.

`SsoConnectionInfo::last_test` (`SsoTestInfo`) keeps how it went until the connection's issuer, client, certificates, or protocol change: why it failed, or the address the provider vouched for, whether that address's domain is verified, its ID for the person, whether it asked for a second factor, and the names of the claims or SAML attributes it sent.

Each test is recorded as `EventKind::SsoTested`.

`sso_connections` gains `tested_at`, `test_error`, `test_email`, `test_subject`, `test_mfa`, and `test_claims`, and `auth.events` takes the new kind: generate a migration.

The client has `test_organization_sso()`, and `Api::page_path` for the page a test comes back to, its query kept without the last outcome.

The single sign-on section of `OrganizationProfile`, and of the setup link's page, has a Test button, shows the last result, and asks for a test before a connection that's off is turned on.

`Messages` has the words, from `sso_test` to `sso_test_claims`.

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

#### Analytics in the admin

_Owner:_ Ifiok Jr. · _Introduced in:_ [60e11ae](https://github.com/leptoskit/leptoskit/commit/60e11ae75fdffff7d6da8bc30d4369aced2e9d41) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The admin's Analytics area now reads your site's analytics.

Connect it with `.analytics(AnalyticsService::new(url, token))` on the builder (or `AnalyticsService::from_env()`, which reads `LEPTOSKIT_SERVICE_ANALYTICS_URL` and `LEPTOSKIT_SERVICE_ANALYTICS_TOKEN`).

The admin calls the analytics service as the app, signed with the service's token, which stays on the admin's server.

Without a service, every Analytics page shows how to connect one.

The pages:

- **Overview**: visitors, pageviews, sessions, and bounce rate against the previous period, plus top and entry pages, referrers, channels, UTM, devices, browsers, and operating systems.
- **Trends**: a builder over the events your app has sent, with a `struct` badge on typed ones, and controls for math, breakdown, interval, compare, and range.
- **Funnels**: conversion and the median time to convert.
- **Retention**: a heat grid of cohorts.
- **People**: search and a property filter. Each person's page shows their timeline, ids, and sessions, with export and delete behind an in-page confirmation.
- **Live**: an event tail with a filter and pause. The top bar's pulse follows it.
- **Library**: saved insights and dashboards that update as events arrive.

Every point, step, drop-off, and retention cell opens onto the people behind it.

Every insight's **Workings** drawer follows its number through five stations:

- **Emit**: the Rust type.
- **Send**: the bytes it sends.
- **Store**: the tables it lands in.
- **Ask**: the query as Rust, SQL, and HTTP, updating as you change the builder.
- **Draw**: the rows the chart was drawn from.

Learn's analytics lessons now tick from your real data.

#### An admin for your site

_Owner:_ Ifiok Jr. · _Introduced in:_ [c3f0a63](https://github.com/leptoskit/leptoskit/commit/c3f0a63a4bb79a192f4abb5aabdb45dcfe308222) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_admin` is one web app for looking after a deployed leptoskit site: its infrastructure, its analytics, and short lessons in both.

It is its own app with its own address, and people sign in through your site's own sign-in: they press **Continue**, sign in on your site, and come back.

Only accounts your site gives the `admin` role (or the roles you pass to `.roles(…)`) get in; anyone else sees who they signed in as, can switch account, and can read how admins are chosen.

Infrastructure shows what's serving, the changes waiting in `leptoskit.toml` with the plan to review, releases, operations, health from your servers' route metrics, backups, and the configuration.

Plan, apply, deploy, first release, maintenance, roll back, health checks, and backup verification each ask you to confirm, run on the deployment service's worker under your name, and stream their progress to the page.

Analytics teaches until your app sends its first typed event, and Learn's lessons tick themselves when they become true of your projects.

Every card has a **Workings** drawer that walks it back from the check, to the command, to the plan, to the generated `main.tf.json`, to the `leptoskit.toml` lines that declare it.

Build one with `Admin::builder(app_name)`, `.main_site(MainSite::new(issuer, client_id, secret))`, `.keys(…)`, `.data_dir(…)`, and `.control(service)`, then serve `admin.router()`.

The `admin_demo` example runs a site and its admin side by side.

#### `leptoskit-admin` from crates.io has its client built in

_Owner:_ Ifiok Jr. · _Introduced in:_ [ae5152e](https://github.com/leptoskit/leptoskit/commit/ae5152e415d836c244c5fde3df2f66172764e021)

The admin's pages run in the browser as Wasm, and until now `leptoskit-admin serve` needed that client built from a checkout and passed with `--client-dir`.

Each release now builds it from the same pages and packages it with `leptoskit_admin`, so a `leptoskit-admin` installed with `cargo install` serves it with nothing to set up.

`--client-dir` and `LEPTOSKIT_ADMIN_CLIENT_DIR` still take precedence, and a binary built from a checkout says when it has no client.

An admin mounted in your own binary serves the built-in client with `AdminBuilder::embedded_client()`, and `leptoskit_admin::has_embedded_client()` says whether there is one.

#### A fresh sign-in at the main site for dangerous actions

_Owner:_ Ifiok Jr. · _Introduced in:_ [63d5b48](https://github.com/leptoskit/leptoskit/commit/63d5b48962127806cc2c569b9d025c3abd4e9181)

The admin dates each session by when its owner last signed in at your site, the ID token's `auth_time`, not by when they came to the admin.

Two helpers let an action ask for a fresh sign-in:

- `Admin::signed_in_within(&me, FRESH_SIGN_IN)` says whether someone signed in at your site within the last five minutes.
- `Admin::fresh_sign_in_path(return_to)` is the admin's own `/_leptoskit/admin/sign-in/fresh?return_to=…`, which sends the browser to your site with `prompt=login` and `max_age=300`, refuses an answer without a recent enough `auth_time`, and comes back to `return_to`.

`return_to` must be a page of the admin: a path under `/_leptoskit/admin`, in plain ASCII, without `..`, `//`, or `\`.

Anything else gets `None`, and the route answers 400 without starting a sign-in, so it can't send anyone to another site.

The route only starts a sign-in for someone signed in to the admin as an admin, and only from the admin's own pages: a request whose `Sec-Fetch-Site` isn't `same-origin` or `none`, or, without that header, whose `Origin` or `Referer` isn't the admin's, gets 403, so another site can't spend someone's sign-in attempts or replace a sign-in they're in the middle of.

A fresh sign-in is only as strong as how someone signs in at your site: a session your site started with an email code, or with a provider that doesn't send `auth_time`, counts as fresh without proving its owner signed in again.

Nothing asks for a fresh sign-in yet; sending to everyone will.

#### Projects, operations and Workings drawers run in Rust

_Owner:_ Ifiok Jr. · _Introduced in:_ [2685e5b](https://github.com/leptoskit/leptoskit/commit/2685e5bfb10ed119600dccfd0316bf9efc0612d4) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The Projects page and each operation's page now come from `leptoskit_admin_pages` and hydrate in the browser, with no `admin.mjs`.

Their Workings drawers are Rust too: opening one moves focus to its Close button, closing it returns focus, `W` toggles it, Escape closes it, and Copy uses the clipboard plugin.

Link to an open drawer with `?workings=<id>`.

A running operation is followed live over the admin's own live connection at `/_leptoskit/admin/live`, which only a signed-in admin can open.

The old `/infra/operations/{id}/events` endpoint is gone.

- **The admin's Learn hub and lessons run in Rust.** The Learn hub and every lesson page now come from `leptoskit_admin_pages` and hydrate in the browser, like the Glossary. They load no `admin.mjs`. Each lesson is still checked against your project's real state on the server, and the page shows the result. _Owner:_ Ifiok Jr. · _Introduced in:_ [10b163d](https://github.com/leptoskit/leptoskit/commit/10b163d3e4e540eadb7ba50d865228cf9859c10e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### The composer chooses who a notification goes to

_Owner:_ Ifiok Jr. · _Introduced in:_ [8e28eb5](https://github.com/leptoskit/leptoskit/commit/8e28eb5e4191e74a94442ff1415d13f8aa8c589f)

The composer's second card says who a draft goes to: **Everyone**, **A topic**, **People who match…**, or, under Advanced, **Specific people** pasted as ids.

Everyone says what it means: the people the notifications service knows, not every account on your site.

**People who match…** is a sentence you build from the service's own catalogue: topics, attribute keys and their values, each with how many people hold it, and device details.

Clauses join with _and_ or _or_, one level of grouping, and _unless_.

Under it, the condition the service will read sits on a well with **Copy**, and a condition that doesn't parse says why, at which byte.

**Write it yourself** edits the text instead, and **Build a sentence** reads it back when it fits.

The audience meter under the card is the service's estimate as you build: how many people, how many after opt-outs from the category, and how many have a device on each platform, saying "at least" when the service stopped counting.

An audience of everyone, or over the broadcast threshold (10,000 by default), says that sending it will need the broadcast role, and whether your account has it.

The audience saves with the draft once it is whole.

A half-built sentence stays on the page, and the card says the draft keeps its last whole audience.

Every count and pick is asked by the admin's server, as the app, after it checks the session and the `Compose` capability.

- **Write a notification from a row of Audiences.** Every topic and attribute value on **Messaging → Audiences** offers **Write a notification to this** to who may write: it starts a draft already addressed to that topic, or to the people who hold that value. `compose_new` takes an optional `audience`, which the admin's server checks with `check_target` before anything is made. _Owner:_ Ifiok Jr. · _Introduced in:_ [a043a8d](https://github.com/leptoskit/leptoskit/commit/a043a8d2b4470eaea42bfbf9ac5f596ee662bfd7)

#### The admin writes a notification's draft

_Owner:_ Ifiok Jr. · _Introduced in:_ [66e11c8](https://github.com/leptoskit/leptoskit/commit/66e11c84590a4d79677617230d68727788cc5e88)

**Write a notification**, above the send list, starts a draft as the signed-in admin and opens it in the composer, at `…/notifications/campaigns/<id>/edit`.

A draft's row opens there too.

Every row has **Duplicate**, which copies a campaign or a send from your server into a new draft, and a draft's row has **Archive**, which asks first.

The composer holds the message: internal name, category, title and body with byte counters against the service's limits, an image, a link (warned about when it leaves your site), and under **Advanced** the sound, badge, priority, silent data, data as JSON, collapse key, push lifetime and Android channel.

Beside it, proofs draw the message as an iOS lock screen, an Android shade, a web banner and an inbox row, each with the bytes the service would really send against the provider's limit, measured by `preview_push` as you type.

The draft saves itself once you stop typing.

A save made from an old revision is refused and nothing is overwritten: the page says who changed it and when, and offers to read it again.

Every change checks the session, the admin role and the `Compose` capability on the admin's server before the service is asked, and the token never reaches a page.

Who it goes to, when, and sending come next.

#### The admin reads your notifications service

_Owner:_ Ifiok Jr. · _Introduced in:_ [38de332](https://github.com/leptoskit/leptoskit/commit/38de3321ec0e87eac83e8446a55a319f7b7978c0)

The admin has a **Messaging** area, in the rail and in the phone's tab bar, with a **Notifications** page.

Connect it with `lk admin serve --notifications-url <address>` and `LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN` (or `LEPTOSKIT_SERVICE_NOTIFICATIONS_URL`), or with `.notifications(NotificationsService::new(url, token))` on the builder.

The admin's server calls the service as the app, as your site's server does, and the token never reaches a page.

Once connected, the page shows four figures read from the service: the people a send to everyone reaches, the people with a live device on APNs, FCM and Web Push, the sends of the last seven days, and how much of the last 30 days' inbox rows were read.

Before it's connected it names the variables to set, and when the service doesn't answer it says so instead of guessing.

`.notification_roles(NotificationRoles::default())` sets who may read, compose, send, and broadcast.

By default the admin roles may read, compose and send, and sending to everyone or to more than 10,000 people also needs `notifications.broadcast`, a role your site gives nobody until you decide who should have it.

`Admin::may` and `NotificationRoles::needed_to_send` answer those questions for the screens that send.

`leptoskit_admin_pages` gains `Page::Notifications`, `Section::Notifications` and the `model::notifications` types the page is drawn from.

#### The admin lists every send, its results, and audiences

_Owner:_ Ifiok Jr. · _Introduced in:_ [d764c26](https://github.com/leptoskit/leptoskit/commit/d764c26258ba02e8c6d3a793738bb99d5937fd65)

**Messaging → Notifications** keeps its four figures and lists every send under them, on four tabs: **Drafts**, **Scheduled**, **Sent**, and **From your server** (`?tab=drafts`, `scheduled`, `sent`, `server`).

Each row says its state with an icon and a word, names the campaign or your server's idempotency key, says who it went to in words ("Topic `news.sports`", "Everyone", "pro plan in GB"), when, how many it reached, how much was read, and who sent it.

An empty tab says what fills it, with the code to do so.

A row opens its results, at `…/notifications/campaigns/<id>` or, for a send from your server, `…/notifications/sends/<key>`: the message, the fanout's progress, a ledger in people (matched, inbox row, read, opened, with people who opted out shown as the loss) and in devices (pushes on each platform, with why any failed in plain words), reads by the hour, and a campaign's trail of who did what.

**Refresh** reads it again.

**Messaging → Audiences**, a new entry in the rail and the phone's tab bar, shows what a send can be addressed to: how many people the service knows, the topics with their subscribers, the attributes your app set with the values most people hold, and the categories with how many people opted out.

Every page checks the `Read` capability before the service is asked, and the token never reaches a page.

Nothing can be composed or sent from the admin yet.

#### The composer schedules, tests, and sends a notification

_Owner:_ Ifiok Jr. · _Introduced in:_ [a4ec931](https://github.com/leptoskit/leptoskit/commit/a4ec9314b7d1696c9c97ba4db7804dacd0ed6508)

The composer's delivery card sends a draft now, at a date and time in a time zone you pick, or at the same time on each person's clock, with an optional expiry.

The admin's server turns the wall time into the moment it goes, and refuses a time that has passed, a zone that isn't one, or an expiry before it shows.

The zone you pick is remembered in the `admin_zone` cookie.

**Test on my devices** pushes the saved draft to the devices you enrolled in the notifications service, and says what happened on each.

`AdminBuilder::notification_person` says who a signed-in admin is in the service, from their `MainSiteAccount`; by default, the person whose id is their main-site account id.

The review card lists what will happen and sends it.

Sending needs the send role; a broadcast also needs the broadcast role, the count typed, and a sign-in at your site within five minutes.

The audience is counted again first, and a send whose audience grew by more than a tenth since it was reviewed is refused.

Pressing twice sends once.

A scheduled campaign's results page can cancel it.

#### A Notifications track in Learn, and its glossary

_Owner:_ Ifiok Jr. · _Introduced in:_ [a043a8d](https://github.com/leptoskit/leptoskit/commit/a043a8d2b4470eaea42bfbf9ac5f596ee662bfd7)

Learn has a Notifications track for admins who may read notifications: write a draft, address it, read its Workings, send a test to your own device, schedule or send it, and read its results.

Each lesson ticks itself from what the notifications service holds of your own campaigns and their trails, read as the app on the admin's server, and from what you did in the admin; each points at the control on the composer or the results where it's done.

A lesson that needs the role to write or send says so for someone without it.

When the admin isn't connected to the service the track says which variables to set, and when the service doesn't answer it says that.

The Glossary has a Notifications card: topic, condition, registry, fanout, opt-out, provider acceptance and silent message.

#### Notifications Workings and Copy as Rust in the admin

_Owner:_ Ifiok Jr. · _Introduced in:_ [aca5210](https://github.com/leptoskit/leptoskit/commit/aca52102b0210bd6c56703aaa7b82019cbaf0ad2)

The notification composer has a Workings drawer with five stations, Write, Address, Check, Fan out and Deliver, each showing the draft's real values as the admin's server saved it: the `SendSpec` and `SendTarget` as Rust, which index the fanout walks, the service's checks and each provider's bytes, the batches and devices, and the launch call.

It is drawn again after each save, with what changed washed mint.

Each card has a mint tab to its station.

The review card shows the Workings in five lines and the `Send` launching makes as Rust, from `leptoskit_admin_pages::send_code`, which writes `call_as_app(leptoskit_notifications::Send { … })` with every field, `options` included.

A send's results page shows the Workings of what was sent.

#### The admin is its own `leptoskit-admin` binary

_Owner:_ Ifiok Jr. · _Introduced in:_ [f27ae38](https://github.com/leptoskit/leptoskit/commit/f27ae387d95da689ab715abb6e63edbac1dad9d7)

`lk` no longer carries the admin, or the analytics service it reads, so it builds faster for everyone who doesn't run one.

Install the admin on the machine that does, at the version of your `lk`:

```sh
cargo install leptoskit_admin --version <lk --version> --locked
```

`lk admin` runs `leptoskit-admin` with the same arguments and points its deployment worker at that `lk`, so `lk admin serve …` works as before once it's installed.

Until then, `lk admin` prints the install command.

Run `leptoskit-admin serve` directly with `--lk <path>` or `LEPTOSKIT_CLI`, or let it find `lk` on the `PATH`.

#### The admin's pages start moving to Rust in the browser

_Owner:_ Ifiok Jr. · _Introduced in:_ [7af0a28](https://github.com/leptoskit/leptoskit/commit/7af0a28a094034a9ef5649ac6fee38e6c4eecf93) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The admin's pages now live in a new crate, `leptoskit_admin_pages`, which builds for the server and for Wasm.

`leptoskit_admin` renders a page there from a small model, and the browser hydrates the same component tree, so the page's behaviour is Rust instead of the hand-written `admin.mjs`.

The Glossary is the first page to move.

Its theme switch, account menu, search, ⌘K (Ctrl+K elsewhere) to find a screen, and Shift+W for Workings mode all run in Wasm.

Every other page still uses `admin.mjs` for now.

Build the client with `leptoskit build --release --platform web` in `crates/leptoskit_admin_pages`, and give the admin its output directory with the new `AdminBuilder::client_dir`, or `lk admin serve --client-dir` (also read from `LEPTOSKIT_ADMIN_CLIENT_DIR`).

The admin serves it from `/_leptoskit/admin/pkg/`.

Without it, moved pages render but don't respond to presses.

`Environment` now comes from `leptoskit_admin_pages` and is re-exported as before.

Parsing one fails with `UnknownEnvironment` instead of `AdminError::Config`.

- **Library, People and a person's page run in Rust.** The analytics Library, the People list and each person's page now come from `leptoskit_admin_pages` and hydrate in the browser, with no `admin.mjs`. Search and filter build the list's address in Rust. Export asks first, and its confirm button is a download link, so the browser downloads the server's attachment itself. Delete asks for the person's name and keeps its button disabled until the name matches. _Owner:_ Ifiok Jr. · _Introduced in:_ [70f15bb](https://github.com/leptoskit/leptoskit/commit/70f15bbb7593bc69fa743ec4c330fc7a9faac3b7) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **A project's tabs and actions run in Rust.** A project's Overview, Changes, Releases, Operations, Backups and Config tabs now come from `leptoskit_admin_pages` and hydrate in the browser, with no `admin.mjs`. Their actions ask through a confirm sheet built on leptoskit's `Modal`, which keeps focus inside it and gives it back to the button that asked. Pressing a plan row opens the plan's Workings with the lines that cause it marked. Health is still drawn by the server for now. _Owner:_ Ifiok Jr. · _Introduced in:_ [535aa35](https://github.com/leptoskit/leptoskit/commit/535aa353b341e4e4479d5c9ce19f2b407dbf7b55) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **The admin ships no hand-written JavaScript.** `assets/admin.mjs` is gone, with its `{BASE}/assets/admin.mjs` route, the server-sent events at `{BASE}/api/analytics/live`, and the server-drawn screens it ran on. Every admin page is drawn by `leptoskit_admin_pages` and picked up by its Wasm client, and the analytics stream is the `analytics_live` rpc stream on the admin's live connection. _Owner:_ Ifiok Jr. · _Introduced in:_ [baadbbc](https://github.com/leptoskit/leptoskit/commit/baadbbc4d0764fc5a509061fc8c241324e91c921) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Honest simulations and Workings you can follow

_Owner:_ Ifiok Jr. · _Introduced in:_ [19fc493](https://github.com/leptoskit/leptoskit/commit/19fc493af2a2b28674f7c64e676c96f7080601fe) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`AdminBuilder::simulated_infrastructure(true)` tells the admin that its control service's worker runs against a stand-in cloud.

Every screen then shows **Simulated** beside the environment pill, Overview and Changes say that plans and applies contact no provider, the plan and apply confirmations say they act on the stand-in, and Learn says a plan was applied on the simulated cloud.

It's off by default, so a real admin keeps its real-infrastructure wording.

`admin_demo` turns it on unless it runs with `--executor lk`.

The Workings drawer is easier to follow:

- Changing the builder while a drawer is open scrolls the drawer (and only the drawer) to the first line that changed, marks its station **changed**, and says what changed under the drawer's title. Focus stays where it was, reduced motion jumps instead of scrolling, and a live refresh never moves the drawer.
- An in-place page update keeps the drawer's scroll position, the stations you opened, and your focus.
- **Copy** sits in a row above each code block, labelled with the language, so it never covers code.
- On phones, stations start as their headers and open when pressed.
- The Ask station's Rust, SQL, and HTTP tabs are real tabs: `aria-selected`, one tab stop, and the arrow keys, Home, and End move between them.
- Escape and Close give focus back to the control that opened the drawer, such as a plan row.

On Live, a typed event always shows its `struct` badge, even when it arrives after an untyped one.

Simulation wording also covers deploy, first release, maintenance, rollback, health checks, and backup verification.

Confirmations and lesson evidence distinguish sample results from real work, and simulated plans never claim to execute the operator CLI.

The browser CI suite covers Workings, live events, chart colours after builder changes, and confirmation dialog focus.

Releases recorded in the same second keep their journal order, so the current release and rollback choices do not depend on random operation IDs.

Changing a chart's breakdown updates its generated styles immediately, keeping the same series colours as a full reload.

Confirmation dialogs keep keyboard focus inside, make the background inert, and return focus to their opener when dismissed; Escape no longer also closes Workings behind the dialog.

Live's Send station measures the newest event fetched for the page, including typed events.

It no longer says that no event has arrived when the list already contains events.

#### The public demo's service runtime

_Owner:_ Ifiok Jr. · _Introduced in:_ [19fc493](https://github.com/leptoskit/leptoskit/commit/19fc493af2a2b28674f7c64e676c96f7080601fe) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`examples/demo_service` is the public demo's process: one image per UTC day, a daily generation published with a durable marker under kernel file locks, and a same-PID re-exec at midnight.

It serves the site, the admin, and a private loopback (health checks and the token-authenticated analytics prefix), refuses every other `Host` with 421, and caps the `/demo/generation` event stream at 1,000 connections.

Termination is authoritative: the SIGTERM listener installs before serving and stays armed through the drain and the runtime's shutdown, so a signal that races a midnight reset or a bounded retry — in either order — wins, and the image exits 0 instead of re-executing.

Successful operation event streams end after 15 seconds so an overlapping candidate reconnects into the durable terminal state.

Origins, the bind, and `Host` headers normalize to one authority representation — lowercase hosts with a single DNS trailing dot, canonically bracketed IPv6, explicit or implicit default ports equal — so misconfigured origins that fold into one authority refuse to start, and requests with a missing, duplicated, or malformed `Host` are refused 421.

Visitor onboarding, visual design, and provider deployment are later tasks; operator rules live in `docs/agents/public-demo.md`.

On Linux the service refuses to start while a nonstandard file descriptor survives into it, with no exemption by name anymore: the startup guard closes its own `/proc/self/fd` enumeration handle before inspecting, so a spare open of `/proc/self/fd` itself — or a handle to any file or directory named `fd` — is refused like any other inherited descriptor, and an inspection failure other than a genuinely closed descriptor is fatal rather than silently excused.

The Linux-only process proofs live in `examples/demo_service/tests/inherited_descriptors.rs`.

The demo's analytics uses a 5 ms collection window for its full-month seed, preserving committed ingestion and the publication barrier while leaving production analytics defaults unchanged.

Five alternating fresh-volume release runs on a warmed macOS host measured a 0.49 s median to readiness; Linux deployment readiness still needs target-host verification.

The service is Unix only, deliberately: its runtime modules, dependencies, and integration tests are gated to `cfg(unix)`, so the workspace still checks on Windows while the binary refuses to start there — a nonzero exit naming the Unix `flock`/`exec` requirement and the Linux deployment, before reading configuration or binding.

No Windows emulation exists or is planned; the same-PID exec and kernel locks are the contract.

The demo's front door now works: a visitor mints a browser-owned pass (`__Host-demo-pass`/`demo-pass`, expiring at the next 00:00 UTC, only its hash stored) and gets their own Ada or Grace at a synthetic `@demo.invalid` address.

Generation format 2 adds the visitors' tables and the admin client's `roles` scope, so sign-in is real end to end: the email code is gated by pass ownership (`403 not_your_identity` before any challenge, mail, or rate limit), delivered into a bounded in-memory demo inbox (2,000 addresses, 3 messages each, a 10-minute lifetime) whose receipts are recorded durably before success and compared on read, so fresh mail is never reported lost while another process's mail is honestly `lost`; Ada reaches the admin's overview through the real OIDC flow while Grace is refused on its pages and APIs.

Caps — 10 new passes per IP per hour and 5,000 per day (about 10,000 people) — are counted and inserted in one immediate transaction, so two service processes on one volume cannot race past them, and existing passes keep signing in when the day is full.

`DEMO_CLIENT_IP_HEADER` names the one header the edge overwrites with the visitor's IP; unusable values refuse the request rather than pass as an unlimited caller, and without it only the socket peer is trusted.

Notes, checkout, analytics emission, the browser overlap proof, and the edge deployment remain later tasks.

Visitor sign-in now refuses a configured but missing proxy-IP header, and a blank header setting refuses startup.

Synthetic addresses have a database uniqueness constraint; malformed or duplicate Origin headers cannot fall back to Fetch Metadata.

A dropped inbox delivery records its new receipt so an older retained code is reported unavailable rather than current.

The demo's pages are now real.

The front door ("Be Ada or Grace for a day"), sign-in with the demo inbox drawn as the page's underside (Send, Mail, Read, Verify, Session), and Notes' welcome are leptoskit component trees written as `view!` markup in the admin's own colours.

Sign-in is the real emailed-code flow: the code appears only in the visitor's private inbox, **Fill in code** copies it, and the states for a wrong code, a rate limit, a pass that is gone, and mail this process no longer holds all say what happened without claiming a deploy did it.

A restart between sending and reading keeps the lost-mail explanation; failed sign-out leaves its button usable for another attempt.

Notes opens the real admin in a new tab from the configured address; Grace follows the real refusal and can switch to Ada through the site.

Every page carries the demo band with the UTC-midnight countdown measured from the server's clock, discloses the shared data and the stand-in cloud, and opens a focus-managed dialog when `/demo/generation` reports a new day; a request made while a generation builds gets a styled, script-free 503 page.

`leptoskit_admin::theme_css()` now exposes the admin's `--admin-*` colour custom properties, for the light and dark appearances and `data-lk-appearance`, so a page beside the admin can share them.

Notes is now a real private notebook.

A signed-in visitor saves up to 20 notes of up to 280 characters each (`GET` and `POST /demo/notes`, behind the same pass-and-session ownership as the pages, same-origin, a 4 KiB JSON body, and stable refusal codes), kept in a new `demo_notes` table whose policy lets an account read only its own rows, and kept across same-day restarts.

Each saved note sends one real typed `note_created` event (word count, the persona, and a pseudonymous `v-` actor, never the text, address, or network details) through the analytics service's own ingestion route, and the answer says whether the service confirmed it: an error, timeout, or partial receipt still saves the note and reports it unconfirmed, and nothing retries.

The note and its event are separate transactions, which the docs state.

Reading notes sends no event.

The page shows the count, the saved notes (as text, never markup), and, after a confirmed save, the exact actor and a link to the admin's Live.

Generation format 3 adds the table, so a release starts the day's notebooks empty beside the recent format-2 generation.

The pretend checkout is not built.

The front door is now hydrated leptoskit.

Its component tree lives in a new crate, `demo_pages` (`examples/demo_service/pages`), which the service renders on the server and `leptoskit build --release --platform web` compiles to the Wasm client the browser attaches.

Choosing Ada or Grace is a typed mutation (`POST /rpc/mint`) beside the unchanged form post, and the new-day dialog listens to a resumable stream on the site's live connection; both call the same stores and limits as before.

The front door loads no hand-written script.

The service now needs `LEPTOS_SITE_ROOT`, the directory that build wrote, and refuses to start without the client in it.

Sign-in is hydrated too: the choice, the emailed code and the demo inbox are Rust on both sides, the code is sent and checked with leptoskit's Auth client, and the inbox is a typed query (`/rpc/inbox`).

Notes is hydrated as well: the notebook is a `TextArea` that reads and saves through two typed operations, `notes` and `save_note`, behind the same ownership gate as `/demo/notes`, and the account menu is `leptoskit::aria::Menu`.

`assets/demo.js` is deleted, and no page carries a hand-written script.

### Fixes

- **The analytics charts and builders move to the pages crate.** `leptoskit_admin_pages::analytics` now holds the analytics area's drawing: number and date formatting, a query as an address (`params`), the trend, funnel and retention charts, and each builder's controls. The admin's server still runs the queries and draws these pages itself for now; the move lets the next change hydrate them. Nothing on screen changes. _Owner:_ Ifiok Jr. · _Introduced in:_ [5015d6e](https://github.com/leptoskit/leptoskit/commit/5015d6e05a9adb1f67bb78dc7234ed0972b528a2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### The analytics builders run as the pages' own Rust

_Owner:_ Ifiok Jr. · _Introduced in:_ [72186b6](https://github.com/leptoskit/leptoskit/commit/72186b64efbc38f26112c16423fe5661dd808290) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Trends, Funnels, Retention and a saved insight are now pages the admin's Wasm client picks up.

A builder control changes the page in place: the client asks the same address for the page's model (`x-admin-page: json`), keeps focus and the open Workings drawer where they were, marks the code lines the change changed, says which in the drawer, and scrolls to the first; Back and Forward work the same way.

The `+ Add series`, `Breakdown` and `Change` menus are `leptoskit::aria::Menu`s.

Save and Add to dashboard ask through the confirm sheet, which can now start a field with a value and offer choices (`Ask::named`, `Ask::choices`, and an `Answer` for what was chosen).

A builder opens with its Workings showing from `?workings=<kind>`, and the Ask tabs are a `Tabs` set.

The confirm sheet now gives focus back to the control that opened it even when that control never had focus, such as after a pointer press in Safari.

The builders no longer re-read themselves as new events arrive; that comes back with Live's event stream.

- **Dashboards and actors run as the pages' own Rust.** A dashboard, the people behind a point of a chart, and the pages an analytics screen shows instead of its data (connect the service, the service didn't answer, waiting for the first event) are now pages the admin's Wasm client picks up (`Page::Dashboard`, `Page::Actors`, `Page::Notice`). A dashboard and a page waiting for its first event read themselves again in place when the analytics stream has newer events, at most every ten seconds; the waiting page turns into its builder once events exist. _Owner:_ Ifiok Jr. · _Introduced in:_ [1b2dfab](https://github.com/leptoskit/leptoskit/commit/1b2dfab691289e6ebcbf3b3c49d24f08449c4380) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **A project's Health tab runs as the pages' own Rust.** A project's Health tab is now a page the admin's Wasm client picks up (`Body::Health`), like its other tabs: the health check with its Run button, and the fleet's last hour of host, export and latency charts. The pages crate turns on leptoskit's `apm` feature to draw them. _Owner:_ Ifiok Jr. · _Introduced in:_ [2a3d73d](https://github.com/leptoskit/leptoskit/commit/2a3d73dfcf478704fd3576501b7c98a8ca4eb7a5) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Live, the pulse and the builders follow an rpc stream

_Owner:_ Ifiok Jr. · _Introduced in:_ [d2e310d](https://github.com/leptoskit/leptoskit/commit/d2e310da369a6ffa9109362bd7e89cf1ad9dfca5) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The Live page is now a page the admin's Wasm client picks up.

The admin's analytics stream is an rpc stream, `ops::analytics_live`, served on the admin's own live connection beside an operation's progress: it sends the pulse about once a second and, on Live, each event as it arrives.

Live adds each event at the top (keeping 200), holds them while paused and shows how many wait on `Resume (n)`, narrows the list by name as you type, and opens a row to its properties.

The rate card and the top bar's pulse follow the stream on every page.

The builders read themselves again when there are newer events, at most every ten seconds, unless a menu, a row, the confirm sheet or a field is open.

`model::Pulse` gains `per_minute`, `reason` and `latest`; all three default when absent.

- **Composer warnings and a limit on test sends.** The composer's delivery card warns when a schedule is more than 30 days ahead, and when an expiry comes less than an hour after it shows. Tests on your own devices are limited to 10 per admin in any 10 minutes on the admin's server, answered with how long to wait. A scheduled draft's composer no longer fails to draw: its time zone list used a class leptoskit doesn't support. _Owner:_ Ifiok Jr. · _Introduced in:_ [a043a8d](https://github.com/leptoskit/leptoskit/commit/a043a8d2b4470eaea42bfbf9ac5f596ee662bfd7)

#### `lk` builds again outside the workspace

_Owner:_ Ifiok Jr. · _Introduced in:_ [9d442cf](https://github.com/leptoskit/leptoskit/commit/9d442cf88b91b74c33a35b82cb1575f37d6b6399)

`leptoskit_admin` asked `leptoskit_analytics` only for `ops`, but its Workings read the service's migrations and the wire format's typed events.

In this repository other crates turned those on, so it built; installed on its own, as `cargo install leptoskit_cli` builds it, it didn't.

The admin now asks for `typed` too, and reads the migrations' SQL from `leptoskit_analytics::service::MIGRATION_SQL`, which `ops` provides without the database.

CI now checks `lk` on its own.

- **Sign-in and refusal run as the pages' own Rust.** The admin's sign-in page, and the page that turns away someone who isn't an admin, are now `Page::SignIn`, drawn without the shell and picked up by the admin's Wasm client. Continue and Switch account start sign-in with `leptoskit::auth::client::sign_in_with_provider` (Switch account asks with `Prompt::Login`), and a main site that can't start says why on the card. _Owner:_ Ifiok Jr. · _Introduced in:_ [3f87203](https://github.com/leptoskit/leptoskit/commit/3f8720317586bf893da312f223e99b8dfd0cc6df) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **The web overview runs as the pages' own Rust.** The web overview is now a page the admin's Wasm client picks up (`Page::Web`). Its range, compare and filter chips and its table rows change it in place, the way a builder's controls do, and it reads itself again as events arrive. Add to dashboard asks through the confirm sheet. _Owner:_ Ifiok Jr. · _Introduced in:_ [a8220d3](https://github.com/leptoskit/leptoskit/commit/a8220d3b0ace6e1d3f320e5a83112745f408ddee) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Call the analytics service without compiling it

_Owner:_ Ifiok Jr. · _Introduced in:_ [8791365](https://github.com/leptoskit/leptoskit/commit/87913657e98d39763ca47e2e60d4353e0999fb77)

`leptoskit_analytics` has a new `ops` feature: the service's reads without the service.

It holds the operations in `service::query` and `service::read` (running queries, saved insights and dashboards, the live tail, people and their events and sessions) and the views they answer with, with no database and no operation bodies.

Depend on it from an app's server that reads its own analytics, and call the operations with `AppCaller`:

```toml
leptoskit_analytics = { version = "0.3", features = ["ops"] }
```

`service::query::Tile` is where a dashboard's tile now lives.

`service::tables::Tile` still names it when the `service` feature is on.

The admin now depends on `ops` instead of `service`, so building it no longer compiles the analytics service's storage and operation bodies.
