# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-05)

### Features

#### People can delete their Cloud account

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1229](https://github.com/leptoskit/leptoskit/pull/1229)

The console's Security page now offers **Delete account**. The control plane deletes the person's own organisations along with the account, once those have no projects and no subscription that will charge again. It takes them out of organisations other people stay in, stopping their tokens and the invitations they sent there, and takes away their operator role.

Some things have to be dealt with first: being the only owner of a team others are in, an organisation that still has projects or a renewing subscription, or being this cloud's only operator. When any of these remain, nothing is deleted, and one sentence names all of them. Once the account is gone, the browser loads a fresh sign-in page.

`leptoskit_auth_ui`'s `Account` gains `on_deleted`, which says where to go once the account is gone. Its alerts and notices now wrap a long message inside their box instead of cutting it off.

#### Cloud's account page is the drop-in Account

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1227](https://github.com/leptoskit/leptoskit/pull/1227)

LeptosKit Cloud's `/account` is now `leptoskit::auth_ui::Account` in the console's own look, so the console gains what apps get from `lk generate auth`: email addresses with a primary one, connected accounts, passkeys named after their provider, an authenticator app and backup codes, devices with their browser and version, and recent activity. The username stays first on Profile, Sign out stays under the panel, and deleting the account stays off until it can hand over the person's organisations. The panel's colours are the console's tokens (`--lk-auth-<role>: var(--cloud-<token>)`), and while focus is in it, `/` and `W` stay in its fields.

`Account` no longer claims the `main` landmark (its page is a labelled region, since the app's page or a dialog holds it), and it's as tall as what it shows: stacked under its navigation on a phone, or in a scrolling page, it no longer grows to the window's height.

#### An operator screen for invites, the waitlist and plan grants

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1157](https://github.com/leptoskit/leptoskit/pull/1157) · _Related issues:_ [#1142](https://github.com/leptoskit/leptoskit/issues/1142)

While a cloud is invite-only, its operators now run admission from the console at `/operator`, which appears in the rail as **Operator** only for them. Anyone else gets the not-found page there, and their browser asks the server for none of it.

The **Invites** card issues an invite with a note, an optional address, a number of uses, an expiry and a plan from the catalogue for some days. The new code is shown once, in the mono face, with a copy button and the warning that it won't be shown again. The list shows each invite newest first with the start of its code, its uses, the plan it grants and when it expires, stamps the ones revoked, expired or used up, and revokes a live one after asking in its row.

The **Waitlist** card lists who is waiting, the longest first. **Let in** opens in the row to choose a plan and its days, and the card says what happened, including when the person was already in or kept the plan they had. Those let in sit in a quieter group below.

The **Plan grants** card grants an organisation a plan, says in plain words when there is no such organisation or plan or the organisation pays for one already, and lists the live grants, the soonest to end first, each taken away after asking in its row.

#### Name, rename and remove passkeys in the console

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1137](https://github.com/leptoskit/leptoskit/pull/1137)

The Cloud console's account page now asks for a passkey's name before the browser asks for the passkey, starting from the name the server would give it ("Passkey on Firefox on macOS"). Each passkey has a pencil button that renames it in place, with the server's rules (1 to 100 characters) checked before anything is sent, and a bin button that asks "Remove …?" in the row before removing it. Both icon buttons keep a 44-pixel target, the focus ring and a spoken name such as "Remove Work laptop". Focus moves into a field when it opens and back to the button that opened it when it closes; `Enter` saves and `Escape` cancels. While the browser asks for the passkey, the page says so.

Adding a passkey no longer waits for the "A passkey was added" email. `leptoskit_auth` sends its security notices (a passkey, authenticator, wallet, password or provider added or removed) without holding up the answer, so a slow mail server no longer keeps the page waiting after the person has confirmed. The notice is still sent, and a mailer that delivers at once, such as the development mailbox, has delivered it before the answer goes.

#### Join the waitlist and see a granted plan in the console

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1156](https://github.com/leptoskit/leptoskit/pull/1156) · _Related issues:_ [#1142](https://github.com/leptoskit/leptoskit/issues/1142)

On an invite-only cloud, the invite sheet now has a second, quieter way in under the invite code: **Join the waitlist**. It names the address the "you're in" mail goes to. Once joined, the sheet says you're on the waitlist and since when, and the invite code still lets you in straight away. Someone who turns out to be in already goes to their console.

Redeeming an invite whose plan can't be applied, because the organisation already has a plan of its own, shows a plain note under the field naming both plans and saying the code wasn't used up, instead of an error.

The billing page shows a granted plan at the top of the plan card: the plan, a `TRIAL` stamp on a trial, and when it ends, or that it runs until it is taken away. On a grant nothing pays for it says usage stops at what the plan includes and nothing is charged; beside a running subscription it says the subscription is still charged and no usage beyond the plan is billed for a month with a grant in it. On a trial, **Subscribe to Pro** comes first, with a sentence saying when the trial ends and that the subscription is charged from today.

- **Cloud's devices show where they are.** `LEPTOSKIT_CLOUD_LOCATION_HEADERS` tells the control plane which headers the edge in front of it says a request's city and country in: `cloudflare`, `vercel`, `cloudfront`, or two headers' names such as `x-geo-city,x-geo-country`. The account page's devices then show a place beside their address. `ControlConfig` gains `location_headers`, which `leptoskit_auth`'s `AuthBuilder::locate` reads. Set it only behind an edge that always sets those headers. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1228](https://github.com/leptoskit/leptoskit/pull/1228)

#### Cloud organisations get single sign-on and directory sync

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1335](https://github.com/leptoskit/leptoskit/pull/1335)

Each organisation has a settings page in the console, `/<org>/settings/organization`, with an **Organisation** item in the rail. It is leptoskit's drop-in organization page in the console's look: the name and slug, verified domains, single sign-on over OpenID Connect or SAML, directory sync over SCIM, a setup link for the organisation's IT admin, leaving, and deleting, then the members, their roles, requests to join, and invitations. Each person sees and changes what their role lets them.

An invitation's link opens `/organizations/join?invitation=…`, and a setup link opens `/organizations/setup?setup=…`, each after signing in. Invitations sent with `lk cloud` link there too, and those sent from the settings page are the cloud's own branded mail.

The control plane turns on auth's organization routes for these, with the cloud's rules on top:

- only the console's Organisations page and `lk cloud org create` make an organisation;
- only an owner renames one, to a slug the console can route, and not while a deployment is under way;
- one is deleted only after its projects and any subscription that would charge again, and someone's own organisation only with their account;
- joining, by invitation, a verified domain, single sign-on, or a directory, lets someone into an invite-only cloud;
- someone who leaves or is removed takes their API tokens and their invitations with them, and someone whose role drops takes the invitations they could no longer send.

Each change is in the audit log, by the system when an identity provider or a directory made it.

#### Grant cloud plans, invite with a plan, and a trial

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1148](https://github.com/leptoskit/leptoskit/pull/1148) · _Related issues:_ [#1142](https://github.com/leptoskit/leptoskit/issues/1142)

An operator can now put an organisation on a plan without payment: `lk cloud operator plan grant <org> --plan pro --days 30` for a month, or with no `--days` until `lk cloud operator plan revoke <org>`. `lk cloud operator plan list` shows every live grant and when it ends. A plan is granted only to an organisation nothing pays for: granting one to an organisation with a running subscription is refused with `subscribed`, naming the plan it pays for. An organisation on a grant may subscribe, and the grant outlasts the subscription's events: while it lasts the organisation stays on the granted plan, and when it ends, on its date or revoked, the organisation is on the plan its subscription pays for, or on `hobby`. Nothing is deleted when a plan ends; environments the new plan doesn't allow are put to sleep.

On a granted plan with a monthly price and no subscription paying, usage stops at what the plan includes, as it does on a free plan: deploys are refused, environments sleep, hosted pushes pause (from the start of the month on a plan that includes none), and the spend cap can't be raised. A grant decides nothing once its date has passed, whether or not the sweeper has ended it yet, and an environment is woken or put to sleep only by the plan in force when that is queued.

A subscription is always charged for the plan it was started on, on Stripe and on Solana, never for a granted one. From the moment an organisation holds a grant or a trial, no usage beyond a plan's allowance is charged for the rest of that calendar month (UTC), nor for any later month in which it still holds the grant at any moment, even after the grant ends or once a subscription starts; what was already charged stays charged. A plan with no monthly price is priced by agreement and keeps the catalogue's own limits; the default catalogue now has such a plan, `staff`, for operators to grant themselves.

Invites can carry a plan: `lk cloud operator invite issue --plan pro --plan-days 30` gives that plan to whoever redeems it, replacing a trial or an expired grant; an already-admitted organisation with a live non-trial grant or a running subscription keeps its plan and is refused with `plan_not_applied` without consuming a use. Someone admitted with an invite by an earlier release who redeems it again spends no second use. Issue invites with a plan once every control-plane pod runs this release.

A control plane can give every new personal organisation a trial with `LEPTOSKIT_CLOUD_TRIAL_PLAN` and `LEPTOSKIT_CLOUD_TRIAL_DAYS` (`[scaling] trial_plan` and `trial_days` in the platform config), once per person. It refuses to start with a trial plan its catalogue doesn't have. `lk cloud billing status` shows the grant or trial and when it ends.

When it starts, a control plane asks the payment provider about every running Stripe subscription once, before it exports any metered usage, so a plan change it missed is charged on the right plan.

#### Rename an organisation or change your username

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1139](https://github.com/leptoskit/leptoskit/pull/1139)

An organisation's owner can now give it a new slug, a new name, or both: `rename_organization` in the control plane, `lk cloud org rename <org> --slug <slug> --name <name>` on the command line, and, for your own organisation, the username on the console's account page, which opens in place with **Save** and **Cancel**.

```sh
lk cloud org rename ana --slug ana-lima
```

Everything the organisation has is found by its ID, so projects, environments, tokens, members, billing, logs and image repositories follow the new slug without moving. Deployed environments keep their addresses. The old slug is free for anyone at once and nothing redirects from it, so update `[cloud].organization` in any `leptoskit.toml` that names it, and use `--org` with the new one. A slug can't change while one of the organisation's deployments is in flight (`deployment_in_flight`), and a slug in use is refused (`slug_taken`). Only an owner may rename, and only when signed in as themselves: API tokens can't.

- **Cloud's sign-in sends company addresses to single sign-on.** The console's sign-in sheet asks whether an address is at a domain an organisation proved, with its single sign-on on, before it emails a code. When it is, the sheet offers **Continue with** the organisation's identity provider, with **Email me a code instead** and **Use another address** under it. When the server can't say, the code goes out as before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1336](https://github.com/leptoskit/leptoskit/pull/1336)

### Fixes

#### Test single sign-on before turning it on

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1321](https://github.com/leptoskit/leptoskit/pull/1321)

`Auth::test_organization_sso` (`POST /auth/organizations/{id}/sso/test`) starts a test sign-in through an organization's single sign-on, on or off, for anyone who may set it up, an IT admin with a setup link among them. The browser signs in at the identity provider and comes back to the page it started on with `auth=sso_tested` (`ProviderOutcome::SsoTested`). No one is signed in and nothing else changes. `SsoConnectionInfo::last_test` (`SsoTestInfo`) keeps how it went until the connection's issuer, client, certificates, or protocol change: why it failed, or the address the provider vouched for, whether that address's domain is verified, its ID for the person, whether it asked for a second factor, and the names of the claims or SAML attributes it sent. Each test is recorded as `EventKind::SsoTested`.

`sso_connections` gains `tested_at`, `test_error`, `test_email`, `test_subject`, `test_mfa`, and `test_claims`, and `auth.events` takes the new kind: generate a migration.

The client has `test_organization_sso()`, and `Api::page_path` for the page a test comes back to, its query kept without the last outcome. The single sign-on section of `OrganizationProfile`, and of the setup link's page, has a Test button, shows the last result, and asks for a test before a connection that's off is turned on. `Messages` has the words, from `sso_test` to `sso_test_claims`.

#### Sign-in goes back to the app; connected apps listed

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1239](https://github.com/leptoskit/leptoskit/pull/1239)

`SignIn::return_to` takes the sign-in page's `?return_to=`, such as `/oauth/authorize?…` when another app sent someone to sign in with yours, and goes there once they sign in, by any method. Only a path on your own site is followed. Someone already signed in is asked to continue or to sign in as someone else, so an app that asks people to sign in again can't loop. A provider sign-in comes back to the sign-in page with the same `?return_to=`, so a second step is finished there first.

A provider sign-in on its way back to a sign-in page whose `?return_to=` is `/oauth/authorize` now asks the provider for that request's `max_age`, and `prompt=login` with `login_after`, as one going straight there does.

With the `idp` feature, `Account`'s Security page lists the apps the person let use their account, after their devices: each app's name, the host it's served from when it names itself by a URL, what it may do, and when it was last used, with Disconnect. LeptosKit Cloud's console shows the CLI there once it signs in.

#### Console details after the operator screen

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1171](https://github.com/leptoskit/leptoskit/pull/1171) · _Related issues:_ [#1142](https://github.com/leptoskit/leptoskit/issues/1142)

- Granting a plan, taking one away or letting someone in on one now updates the plan the top bar, the rail and the billing page show without a reload, including when the organisation is the operator's own.
- Changing your username no longer leaves the console asking the server for the old one: what it held under the old name is dropped before anything is asked for again.
- The code sheet after signing in by email no longer says "We sent another code" when only one was sent. It says "another" only after you ask for another.
- The operator page has a quiet **Refresh** button at the top that asks again for the invites, the waitlist and the plan grants, so someone who joins the waitlist in another browser shows up without a reload. The lists are also asked for again when the tab comes back into view.
- The questions asked in a row before removing a passkey, revoking an invite or taking a grant away now span the row, with the confirming button and Cancel together on one line under them, on a phone as on a desktop. Escape cancels each of them, and focus goes back to the bin.

#### Set the Cloud console in Skribble with a theme switch

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1136](https://github.com/leptoskit/leptoskit/pull/1136)

The console now reads as one hand-drawn design. Skribble Noto Sketch is its face for everything that isn't code: body text, headings, buttons, fields and navigation. Skribble Mono stays for code, identifiers, prices, capitals labels and stamps.

The sketch face has one weight, so the console no longer asks for bold and the browser never fakes it. Titles are larger, supporting text is lighter ink, and state that used to be bold is a shape: the current rail entry is outlined, the chosen option has an ink outline and a ✓, and links have a pencil line under them. Body text is 15px and nothing in the sketch face is smaller than 13px.

The light and dark choice moved from a card on the account page to a sun and moon button in the top bar, beside the avatar. Its name says what pressing it does. The browser remembers the choice and puts it back when the console loads.

- **Cloud's organisation settings use the cloud's roles.** The settings page calls auth's `member` role the cloud's **Viewer**, and a personal organisation's owner reads that it goes with the account it's named for, instead of a **Delete organization** button the server would refuse. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1337](https://github.com/leptoskit/leptoskit/pull/1337)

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

#### Cloud metering, Stripe meter exports and auto-sleep

_Owner:_ Ifiok Jr. · _Introduced in:_ [3ad256a](https://github.com/leptoskit/leptoskit/commit/3ad256a811904d4ae20c3c677bd4587d911fa149) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- **Default price catalogue & unit-economics cost model (`leptoskit_cloud_platform`)**: adds `pricing.rs` with a validated USD price catalogue covering `hobby`, `pro`, and `team` plans and all 15 `Meter` codes, plus a unit-economics cost model across Launch, Growth, Scale, and Hyperscale tiers, exposed via `leptoskit-cloud-platform catalogue` and `leptoskit-cloud-platform cost-model [--json]`.
- **Complete resource metering (`leptoskit_cloud`)**: extends status-report metering to record `database_storage_mb_months`, `egress_mb`, and dedicated Postgres `database_hours_{s,m,l}` with persisted sub-unit carries on `environment_statuses`, and extends `jobs::sweep` to meter prorated `object_storage_mb_months` (with sub-unit carry in `meter_states`) and idempotent high-water `custom_hostname_months`.
- **Stripe Billing Meter Events (`leptoskit_cloud`, `leptoskit_cloud_app`)**: adds `Payments::report_meter_event` / `Stripe::report_meter_event` (`POST /v1/billing/meter_events` with `Idempotency-Key`), `LEPTOSKIT_CLOUD_STRIPE_METER_EVENTS`, the `meter_exports` table, and periodic idempotent delta exports during `jobs::sweep`. When metered billing is configured, paid organisations can raise their spend cap past the plan default.
- **Automatic spend-cap & downgrade sleep enforcement (`leptoskit_cloud_runtime`, `leptoskit_cloud`, `leptoskit_cloud_worker`)**: adds `Runtime::suspend` (scaling Deployments to 0 and deleting managed autoscalers on `Sleep`, or tearing down compute workloads on `Hibernate`, without touching managed databases or PVCs), `JobKind::SuspendEnvironment`, `Placement::{suspended_reason, suspended_at}`, automatic sleep/auto-resume enforcement on spend caps and plan downgrades, and SQLite + Postgres `metered_billing_and_suspension` migrations.

#### Add invite redemption and 1-click Solana wallet billing

_Owner:_ Ifiok Jr. · _Introduced in:_ [2d52af1](https://github.com/leptoskit/leptoskit/commit/2d52af17bc259c1bdfb11c76434fdc968844df3d)

Adds the invite-only redemption flow and 1-click Wallet Standard Solana subscription management to the LeptosKit Cloud console, along with semantic element hydration regression tests.

- **Invite-only redemption screen (`leptoskit_cloud_app`):** gates signed-in accounts with `whoami.admitted == false` to `/invitations` across `/`, `/welcome`, and console routes, offering an accessible invite-code form backed by `redeem_cloud_invite`, clear error reporting, a `lk cloud invite redeem <code>` CLI hint, and a sign-out escape hatch.
- **Browser Wallet Standard Solana transactions (`leptoskit_auth`, `leptoskit_cloud_app`):** exposes `connect_wallet`, `sign_and_send_solana_transaction`, `broadcast_signed_solana_transaction`, `SignedTransaction`, and `solana_chain_id` on `leptoskit_auth::client` using Wallet Standard `standard:connect`, `solana:signAndSendTransaction`, and `solana:signTransaction` fallback in pure Rust/Wasm, and wires 1-click subscribe, cancel, and resume controls on `/<org>/settings/billing` alongside CLI instructions.
- **Semantic element hydration tests (`leptoskit_native`):** audits the web renderer to confirm zero tachys `custom()` elements remain and adds regression coverage for every semantic `Tag` variant and labelled form inputs across reactive rebuilds.

#### Add cross-replica cloud coordination and rate limiting

_Owner:_ Ifiok Jr. · _Introduced in:_ [cb7f58a](https://github.com/leptoskit/leptoskit/commit/cb7f58aae38643d95e82173b0ed60fb3e77c3827)

Adds Postgres `LISTEN/NOTIFY` cross-replica worker wakeups and optional database-backed distributed rate limiting so multi-replica LeptosKit Cloud control planes stay responsive and enforce shared rate budgets across pods.

- **Postgres channel pub/sub (`leptoskit_db`):** adds `Db::notify_channel`, `Db::listen_channel`, and `ChannelListener` with validated channel names, TLS and TCP keepalives, exponential reconnect backoff, and SQLite no-op behaviour.
- **Cross-replica worker wakeups (`leptoskit_cloud`):** wakes workers waiting in `claim` across replicas over the `leptoskit_cloud_jobs` Postgres channel whenever jobs are queued or recovered, keeping the 1s `POLL` interval as a resilience fallback.
- **Distributed rate limiting (`leptoskit_cloud`, `leptoskit_cloud_app`):** adds the `rate_limit_windows` table (SQLite and Postgres migrations), `ControlConfig::distributed_throttle` (`LEPTOSKIT_CLOUD_DISTRIBUTED_THROTTLE`, default `false`) with local shard short-circuiting and atomic fixed-window upserts across HTTP, live WebSocket, and payment-page throttles, plus bounded expired-window pruning in `jobs::sweep`.

#### Invite-only launch mode and control-plane scaling controls

_Owner:_ Ifiok Jr. · _Introduced in:_ [9885c2a](https://github.com/leptoskit/leptoskit/commit/9885c2ad26b99a71175efffd1779f43e6332638d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- **Invite-only launch mode (`LEPTOSKIT_CLOUD_INVITE_ONLY=true`)**: adds `cloud_invites` and `cloud_grants` tables (SQLite and Postgres migrations), operator RPCs (`issue_cloud_invite`, `cloud_invites`, `revoke_cloud_invite`), person redemption (`redeem_cloud_invite`), and `lk cloud invite redeem <code>` with redacted error handling. When enabled, uninvited accounts see `admitted: false` from `whoami`, receive `403 invite_required` on other operations until they redeem an invite code (`lki_<8hex>_<32hex>`) or accept an organisation invitation, and operators remain unconditionally admitted.
- **High-concurrency control-plane scaling**: shards the in-memory `Throttle` across 64 hash-partitioned buckets, exposes `LEPTOSKIT_CLOUD_DB_MAX_CONNECTIONS` (default 32 on Postgres, 1..=512), `LEPTOSKIT_CLOUD_RATE_LIMIT_*` overrides, and `LEPTOSKIT_CLOUD_SWEEP_BATCH` / `LEPTOSKIT_CLOUD_SWEEP_INTERVAL_SECONDS` settings.
- **Worker hot-path optimizations**: replaces the 3N+1 query loop in `cluster_environments` with chunked batched lookups (skipping `removing` placements) and backwards-compatible keyset pagination (`after`, `limit`), and adds a fast path in `report_status` that skips vault decryption on clean heartbeats with no logs or failure diagnostics while preserving authorization and full secret redaction whenever diagnostic text is present.

#### Add Solana pull collector, overages, and operator CLI

_Owner:_ Ifiok Jr. · _Introduced in:_ [ca36a24](https://github.com/leptoskit/leptoskit/commit/ca36a241c436f7997e41b25d4a3ce1774ccd5066)

Adds an operator-driven Solana recurring pull collector, opt-in Solana metered overages, operator invite CLI commands, and a live Solana devnet verification test.

Set `LEPTOSKIT_CLOUD_SOLANA_COLLECTION_RATE` to a JSON object containing the catalogue `currency`, the exact `mint`, and a positive integer `atomic_per_minor` before collecting. The collector skips new charges without a matching rate. It converts the catalogue monthly base and eligible metered usage, then applies the on-chain limits. Each collection reserves the signed transaction and its conversion terms before broadcast. If the CLI disconnects, the next run checks that signature against the configured cluster before it can collect again. Replaying a settled signature returns the original ledger timestamp.

- **Operator collection RPCs (`leptoskit_cloud`):** adds operator-only `solana_collectible_subscriptions` and idempotent `record_solana_collection` RPC operations (`access::OPERATIONS`, `operator`, `server::operator`, `server::solana_payments`) so operators inspect due recurring pulls and pending metered overages without placing a puller private key on the control plane, then record confirmed `TransferSubscription` signatures with `meter_exports`, audit trail, and immediate on-chain resync.
- **Solana metered overages (`leptoskit_cloud`):** adds opt-in `SolanaPaymentsConfig::allow_overages` (`LEPTOSKIT_CLOUD_SOLANA_OVERAGES=true`, default `false`). When enabled on paid Solana organisations, lifts the `cap_above_plan` spend-cap clamp, tracks collected overage minor units in `meter_exports`, surfaces uncollected overages in `solana_collectible_subscriptions`, and preserves strict spend-cap auto-sleep enforcement.
- **Operator CLI (`leptoskit_cli`):** adds `lk cloud operator solana collect --keypair <path> [--rpc <url>] [--org <slug>] [--dry-run] [--json]` (verifying puller authorization in `Plan.data.pullers`, clamping pull amounts safely to on-chain period allowance, delegated token allowance, balance, and org spend cap, signing locally, broadcasting, and recording) and `lk cloud operator invite {issue,list,revoke}`.
- **Live devnet test (`leptoskit_cloud`):** adds opt-in `tests/solana_devnet.rs` verifying `De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44` on `https://api.devnet.solana.com` via `HttpSolanaRpc`.

#### Add Solana Subscriptions billing to LeptosKit Cloud

_Owner:_ Ifiok Jr. · _Introduced in:_ [4adad76](https://github.com/leptoskit/leptoskit/commit/4adad7680c67671e0909188377e8d7008804d46b)

Adds dual-provider Stripe and on-chain Solana Subscriptions billing (`pina-rs/solana_kit` SPL Token / Token-2022 recurring delegation) so humans and autonomous AI agents holding a `billing`-scoped API token can self-fund paid cloud plans without a browser or Stripe checkout.

- **Wire protocol & RPC verifier (`leptoskit_cloud`):** adds wasm-safe `solana` PDA derivation, binary account/instruction codecs, schedule math, legacy transaction compilation, and server-side JSON-RPC verification (`solana_subscription_prepare`, `solana_subscription_verify`, `solana_subscription_cancel_prepare`, `solana_subscription_resume_prepare`), backed by additive `billing_accounts` SQLite and Postgres migrations, the `manage_crypto_billing` permission, mutual exclusion with active Stripe subscriptions, and batched sweeper sync with automatic downgrade suspension and upgrade auto-resume.
- **Control-plane config & console (`leptoskit_cloud_app`):** adds `LEPTOSKIT_CLOUD_SOLANA_*` environment validation with secret redaction and updates `/<org>/settings/billing` to display active Solana Subscriptions and CLI commands without showing the Stripe portal.
- **Autonomous CLI (`leptoskit_cli`):** adds `lk cloud billing status` and `lk cloud billing solana {prepare,verify,cancel,resume}` with `--json` and optional `--keypair <path> --submit` local Ed25519 signing and JSON-RPC broadcast.

#### Add worker concurrency, batch telemetry, and hibernation

_Owner:_ Ifiok Jr. · _Introduced in:_ [0ac67f4](https://github.com/leptoskit/leptoskit/commit/0ac67f44bbf2ec11dd8324b009a5b858b664f0d7)

Scales the LeptosKit Cloud cluster worker, control-plane telemetry path, idle environment lifecycle, and hosted notifications hub:

- **Concurrent cluster worker (`leptoskit_cloud`, `leptoskit_cloud_worker`, `leptoskit_cloud_app`):** Adds `ShippingSettings.max_cluster_worker_concurrency` (`LEPTOSKIT_CLOUD_MAX_CLUSTER_WORKER_CONCURRENCY`, default `32`, `1..=256`) and backwards-compatible `claim` `max_in_flight` so cluster workers hold multiple leases concurrently across distinct environments while preserving per-environment serialization and keeping build workers strictly single-job. `leptoskit-cloud-worker` adds per-job state files under `jobs/<id>.{marker,result}.json`, `--concurrency` (`LEPTOSKIT_CLOUD_WORKER_CONCURRENCY`, default `16` for cluster workers), and a `Semaphore` + `JoinSet` dispatch loop with graceful in-flight drain.
- **Batched status & metering (`leptoskit_cloud`, `leptoskit_cloud_worker`):** Adds `report_status_batch` (up to `MAX_STATUS_BATCH = 100` environments in one transaction with secret-redaction fast-path) and updates `ClusterRole::report_all` to scrape up to 16 environments concurrently, paginate `cluster_environments`, and submit batched reports with automatic 404 fallback to `report_status`.
- **Zero-footprint idle hibernation (`leptoskit_cloud`, `leptoskit_cloud_app`):** Adds `ShippingSettings.hibernation_after_days` (`LEPTOSKIT_CLOUD_HIBERNATION_AFTER_DAYS`, `0` disables, `1..=3650` enables), queues `SuspendEnvironment` (`Hibernate`) for sleeping zero-replica environments past the threshold during `jobs::sweep` (`Swept.hibernated`), skips hibernated namespaces in `cluster_environments`, and adds `wake_environment` to replay a hibernated environment's saved `ReleaseSpec` while enforcing billing and plan limits.
- **Sharded notifications hub (`leptoskit_cloud`, `leptoskit_cloud_worker`, `leptoskit_cloud_notifications`):** Adds deterministic SHA-256 `shard_for_environment`, optional `shard_index`/`shard_count` parameters on `notification_tenants`, and `--shard-count` / `--shard-index` / `POD_NAME` StatefulSet ordinal derivation on `leptoskit-cloud-notifications`.

#### Publish cloud CLI crates and prebuilt release binaries

_Owner:_ Ifiok Jr. · _Introduced in:_ [e47b3de](https://github.com/leptoskit/leptoskit/commit/e47b3de2192792651b71741c9094b14cf49492be) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Registers `leptoskit_cloud_platform` (`leptoskit-cloud-platform`), `leptoskit_cloud_worker` (`leptoskit-cloud-worker`), and `leptoskit_cloud_app` (`leptoskit-cloud-control`) in `monochange.toml` and removes `publish = false` so all three crates version and publish with the main release group.
- Adds `[package.metadata.binstall]` to all three crates and extends `.github/workflows/publish.yml` to build, archive, upload, and provenance-attest prebuilt binaries for all release targets alongside `leptoskit` and `lk`.
- Bundles the console's two Latin font subsets inside `crates/leptoskit_cloud_app/assets/fonts/` so `leptoskit_cloud_app` packages cleanly for crates.io.
- Updates `lk cloud <name>` missing-binary hints to recommend `cargo binstall` and `cargo install`.

### Fixes

- **Add the LeptosKit mark as the Cloud console favicon.** The console's pages had an empty tab icon (`href="data:,"`). Every page now links the three-shape mark as an `image/svg+xml` favicon, served from `/_leptoskit/favicon.svg`, so the tab shows the brand even before any client build is installed. _Owner:_ Ifiok Jr. · _Introduced in:_ [b5095be](https://github.com/leptoskit/leptoskit/commit/b5095be3cd1b545d7e539605345b1e3546632b3f)
- **Promote the bootstrap operator once per database.** With `LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL` set, `leptoskit-cloud-control` makes that address an operator while the database has never had one. Before, it did so again at every start or `migrate` that found no operator, so revoking that address was undone by the next start. The promotion now stops once the audit log holds an `operator.bootstrap` or `operator.grant` entry, so `operator revoke` stays final. `operator revoke` says so when it removes the configured address and no operator remains. _Owner:_ Ifiok Jr. · _Introduced in:_ [a53a454](https://github.com/leptoskit/leptoskit/commit/a53a4542f7ffd915ae725ede071581ebb9891300) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Console pages can't be framed by another site

_Owner:_ Ifiok Jr. · _Introduced in:_ [81054a0](https://github.com/leptoskit/leptoskit/commit/81054a09cf174adcc8509131104b170f42054055) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

The console sent no `frame-ancestors` policy with its pages, so a site on the console's own domain could show a console page inside a frame. Tenant apps are served on the apps domain, and nothing keeps that domain off the console's site: the example configurations put both on `example.com`. A browser then sends the console's session cookie to the framed page, and one click inside the frame approves a terminal on `/device`, signs out a device on `/account`, or resets an organisation's spend cap.

Every page the console answers with now carries `Content-Security-Policy: frame-ancestors 'none'`, with `X-Content-Type-Options: nosniff` and `Referrer-Policy: no-referrer`, so a browser refuses to draw the page in a frame. The pages the control plane answers itself, which the console's own middleware never sees, get `frame-ancestors 'none'` too, added to a policy the page already sets.

#### The control plane's sweeper runs with several replicas

_Owner:_ Ifiok Jr. · _Introduced in:_ [1dc5cd4](https://github.com/leptoskit/leptoskit/commit/1dc5cd4261a10990a6b1a49726698cca5f276ed6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A control plane generated with two or more `[control_plane] replicas` was deployed with `LEPTOSKIT_CLOUD_SWEEPER=false`. A Deployment gives that value to every replica, so none of them ran the background sweeper: a worker's expired lease was not taken back, and expired archives and logs were not deleted. The generated manifest now sets the variable to `true` whatever the replica count. The sweeper already lets one replica sweep at a time with a Postgres advisory lock, and `LEPTOSKIT_CLOUD_SWEEPER=false` still switches it off.

The documentation of `LEPTOSKIT_CLOUD_SWEEPER` in `leptoskit_cloud_app` no longer says to set it to `false` on secondary replicas. The `run_sweeper` setting's documentation in `leptoskit_cloud` no longer tells operators to set it to `false` on secondary replicas.
