# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Sign-in emails in your app's look

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1822](https://github.com/leptoskit/leptoskit/pull/1822)

`.email_brand(brand)` on the `AuthBuilder` puts your name, colors, logo and footer on every email that sign-in sends. Without it they have the same layout in black and white. An app with its own `email_renderer` keeps the emails it writes.

The sign-in code is no longer in the subject or in the line an inbox shows after it, because a locked phone shows both. If your tests read the code from the end of the subject, use the new `mail.code()`, which finds it wherever it is. A custom `EmailRenderer` gets the new look for the emails it leaves to their defaults: `confirm_email_code`, `new_device_code`, `domain_code`, `organization_invitation` and `setup_link`. The first three no longer have their code in the subject.

LeptosKit Cloud's notice of a new sign-in now sets its advice apart, as its other notices do.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

#### Let a role not see an organization's members

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1561](https://github.com/leptoskit/leptoskit/pull/1561)

A role your app adds in `[auth.organizations.roles]` now has only the permissions you list for it. Before, every role could also see who is in the organization. List `members:read` for the roles that should keep it. The organization page leaves Members out for a role without it.

`OnOrganization` also hears `OrganizationChange::Accept` once someone has accepted an invitation, with the membership it gave them.

#### Per-environment Test & Seeding MCP for LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1612](https://github.com/leptoskit/leptoskit/pull/1612)

LeptosKit Cloud deployments now provide a dedicated, per-environment Streamable HTTP MCP (`2026-07-28`) endpoint (`/api/{org}/{project}/{env}/test-mcp`) so AI agents and QA teams can create synthetic test users, sign in via one-time browser links or short-lived bearer tokens, read intercepted verification emails, seed backdated historical data with typed `#[mcp::fixture]` handlers, call app RPCs under real row-level security, and clean up entire test runs—while strictly isolating real customer accounts and keeping production locked behind a three-key defense.

- **`leptoskit_db`:** Added `Id::at(Timestamp)` for backdated UUIDv7 primary keys and `insert_row` / `insert_rows` for seeding rows with explicit IDs.
- **`leptoskit_config`:** Added `[cloud.test_mcp]`, `[cloud.test_mcp.production]`, and non-production `[cloud.environments.<name>].test_mcp` configuration with updated JSON schemas.
- **`leptoskit_auth`:** Added `auth.test_accounts` synthetic-user tracking, `Purpose::TestSignIn` one-time sign-in links (`/auth/test-sign-in`), in-memory `TestInterceptMailer` / `TestMailbox` isolation, fail-closed `TestEnvironmentKind` detection from `LEPTOSKIT_ENVIRONMENT_KIND`, and `/auth/test/*` platform endpoints that refuse real accounts (`403 not_synthetic_account`).
- **`leptoskit_mcp` & `leptoskit_mcp_macros`:** Added `#[mcp::fixture(canary = ..., environments = [...])]`, `FixtureCx` (`create_user`, `require_synthetic`, `backdate_days`/`backdate_hours`, `id_at`, `insert_row`/`insert_rows`, `as_synthetic`), and `TestHarness` (`/_leptoskit/test/*`).
- **`leptoskit_cloud`, `leptoskit_cli` & `leptoskit_cloud_app`:** Added `LEPTOSKIT_ENVIRONMENT_KIND` release injection, environment-bound `test_data` / `test_canary` API tokens, per-environment `EnvironmentTestPolicy` (`Disabled`, `Enabled`, time-boxed `Window`, bounded `Canary`) requiring Owner/Admin fresh-MFA on `Production`, the Streamable HTTP Test MCP server, `lk cloud test {status, enable, disable, token create, mcp-config}`, read-only `cloud_test_status` in `lk mcp`, and the Console UI Test & Seeding MCP card.

### Fixes

- **Review app commands in a signed-in browser.** Shared queries and ordinary writes keep working for the app's own authenticated sessions. Delegated calls still require the declared scopes. Set `cli = true` on a confirmed write and enable `Server::cli_approvals()` to let the grant owner review its exact arguments in a browser. Each approval expires after five minutes and works once. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1500](https://github.com/leptoskit/leptoskit/pull/1500)

#### Account screens keep focus and say what happened

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1545](https://github.com/leptoskit/leptoskit/pull/1545)

The drop-in account and organization screens now keep keyboard focus when a form is refused or a row goes away, and announce what was done, such as "Removed ana@example.com". A code can be sent again after 30 seconds, with the wait counted down. A slug is checked as it is typed, and a problem with it names every character that has to go.

`Messages` has new methods for these sentences, each with an English default. `SlugError::characters` in `leptoskit_config` returns the same list for your own forms.

- **Share scoped RPC operations with app commands and MCP.** Use `#[api(agent, scope = "notes:read", group = "notes", verb = "list")]` to publish a command description and an MCP tool from one Rust operation. `ApiSpec::app_cli_operations()` selects explicit commands and rejects ambiguous or unsafe exports. Delegated calls require verified scopes on the server. Writes with confirmation default to MCP only. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1495](https://github.com/leptoskit/leptoskit/pull/1495)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_auth` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Add, confirm, and manage email addresses

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1196](https://github.com/leptoskit/leptoskit/pull/1196)

Signed-in people can now add more email addresses, each confirmed with a code sent to it, choose which one gets the account's mail, and remove one.

`Auth::emails`, `add_email`, `confirm_email`, `make_email_primary`, and `remove_email` do it on the server, under `GET`/`POST /auth/emails`, `/auth/emails/confirm`, `/auth/emails/primary`, and `/auth/emails/remove`; the client has the `use_emails()` query and the `add_email()`, `confirm_email()`, `make_email_primary()`, and `remove_email()` mutations, the same on every platform.

Changes need a recent sign-in or step-up, and the primary address hears about each one.

Confirming an address another account already has offers to merge that account (`EmailConfirmed::Merge`), since whoever receives its mail can sign in to it anyway; where emailed codes don't sign in, it answers `email_in_use`.

`EmailRenderer` gains `confirm_email_code`, which renders the built-in email unless you override it.

The `auth` pack's `challenges.purpose` and `events.kind` columns take new values (`add_email`; `email_added`, `email_removed`, `primary_email_changed`), so apps generate a migration with `lk db migration create`.

LeptosKit Cloud's migrations are included.

#### Choose which email addresses may sign up

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1258](https://github.com/leptoskit/leptoskit/pull/1258)

`[auth.addresses]` (`AuthBuilder::addresses(auth::AddressRules { … })`) narrows which addresses may be used: `allow` names the only domains, `*.` domains, or addresses allowed, `block` names ones never allowed, `block_disposable` refuses the 10,000-odd throwaway domains of the bundled disposable-email-domains list (CC0) and the domains under them, and `block_subaddresses` refuses `+tag` addresses.

Everything is allowed by default.

A refused address gets `AuthError::AddressNotAllowed` (`address_not_allowed`, saying why) wherever it enters: sending it a code, an emailed sign-up, adding it to an account, and a provider's sign-up, which needs an address the provider vouched for when there's an allow list.

Accounts that exist keep signing in with passkeys, providers, and passwords.

The drop-in sign-in screen words a provider sign-up refused this way.

#### Password managers save passkeys after password sign-ins

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1251](https://github.com/leptoskit/leptoskit/pull/1251)

After someone signs in with a password, and its second step when the account has one, the browser client asks the password manager to save a passkey quietly with WebAuthn conditional create.

Google Password Manager in Chrome and Apple Passwords in Safari 18 and later do, so the next sign-in can use the passkey instead.

- `POST /auth/passkey/upgrade/options` and `POST /auth/passkey/upgrade` (`Auth::begin_passkey_upgrade`, `Auth::finish_passkey_upgrade`) take the saved passkey for a session signed in within ten minutes. The passkey is named like any other and the account is emailed.
- Nobody confirms a passkey saved this way, so `Passkey::automatic` and `PasskeyInfo::automatic` mark it, and it turns on no two-step verification and brings no recovery codes until the person adds an authenticator or a passkey themselves. Signing in with it still checks the person, at `aal2`.
- `[auth] automatic_passkeys = false` (or `AuthBuilder::automatic_passkeys(false)`) turns it off; the routes then answer `unsupported`.
- The drop-in Security screen and the generated one say "Saved by your password manager" beside such a passkey.

The auth tables gain `auth_passkeys.automatic`: run `lk db migration create` in apps with their own migrations.

#### Ask Cloudflare Turnstile before emailing codes or passwords

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1257](https://github.com/leptoskit/leptoskit/pull/1257)

Apps can now ask for proof a person, not a bot, is there before a sign-in code is emailed (which signs in, signs up, and resets a password) and before a password is checked.

Cloudflare Turnstile is built in: turn on `leptoskit`'s `auth-turnstile` feature (`leptoskit_auth`'s `turnstile`) on the server and add `[auth.human_check]` with `kind = "turnstile"`, the widget's `site_key`, and `secret_env` (default `TURNSTILE_SECRET_KEY`).

`AuthBuilder::human_check` takes `auth::Turnstile` or any `auth::HumanCheck` of your own.

A request without proof is refused with `AuthError::NotHuman` (`human_check`) before rate limits count it.

The browser client then reads `GET /auth/human-check`, runs Turnstile's widget in `interaction-only` mode, showing its box over the page only when Turnstile asks something, and sends the request again with the token in the `leptoskit-human` header; after that it runs the check first.

The server accepts a token only from `siteverify`, only for its action (`send_code` or `password_sign_in`), and only on the host of `[auth] origin`, and refuses when Cloudflare can't be reached.

Native apps can't run the widget yet: their requests carry `leptoskit-client: native`, and `native_apps = true` lets them through without a token, which any client can claim.

`leptoskit generate auth` turns `auth-turnstile` on for the server when `[auth.human_check]` is set, and `leptoskit auth doctor` checks the secret and warns about native apps.

#### The person chooses which second factor comes first

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1245](https://github.com/leptoskit/leptoskit/pull/1245)

An account with both a passkey and an authenticator app can choose which the second step of signing in, and step-up, ask for first.

A passkey comes first until they choose, since it can't be phished.

`Auth::set_default_factor`, `POST /auth/mfa/default` and the client's `set_default_factor()` take `Factor::Totp` or `Factor::Passkey`; a factor the account doesn't have, or recovery codes, answer `unavailable_factor`.

`MfaStatus::default_factor` says which comes first, and the second step's factors list it first.

Accounts gain a nullable `default_factor` column, so apps need a migration.

In `leptoskit_auth_ui`, two-step verification on `Account`'s Security page lists the passkeys beside the authenticator app, marks the first one "Default", and offers "Make default" on the other.

`SignIn`, `SecondStep` and "Confirm it's you" start with a passkey on its own when it comes first, with the codes behind "Use another method", and with the code field when the app does.

LeptosKit Cloud's control plane gets the migration.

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

#### Remember how this device signed in last

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1219](https://github.com/leptoskit/leptoskit/pull/1219)

`leptoskit::auth::client::last_sign_in()` and `use_last_sign_in()` say how this device signed in last, as a `SignInMethod`: an emailed code, a password, a passkey, a provider such as `google`, or a wallet such as `Phantom`.

Every first step that works keeps its way, in the browser's `localStorage` or a native app's secure store.

It never leaves the device, and signing out keeps it.

`SignIn` puts that way first and marks it "Last used", so the person comes back the way they came before instead of making a second account.

The words come from `Messages::last_used`.

#### Sign in with another leptoskit app by its address

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1237](https://github.com/leptoskit/leptoskit/pull/1237)

`kind = "leptoskit"`, or `Provider::leptoskit`, signs in with another leptoskit app from its `issuer` alone: "Sign in with MyApp", with no client ID and nothing registered there.

This app serves a metadata document about itself at `/auth/client/{id}` (`Auth::client_document`), and sends that document's URL as its client ID.

The other app, with `[auth.idp] client_documents = true`, reads the document and asks each person once whether to let this app in.

This app needs an `https` `[auth] origin`, or `http` on `localhost` while the other app is there too.

Without `client_documents` there, starting a sign-in fails with an error that says so.

`leptoskit auth provider add myapp --app https://myapp.com` writes the table, and `leptoskit auth doctor` says where the document is and what the other app needs.

- **Native apps sign in through SAML single sign-on.** `start_native_provider` now takes an organization's SAML provider with `NativeStart::Browser`, so a native app signs in through SAML in the system browser, as with any other provider. The identity provider's response is too large for the app's return address, so the server keeps the first one posted, sealed with the sign-in, and sends the app only its state. `finish_native_provider` checks it when the app finishes with its binding, so a refused response reaches the app with its reason. Sign in with Apple on the device (`NativeStart::AppleId`) is still refused for SAML. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1299](https://github.com/leptoskit/leptoskit/pull/1299)

#### Confirm a password sign-in from a new device by email

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1256](https://github.com/leptoskit/leptoskit/pull/1256)

A right password on a device that hasn't signed in to the account before, on an account with no second step, no longer signs in on its own: the server emails the person a sign-in code, saying which device and where it was, and answers `AuthError::NewDevice` (403 `new_device`).

Entering the code with `verify_email_code` finishes signing in, and the device is known from then on.

Accounts with a second step get that step instead, as before.

Clerk calls this device trust.

Browsers are known by the `__Host-device` cookie they already had.

Native apps now get a device key from the server in `Tokens::device_key` the first time they sign in on a device; the client keeps it in the secure store, past sign-out, and sends it as the `leptoskit-device` header (`DEVICE_KEY_HEADER`).

Custom `Credentials` stores can implement `device_key`, which defaults to none.

`[auth.passwords] confirm_new_devices = false` (`PasswordOptions::confirm_new_devices`) turns it off.

`EmailRenderer` gains `new_device_code`, which renders the built-in email unless you override it.

The drop-in `SignIn` and the screens `lk generate auth --passwords` writes move to the code step with a message saying why.

#### Operators find organizations and fix what owners can't

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1360](https://github.com/leptoskit/leptoskit/pull/1360)

`Operator::search_organizations` finds organizations by name, slug or ID, 50 at a time (`GET /auth/operator/organizations?q=&before=`), and `Operator::organization_overview` shows one's members, invitations, domains, policy, single sign-on, directory and setup link (`GET /auth/operator/organizations/{id}`).

`AccountOverview` lists the account's organizations.

Operators can change a member's role, remove a member, make or end the IT admin's setup link, and delete an organization (`POST /auth/operator/organizations/{id}/members/{account}/role`, `…/remove`, `…/setup-link`, `…/setup-link/revoke`, `…/delete`).

Each change needs a fresh proof, goes through `OnOrganization`, keeps an owner, and never touches the operator's own membership.

A platform's tokens name them as `manage_members`, `manage_setup_links` and `delete_organization`.

#### Operators page through accounts and see the app at a glance

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1358](https://github.com/leptoskit/leptoskit/pull/1358)

`Operator::search_before` reads the next 50 accounts after the last one a search listed (`GET /auth/operator/accounts?q=&before=`).

`Operator::sign_out_everywhere` ends every session an account has (`POST /auth/operator/accounts/{id}/sign-out`, `PlatformOperation::SignOut` for a platform).

`Operator::summary` gives the app's sign-in at a glance (`GET /auth/operator/summary`, `AuthSummary`): its accounts, how many signed up and how many used a session in the last 30 days, and the ways in it offers.

`leptoskit_db` gains the `CountDistinct` total, `count(DISTINCT column)`, for `Query::aggregate`.

#### Operators act on accounts, and can sign in as one

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1259](https://github.com/leptoskit/leptoskit/pull/1259)

`Auth::operator` gives anyone with one of the new `[auth] operator_roles` (`["admin"]` by default, read through the app's `Roles` hook) an `Operator`, for support staff and the admin's Users area.

It searches accounts by part of an address or by ID, shows an account's overview (addresses, factors, passkeys, connected accounts, wallets, devices with places, and recent activity), and disables with a reason and an optional end, enables, unlocks, resets two-step verification, deletes, or signs in as the account.

Changes need the operator's step-up, or sign-in, within the last five minutes (`OPERATOR_WINDOW`), never touch an operator's account (`AuthError::OperatorRefused`, `operator_refused`), and record the operator on the audit trail as `events.actor_id`; the owner's activity marks them `by_operator`, and the drop-in Security screen says "By support" beside them.

The same actions are `/auth/operator/*` routes; an access token from `leptoskit_idp` reaches them only with the `operate` scope (`OPERATE_SCOPE`).

Signing in as someone takes a one-time link, good for a minute in the operator's own signed-in browser, and starts an hour-long session (`IMPERSONATION_LIFETIME`) that `GET /auth/session` reports as `impersonated`, that names the operator on every event, and that can't change how the account signs in or delete it.

A disabled account's `disabled_until` lets it in again by itself.

Auth tables gain `accounts.disabled_reason`, `accounts.disabled_until`, `sessions.impersonator_id`, and `events.actor_id`, with new event kinds `disabled`, `enabled`, and `impersonated`: run `lk db migration create` in apps with their own migrations.

LeptosKit Cloud has its migration.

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

#### Keep an app's own rows in step with organizations

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1331](https://github.com/leptoskit/leptoskit/pull/1331)

`OnOrganization`, registered with `AuthBuilder::on_organization`, hears every change auth makes to an organization or who's in it, in the transaction that makes it: `OrganizationChange::Create`, `Update`, `Delete`, `Invite`, `Join` (with what let them in, as `Joining`: an invitation, a domain, a request, single sign-on, or a directory), `Role`, and `Leave` (`Leaving`: they left, were removed, or their directory turned them off), and who made it.

The app's rows follow in the same transaction, or it refuses with `AuthError::organization_refused`, which rolls back the change and tells the person why.

Deleting an account that was alone in an organization tells it too.

`AuthError::OrganizationRefused` now holds a `Cow<'static, str>`, so its reason can be the app's own.

#### Ask an organization's members to sign in its way

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1352](https://github.com/leptoskit/leptoskit/pull/1352)

An organization's owners can now say how its members must have signed in for a session to work in it: through its single sign-on (`require_sso`, while that's on), with a second step (`require_second_step`), or within some hours (`session_hours`, 1 to 720).

`Auth::organization_policy` and `set_organization_policy` read and set it for those with `sso:manage`, after a fresh sign-in, at `GET` and `POST /auth/organizations/{id}/policy`.

A policy that would shut out the person setting it is refused, saying what to do first.

The policy holds for each session, as WorkOS's organization policies do.

Someone who signed in another way stays a member: `OrganizationInfo::needs` says what their session lacks (`OrganizationNeed::SingleSignOn`, `SecondStep`, or `SignInAgain`), choosing the organization answers `organization_policy`, `Auth::active_organization` says the session works in none, and the organization's routes refuse it until it does what's asked.

Leaving is always allowed.

An owner may still come in another way with a second step, so an identity provider that breaks can't lock everyone out.

`Auth::my_organizations` lists a person's organizations with what each asks of their session, and `Auth::organization_needs` checks one for the app's own routes.

`SsoRoute::required` tells the sign-in screen an organization asks for its single sign-on.

Sessions keep the organization whose single sign-on signed them in (`sso_organization_id`), and organizations keep their policy, so apps generate a migration.

- **Change organizations from the app's own code.** `organization_rows(&connection)` (`OrganizationRows`) changes organizations, members, and invitations from the app's own code, on its own connection or transaction, as Clerk's Backend API and WorkOS's Organizations API do beside their screens: `create`, `rename`, `delete`, `add_member`, `set_role`, `remove_member` (which stops the person's sessions working there and its domains offering it to them again), `invite` (`InvitationRow`, with the app's own token, hashed as auth's are, so the invitation page opens it), and `close_invitation`. It skips the checks people get, records no event, and doesn't call `OnOrganization`, since the app makes its own checks and keeps its own records. The tables' rules let a request write none of them, so a request's part runs on `Tx::system`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1333](https://github.com/leptoskit/leptoskit/pull/1333)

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

#### Organization switcher, organization page, and join page

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1268](https://github.com/leptoskit/leptoskit/pull/1268)

`leptoskit_auth`'s client has a query or a change for each organization route, the same in the browser, in native apps, and while the server renders a page: `use_organizations()`, `use_active_organization()`, `members()`, `organization_invitations()`, `my_invitations()`, and `invitation()`, and `organization_roles()` read them, and `create_organization()`, `update_organization()`, `delete_organization()`, `set_member_role()`, `remove_member()`, `leave_organization()`, `invite_member()`, `revoke_invitation()`, `accept_invitation()`, `accept_my_invitation()`, `decline_invitation()`, and `choose_organization()` change them and refresh what they touch.

The new `GET /auth/session/organization` answers which organization the session works in, `GET /auth/organizations/roles` (`Auth::organization_roles`, `RoleInfo`) lists the roles to choose from with the default one marked, and `ActiveOrganization::can` checks a permission, with an owner allowed everything.

`leptoskit_auth_ui` adds `OrganizationSwitcher`, like Clerk's `<OrganizationSwitcher />`: the organization the session works in, with its logo or initials, and a menu that switches to the person's other organizations or their personal account, joins the ones they were invited to, and makes a new one in a dialog.

"Manage organization" opens `OrganizationProfile` in a dialog, or runs `.manage_organization(..)`, `.on_switch(..)` runs after a switch, and `Element::OrganizationButton` and `Element::OrganizationLogo` take more classes.

`OrganizationProfile`, like Clerk's `<OrganizationProfile />`, is the organization's page: General changes its name, short name and logo, leaves it, and deletes it for an owner who types its name and confirms it's them; Members lists everyone with their roles, invites people by email with a role, and revokes unanswered invitations, each as far as the person's role allows; `.page(..)` adds the app's own pages.

`JoinOrganization` is the page an invitation's link opens: who invited them to what, then Join or Decline, with the sign-in screen first for someone signed out.

With `[auth.organizations]`, `lk generate auth` puts `OrganizationSwitcher` in the bar over the app and adds `/organization` and `/join` routes (or `auth::screens().organization()` and `.join(invitation)` for apps without the file router).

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

#### Passkey managers drop removed passkeys

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1250](https://github.com/leptoskit/leptoskit/pull/1250)

The browser client now keeps the person's passkey manager in step with the server, through the [WebAuthn Signal API](https://developer.chrome.com/docs/identity/webauthn-signal-api), where the browser has it (Chrome and Edge 132 and later, Safari 26).

- After each sign-in, each passkey added or removed, and each change of primary address, it reads the new `GET /auth/passkeys/signals` (`PasskeySignals`) and tells the passkey manager which passkeys the account still has, and the name they show. It stops offering removed ones. A browser without the API asks nothing.
- Signing in with a passkey no account has answers `404 unknown_passkey` (`AuthError::UnknownPasskey`) instead of `passkey_failed`, and the client tells the passkey manager to forget it.
- A passkey that came along when two accounts merged now signs in on its own. It carries the other account's user handle, which sign-in used to refuse.
- `ErrorResponse::passkey_was_chosen()` says whether a passkey sign-in failed after the person picked a passkey. The drop-in `SignIn`, the generated sign-in page, and Huddle now show such a failure when it began in the email field's suggestions, not only from the "Sign in with a passkey" button.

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

#### Send SAML sign-in requests by HTTP POST

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1344](https://github.com/leptoskit/leptoskit/pull/1344)

An identity provider whose metadata offers only HTTP POST for sign-in requests, as Google Workspace's and Secureworks' do, can now be set up from its metadata, which was refused before.

The browser goes to `GET /auth/sso/request`, a page on the app's own site that posts the request to the identity provider.

What it posts rides in its address sealed with the server's keys, so it posts only a request the server made, to the identity provider it was made for, while the sign-in lasts.

Metadata that offers HTTP redirect too is still read that way, since SAML's conformance rules require every identity provider to take it, and it needs no page.

`SamlBinding` (`redirect` or `post`) says which.

`SsoConnectionInfo::sso_binding` shows it, and `SaveSsoConnection::sso_binding` sets it; left out, it follows where the SSO URL came from.

Changing it forgets the last test sign-in.

`sso_connections` gains `sso_binding`: generate a migration.

The single sign-on form in `OrganizationProfile`, and on the setup link's page, has a "Sign-in requests" choice under the SSO URL, and a connection that posts its requests says so.

`Messages` has the words, from `sso_binding_label` to `sso_requests_posted`.

#### Organizations sign their people in over SAML too

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1294](https://github.com/leptoskit/leptoskit/pull/1294)

With `leptoskit_auth`'s new `saml` feature (`auth-saml` in `leptoskit`), an organization's single sign-on can speak SAML 2.0 as well as OpenID Connect.

`SaveSsoConnection` has a `protocol` (`SsoProtocol::Oidc` or `SsoProtocol::Saml`).

A SAML connection takes the identity provider's `metadata`, as its XML or the `https` URL it's published at, or its entity ID (`issuer`), `sso_url`, and signing `certificates` as PEM.

Saving reads each certificate, and `SsoConnectionInfo` lists them (`SsoCertificate`: subject, SHA-256 fingerprint, and expiry).

`OrganizationSso::saml` (`SamlServiceProvider`) gives what to type in at the provider: the app's entity ID, `/auth/sso/{organization}/metadata`, which serves the app's SAML metadata, and its ACS URL, the `/auth/callback/sso-{organization}` an OpenID Connect provider returns to.

Switching protocols forgets the old identities, as a new issuer does.

The sign-in request goes by HTTP redirect.

The signed response is posted back and checked strictly, in Rust, with no C library.

It must answer this browser's request, once, and be sent to the ACS URL.

It must be meant for the app's entity ID, come from the provider's, and be in force now.

It must hold exactly one assertion, signed, or inside a signed response, by a key in the saved certificates.

The person is read from that assertion only.

With `trust_idp_mfa`, an authentication context of REFEDS MFA or Microsoft's `multipleauthn` counts as the second step, and sign-in gates see it as `amr: ["mfa"]`.

Encrypted assertions, transient name IDs, and native apps aren't supported yet.

`SsoConnectionInfo::client_id` is now an `Option`: SAML connections have none.

`auth.sso_connections` gains `protocol`, `sso_url`, and `certificates`, and its `client_id` may be empty: apps that export the auth tables need a migration (`lk db migration create`).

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

#### Drop-in consent and device screens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1238](https://github.com/leptoskit/leptoskit/pull/1238)

With the `idp` feature (on in `leptoskit` when `auth-ui` and `idp` are), `leptoskit_auth_ui` has the two screens "Sign in with your app" needs, in the look of the other drop-in screens.

`Consent::new(request)` names the app asking, and the host it's served from when it signs in by URL.

It lists what the app asks for, warns when it sends people back to their own device, and goes back to the app after either answer.

`DeviceCode::new(user_code)` takes the code a CLI or a TV shows, or reads it from the device's link, then asks the same way.

Someone signed out sees `SignIn` first.

`Element::Permissions` and `Element::Permission` style the list of what an app asks for, and `Messages` has their words.

`leptoskit_auth::client::go_to` sends the browser to an address, such as back to the app a consent page answered.

#### The organization page sets up directory sync

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1311](https://github.com/leptoskit/leptoskit/pull/1311)

`OrganizationProfile`'s General page has a Directory sync section, under single sign-on, for someone with `sso:manage` where the server has `scim`.

It shows the SCIM base URL to enter at the identity provider and makes the token after a fresh sign-in.

The token is shown once, until they say they've copied it.

The section lists the token's last characters, when the provider last synced, and how many people it keeps, active or not.

It makes a new token or turns sync off once they confirm.

On a server without `scim` the section isn't there.

The client has `organization_directory()`, `create_directory_token()`, and `remove_directory()`, with `Api::organization_directory` for a custom client.

While the server renders, a server without `scim` answers `not_found`, as its routes do.

`Messages` has the section's words, from `directory_title` to `directory_turned_off`.

#### Drop-in Organizations and Organization screens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1363](https://github.com/leptoskit/leptoskit/pull/1363)

`leptoskit_auth_ui::operator::Organizations` lists an app's organizations for its operators, searched by name, slug or ID, 50 at a time, each with its slug, how many people are in it, and an Open that goes where the app says.

`operator::Organization` shows one whole: its members (with Open, Make owner and Remove), waiting invitations, domains, sign-in policy, single sign-on, directory sync, and the setup link for its IT admin, which it makes or ends.

Deleting it asks for its slug to be typed, and a change the server wants fresh proof for opens "Confirm it's you".

Like `Users` and `User`, both take `.routes(…)`.

`OrganizationOverview::offers` says what a setup link can cover in the app: its domains always, single sign-on and directory sync when the app has them.

#### Drop-in Users and User screens for support staff

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1361](https://github.com/leptoskit/leptoskit/pull/1361)

`leptoskit_auth_ui::operator::Users` lists an app's accounts for its operators: a search by address, part of one, or ID, newest first, 50 at a time, with whether each is disabled or locked and an Open that goes where the app says.

`operator::User` shows one account whole (its state, addresses, password, second factors, passkeys, connected accounts, wallets, devices, organizations, and activity naming who made each change) with Disable (asking why and for how long), Enable, Unlock, Sign out everywhere, Reset two-step verification, Sign in as them, and Delete account (once its address is typed).

A change the server wants fresh proof for opens "Confirm it's you".

Both read `/auth/operator`, or another path that passes it on, through `.routes(…)`.

The client gains `operator_summary()`, `operator_accounts()`, `operator_account()`, `operator_activity()`, `operator_change()` and `operator_impersonate()`, and for organizations `operator_organizations()`, `operator_organization()`, `operator_organization_change()` and `operator_create_setup_link()`, each taking where the routes are first (`OPERATOR_ROUTES` for the site's own).

A row's buttons in every drop-in screen now wrap onto another line when they don't fit on one, rather than run off its edge.

#### Set and meet organization sign-in policies in the drop-ins

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1354](https://github.com/leptoskit/leptoskit/pull/1354)

The organization page's General tab gets a "Sign-in policy" section, for those with `sso:manage`.

It has three choices, and each one saves as it's made: sign in through the organization's single sign-on (offered while it's on), its members' two-step verification, and how often to sign in again.

When the server wants a fresh sign-in first, the "Confirm it's you" step asks for it, as other changes there do.

`OrganizationSwitcher` shows what each organization asks of the session under its name.

Choosing one asks for that: it goes to the organization's single sign-on, confirms it's them with a second step and then switches, or offers to sign in again.

When the account has no second step yet, the menu says so.

Joining by invitation or domain, in the menu or on `JoinOrganization`'s page, says what the organization asks before the session can work there.

In that case `on_joined` doesn't run.

`SignIn` drops "Email me a code instead" when the organization asks for its single sign-on.

The client gains the `organization_policy` query, and the `set_organization_policy` and `sign_in_through_organization` mutations.

#### IT admins set up an organization from its setup link

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1320](https://github.com/leptoskit/leptoskit/pull/1320)

`OrganizationProfile`'s General page has an "IT admin setup" section for members with `sso:manage`.

They choose what the link sets up, of the domains, single sign-on, and directory sync the server offers, and may give the IT admin's address to email it to.

"Make a link" asks them to confirm it's them when the sign-in is old.

The link is shown once, until they say they've copied it.

Then the section says who it's for or who opened it, what it sets up, and until when, with End.

`OrganizationSetup` is the page the link opens, at `setup_page`.

It says who asked the IT admin to set up what, and that they won't join the organization, with the sign-in screen first for someone signed out, then Start.

Once they've opened it, it shows only the sections the link covers, the same ones the organization page shows, without removing domains or choosing who joins through them, and "I'm done", which ends the link.

`lk generate auth` mounts it at `/setup` for `[auth.organizations]`.

The client has `setup_link()`, `create_setup_link()`, `revoke_setup_link()`, `setup_invitation()`, `claim_setup_link()`, and `finish_setup()`, with `Api::setup_link` and `Api::setup_invitation` for a custom client.

`SetupInvitation::access` is the organization as the IT admin sets it up, once the link is theirs.

`Messages` has the words, from `setup_link_title` to `setup_finished`, and `SetupPart` names each part.

#### Let people delete their account and see recent activity

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1211](https://github.com/leptoskit/leptoskit/pull/1211)

People can now delete their own account, as Apple's and Google's app stores require of apps that make accounts.

`Auth::delete_own_account`, `POST /auth/account/delete`, and the client's `delete_account()` mutation ask for a step-up when the account has a second factor, or otherwise a sign-in within the last 10 minutes, then delete the account and email its primary address that it's gone.

A native app forgets its tokens, and a browser its session cookie.

- `OnDeleteAccount`, added with `AuthBuilder::on_delete_account::<T>()`, runs in the transaction that deletes an account, before it goes, so an app can deal with rows that don't cascade from it, or refuse with `AuthError::delete_refused("…")`, which people see as `delete_refused`. It runs for `Auth::delete_account` too.
- `[auth] account_deletion = false` or `AuthBuilder::account_deletion(false)` turns self-service deletion off; an administrator can still delete accounts. LeptosKit Cloud turns it off until its console can deal with organisations and billing.

People can also see what happened to their account lately: `Auth::activity`, `GET /auth/activity`, and the client's `use_activity()` list sign-ins, failed attempts, new passkeys, changed passwords, connected apps and the rest, newest first, 50 at a time, each with the browser, operating system, IP address, and place (`Activity`).

`ActivityQuery { before }` pages back.

The `auth` pack's audit trail now keeps each event's city and country, private like its IP address, and sessions, events, and email addresses gain an index on their account, which deleting an account, the device list, and recent activity all read by.

Apps generate a migration with `lk db migration create`; LeptosKit Cloud's migrations are included.

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

#### Add MCP config, RPC dispatch seam, and OAuth hardening

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1364](https://github.com/leptoskit/leptoskit/pull/1364)

Prepares the core configuration, authentication, RPC, and identity-provider seams for first-class Model Context Protocol (MCP) support:

- **`leptoskit_config`**: Adds the `[mcp]` configuration table (`path`, `expose = "annotated" | "scoped" | "public"`, `auth`, `scope_visibility`, `allowed_origins`, `max_body_bytes`, `rate_limit_per_minute`, `[mcp.providers]`, and extensible `[mcp.plugins]` with `[mcp.plugins.custom.<id>]` custom provider hooks) plus MCP-ready `[auth.idp]` hardening options (`redirect_schemes`, `trusted_proxy_hops`, `oauth_rate_limits`, `gemini_non_rotating_refresh`).
- **`leptoskit_auth`**: Adds `Delegation::grant_id` and updates `Identify for Auth` so delegated OAuth tokens and machine clients derive isolated RPC caller keys instead of colliding on the nil session ID for rate limits and mutation idempotency receipts.
- **`leptoskit_rpc` & `leptoskit_rpc_macros`**: Adds `Via::Mcp`, exposes `Server::identify_caller`, `Server::dispatch_json`, and `Server::dispatch_json_with_identity` so non-HTTP frontends share full guard, rate-limit, transaction, and receipt semantics, and diagnoses misplaced `#[mcp::...]` attributes placed below `#[rpc::*]`.
- **`leptoskit_idp`**: Populates `Delegation::grant_id` from the token family, auto-registers `[mcp].path` as a protected resource in `Idp::from_config`, adds optional consent scope narrowing (`ConsentDecision::scopes` / `Idp::decide_with_scopes`), supports non-rotating refresh tokens solely for confidential Google Gemini clients (`oauth-redirect*.googleusercontent.com`) while rotating every public and CIMD client, validates SEP-837 `application_type`, allowlists built-in and configurable desktop redirect URI schemes (`cursor`, `vscode`, `vscode-insiders`, `windsurf`, plus `[auth.idp].redirect_schemes`), enforces a pre-auth 64 KiB body cap (`413`) and per-IP OAuth rate limits with `trusted_proxy_hops`, and adds `Idp::prune_unused_dynamic_clients` and `Idp::www_authenticate_challenge`.

#### Email the account about a sign-in from a new device

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1203](https://github.com/leptoskit/leptoskit/pull/1203)

A sign-in from a device the account hasn't used, on a network it hasn't used either, now emails the account's primary address: "New sign-in from Chrome 131 on macOS", with roughly where (the city, when an edge says, and the IP address) and when, and what to do if it wasn't them.

Needing both to be new keeps it quiet for a new laptop at home or a phone that travels, and not for someone else's computer somewhere else.

- A browser is known by a new device cookie, `__Host-device` (`device` over plain HTTP): a random key it gets at its first sign-in and keeps for 400 days. `RequestInfo::device_key` carries it, `SignIn::device_key` is the one to set, and sessions keep its hash. A native app is known by its device name and `User-Agent`.
- A network is known when any of the account's earlier sessions or sign-ins came from the same /24 (IPv4) or /48 (IPv6), or its session was in the same city.
- An account's first sign-in never sends one, nor does a request with no known address.

The email is a security notice, so a custom `EmailRenderer` styles it.

`[auth] new_sign_in_email = false` or `AuthBuilder::new_sign_in_notices(false)` turns it off.

The `auth` pack's `sessions` table gains a secret `device_hash` column, so apps generate a migration with `lk db migration create`.

LeptosKit Cloud's migrations are included.

#### Ask why before signing in as someone

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1370](https://github.com/leptoskit/leptoskit/pull/1370)

`operator_impersonate()` takes an `Impersonation`: the routes, the account, and a `reason`.

When there's a reason, it goes as `{"reason": …}`, for routes that keep it, such as LeptosKit Cloud's.

Cloud records it in its audit log and the account's activity, and needs one in production.

An app's own operator routes take none, so the screens send none unless asked to.

The `User` operator screen gains `ask_why(AskWhy)`.

With `AskWhy::Required`, "Sign in as them" asks why and waits for an answer.

With `AskWhy::Optional`, it asks and goes on without one.

`Messages` has the words: `operator_impersonate_reason` and `operator_impersonate_reason_hint`.

- **Name new passkeys after their provider.** A passkey added without a name is now called after the passkey provider that saved it, such as "1Password", "Apple Passwords", or "Google Password Manager", read from the AAGUID in its attestation. When the device doesn't say, the name is still "Passkey on" the device, as before. `leptoskit_auth::passkey_provider` looks up a name for an AAGUID. The names are a snapshot of the community passkey provider list, taken on 4 December 2026; nothing is fetched at run time. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1194](https://github.com/leptoskit/leptoskit/pull/1194)

#### Believe only the addresses a provider can vouch for

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1199](https://github.com/leptoskit/leptoskit/pull/1199)

Each sign-in provider now has an `email_trust`, which says which of its email addresses join an account already confirmed, and can make a sign-up ask about another account that has the address:

- `"authoritative"`: only addresses the provider hosts itself and says it checked. Google vouches for Gmail addresses and Google Workspace accounts' (whose ID token carries `hd`), as [Google advises](https://developers.google.com/identity/gsi/web/guides/verify-google-id-token). Apple vouches for `icloud.com`, `me.com`, `mac.com`, and Hide My Email (`privaterelay.appleid.com`) addresses. Only Google and Apple have this, and `AuthBuilder::build` refuses it on any other provider.
- `"verified"`: any address the provider says it checked: the ID token's `email_verified`, the API's flag, or, for Microsoft, the `xms_edov` optional claim.
- `"never"`: none.

Set it with `[auth.providers.<id>] email_trust` or `Provider::email_trust(EmailTrust::…)`.

**This changes what an existing app believes.** Google and Apple now default to `"authoritative"`, and every other provider to `"never"`.

Before, every provider's flag was believed except Microsoft's, Facebook's, X's, Spotify's, Reddit's, Amazon's, Notion's, and TikTok's.

A provider that checked an address once, when the account was made, still says so after the mailbox has changed hands, and some let an administrator set any address, so believing them let someone claim an address before its owner signed up.

To keep the old behaviour for a provider, set `email_trust = "verified"` on it, for example for your company's own sign-in.

- An address the provider doesn't vouch for stays on the connected account. The person adds it with the emailed code from `add_email`. `IdentityInfo::email_confirmed` says whether a connected account's address is already one of the account's confirmed addresses, so an app can offer to add it.
- Addresses already on accounts stay where they are.
- `leptoskit auth doctor` says which addresses each provider vouches for. It warns when `email_trust = "verified"` is set on a provider that never says whether it checked an address.

#### Say which browser each device is, and roughly where

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1202](https://github.com/leptoskit/leptoskit/pull/1202)

The list of signed-in devices now tells devices apart the way people do.

Each `Device` gains:

- `browser` and `browser_version`, such as "Edge" and "131.0.2903.86". Browsers built on Chrome, such as Edge, Opera, Samsung Internet, Vivaldi, and Electron apps, are named as themselves rather than as Chrome.
- `os`: iOS, iPadOS, Android, ChromeOS, Windows, macOS, or Linux.
- `kind`: a `DeviceKind` of `Desktop`, `Phone`, `Tablet`, `App` for a native app or extension that signed in with tokens, or `Unknown`.
- `ip_address`: where it was last used from.
- `place`: that address's city and country, when something says.

A session notes a new address, with its place, and a browser's new version at most once a minute, alongside its last use, and a token refresh notes them too.

A place the new address has no answer for clears the old one, so a city never names an address it wasn't seen at.

The "where you're signed in" screen from `leptoskit generate auth` names each one like "Chrome 131 on macOS" and shows where it was last used, such as "Lagos, NG · 203.0.113.9".

Where a request came from comes from the edge network in front of the server: `[auth] location_headers = "cloudflare"`, `"vercel"`, or `"cloudfront"` reads the city and country headers each one sets, and `AuthBuilder::locate(EdgeHeaders::…)` does the same in code.

Any other source, such as a GeoIP database, plugs in through the `Locate` trait or a closure.

Only the city and the country are kept.

The `auth` pack's `sessions` table gains the private `user_agent`, `ip_address`, `city`, and `country` columns, so apps generate a migration with `lk db migration create`.

Sessions from before it fill these in the next time they're used.

LeptosKit Cloud's migrations are included.

### Fixes

- **Connecting a provider comes back to the same page.** `link_provider()` without a `redirect_to` used to come back to `/`, so the drop-in `Account` page, wherever an app mounts it, never saw how connecting GitHub or Google went. A browser now comes back to the page it was on, such as `/account`, which reads the outcome from its address. A `redirect_to` the app gives still wins, and signing in with a provider keeps the server's default. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1225](https://github.com/leptoskit/leptoskit/pull/1225)
- **Read Keycloak's SAML metadata.** Setting up SAML single sign-on from Keycloak's metadata failed with "the identity provider wants signed sign-in requests". Keycloak's metadata says that of every realm, whether or not the app's client needs them, so metadata that asks for signed requests is now read like any other. The app still doesn't sign its requests: an identity provider that does insist on them shows its own error at the test sign-in. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1347](https://github.com/leptoskit/leptoskit/pull/1347)
- **Password and wallet settings answer when they're off.** `GET /auth/password/config` and `GET /auth/wallets/config` now answer even when `sign_in_methods` leaves passwords or wallets out, and say they're off, so the drop-in `Account` asks without a 404 in the browser's console. `Auth::password_settings` and `Auth::wallet_settings` say the same. A row's actions in `Account` now go under its words once the words would be narrower than 180px, rather than squeezing them. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1227](https://github.com/leptoskit/leptoskit/pull/1227)

#### Screens set up an organization's SSO and sign in with it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1287](https://github.com/leptoskit/leptoskit/pull/1287)

`OrganizationProfile`'s General page has a "Single sign-on" section for someone with `sso:manage`.

It shows the redirect URI to register at the company's identity provider, then takes the provider's name, issuer, client ID, and secret, and whether the provider's own second step counts.

A blank secret keeps the saved one.

Once it's set up, the section turns it on or off, edits it, or removes it after saying what removing does.

Each change asks the person to confirm it's them when their sign-in is old.

The section hides itself on a server without single sign-on.

`SignIn` asks where an address signs in before it emails a code.

Someone at a domain an organization proved, whose single sign-on is on, is told the organization signs them in with its provider.

They get "Continue with" that provider, "Email me a code instead", and "Use a different address".

On a server without single sign-on, the lookup's `404` sends the code, and later addresses get one without asking.

The auth client reads a `404` with no error body, from a route the server doesn't have, as `not_found` instead of `server`.

#### Sign-in goes back to the app; connected apps listed

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1239](https://github.com/leptoskit/leptoskit/pull/1239)

`SignIn::return_to` takes the sign-in page's `?return_to=`, such as `/oauth/authorize?…` when another app sent someone to sign in with yours, and goes there once they sign in, by any method.

Only a path on your own site is followed.

Someone already signed in is asked to continue or to sign in as someone else, so an app that asks people to sign in again can't loop.

A provider sign-in comes back to the sign-in page with the same `?return_to=`, so a second step is finished there first.

A provider sign-in on its way back to a sign-in page whose `?return_to=` is `/oauth/authorize` now asks the provider for that request's `max_age`, and `prompt=login` with `login_after`, as one going straight there does.

With the `idp` feature, `Account`'s Security page lists the apps the person let use their account, after their devices: each app's name, the host it's served from when it names itself by a URL, what it may do, and when it was last used, with Disconnect.

LeptosKit Cloud's console shows the CLI there once it signs in.

#### Set up SAML single sign-on from the organization page

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1298](https://github.com/leptoskit/leptoskit/pull/1298)

Where the server has SAML (`leptoskit_auth`'s `saml` feature), `OrganizationProfile`'s single sign-on form offers a choice of OpenID Connect or SAML.

For SAML, it shows the app's entity ID and ACS URL to enter at the identity provider in place of the redirect URI.

It then takes the provider's metadata, as its URL or XML, or its issuer, SSO URL, and signing certificate.

A blank certificate keeps the ones saved.

The connection lists each certificate's subject, SHA-256 fingerprint, and expiry, and warns when one has expired or expires within 30 days.

`Messages` gains the words for these (`sso_protocol`, `sso_entity_id`, `sso_acs_url`, `sso_metadata`, `sso_certificate`, and others), with English defaults.

`SsoCertificate` gains `expired` and `expires_soon`: whether the certificate had expired, or expires within 30 days, when the server answered.

#### Name, rename and remove passkeys in the console

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1137](https://github.com/leptoskit/leptoskit/pull/1137)

The Cloud console's account page now asks for a passkey's name before the browser asks for the passkey, starting from the name the server would give it ("Passkey on Firefox on macOS").

Each passkey has a pencil button that renames it in place, with the server's rules (1 to 100 characters) checked before anything is sent, and a bin button that asks "Remove …?" in the row before removing it.

Both icon buttons keep a 44-pixel target, the focus ring and a spoken name such as "Remove Work laptop".

Focus moves into a field when it opens and back to the button that opened it when it closes; `Enter` saves and `Escape` cancels.

While the browser asks for the passkey, the page says so.

Adding a passkey no longer waits for the "A passkey was added" email.

`leptoskit_auth` sends its security notices (a passkey, authenticator, wallet, password or provider added or removed) without holding up the answer, so a slow mail server no longer keeps the page waiting after the person has confirmed.

The notice is still sent, and a mailer that delivers at once, such as the development mailbox, has delivered it before the answer goes.

#### Disabling an account stops its cloud API tokens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1270](https://github.com/leptoskit/leptoskit/pull/1270)

An app can now register `OnDisableAccount` with `AuthBuilder::on_disable_account`, which runs in the transaction that disables an account, so rows the schema can't see can end with it.

LeptosKit Cloud registers that hook: disabling an account revokes the API tokens it minted, with an entry in the audit log.

API-token authentication and live-connection leases also refuse a token whose creator's account is disabled, so a token minted before the disable stops working even if its revocation was missed, just as the account's sessions and CLI delegation already do.

#### Merging an account away retires its cloud credentials

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1266](https://github.com/leptoskit/leptoskit/pull/1266)

An app's `OnMerge` now runs when a merge moves only the login, not just when it brings the account's data, so an app whose rows the schema can't see can resolve them in the merge's transaction.

LeptosKit Cloud registers that hook: merging an account revokes the API tokens it minted and the invitations it had pending, moves its memberships and their roles to the surviving account (whose own role stands when it's the stronger one), carries its personal organisation on as a team's, and moves its operator, cloud grant, and waitlist rows to the survivor.

API-token authentication also stops answering for a token whose creator's account is gone, so no credential outlives the account that minted it even if older rows were left behind by an earlier merge.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Ask a provider for a fresh sign-in with max_age

_Owner:_ Ifiok Jr. · _Introduced in:_ [63d5b48](https://github.com/leptoskit/leptoskit/commit/63d5b48962127806cc2c569b9d025c3abd4e9181)

`ProviderOptions` says what a provider sign-in asks for besides who the person is.

`ProviderOptions::fresh(max_age)` sends OpenID Connect's `prompt=login` and `max_age`, and the callback then requires the ID token's `auth_time`, no older than `max_age` plus a minute of clock skew, as OpenID Connect Core §3.1.2.1 and §3.1.3.7 say.

A token without one, with an older one, or with one in the future fails the sign-in with the `provider` error code.

The `max_age` is kept with the flow on the server, beside the nonce and PKCE verifier, so a browser that strips it from the authorization address loosens nothing.

- `Auth::start_provider_with(provider, me, redirect_to, options, request)` starts such a sign-in, and `Auth::provider_sign_in_redirect(provider, redirect_to, options, request)` answers an axum route with a `303` to the provider and the binding cookie.
- A session a fresh sign-in starts is dated by the provider's `auth_time`. `Provider::trust_auth_time(true)` dates every session from that provider the same way, and requires `auth_time` on each of its sign-ins.
- `SignedIn::authenticated_within(window)` says whether the person proved who they are within `window`.
- A `max_age` with a provider that issues no ID tokens, such as GitHub, is refused with `unsupported`.

```rust
let response = auth
	.provider_sign_in_redirect("main", Some("/danger"), ProviderOptions::fresh(Duration::from_secs(300)), &request)
	.await?;
```

Sign-ins that use none of this are unchanged: their sessions are dated by when they started, whatever the provider's `auth_time` says.

- `AuthBuilder::build` refuses `trust_auth_time(true)` on a provider that issues no ID tokens, such as GitHub, with a configuration error, since it would never have an `auth_time` to read.
- An account with a second factor keeps the provider's `auth_time`: the session that `/auth/second-factor` finishes is dated by the earlier of the provider's sign-in and the start of the second step, not by when the code was typed.
- A provider sign-in whose `redirect_to` is this site's own `/oauth/authorize`, as `leptoskit_idp` sends someone to sign in, asks the provider for that request's `max_age`, and for `prompt=login` when it carries `login_after`, and needs an `auth_time` that recent. A provider without ID tokens is refused with `unsupported` there.

`authenticated_within` says when a session started, or, through a provider that says so, when its owner last authenticated there.

A session started by an email code, or by a provider that doesn't send `auth_time`, is dated by when it started here, so it doesn't prove its owner signed in again; the guide says so, and how to ask for a second factor too.

- **Make `Keys::seal` and `Keys::open` public.** Another crate can now seal bytes under a set of rotating keys, bound to the context parts it names, the way sessions and codes already are. `Keys::shares_key_with` says whether two sets hold the same key under any name, so a server can refuse to use one key for two jobs. _Owner:_ Ifiok Jr. · _Introduced in:_ [25cddbe](https://github.com/leptoskit/leptoskit/commit/25cddbed387b5b2483808d0171a5b063884ba739) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Ask a provider to sign in again

_Owner:_ Ifiok Jr. · _Introduced in:_ [f25ea8c](https://github.com/leptoskit/leptoskit/commit/f25ea8c94f5875355ce081afae5ac92a652cee48) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`StartProvider` has a `prompt` field.

`Some(Prompt::Login)` asks the provider to sign the person in again even when someone is already signed in there, which is how a person switches to another account.

`Some(Prompt::SelectAccount)` shows the provider's account picker.

The value reaches the provider's authorization page as OpenID Connect's `prompt` parameter, and a provider that doesn't know the parameter ignores it.

```rust
sign_in.mutate(StartProvider {
	provider: "main".into(),
	redirect_to: Some("/admin/sign-in".into()),
	prompt: Some(Prompt::Login),
});
```

Code that builds a `StartProvider` needs `prompt: None` to keep today's behaviour.

#### Add invite redemption and 1-click Solana wallet billing

_Owner:_ Ifiok Jr. · _Introduced in:_ [2d52af1](https://github.com/leptoskit/leptoskit/commit/2d52af17bc259c1bdfb11c76434fdc968844df3d)

Adds the invite-only redemption flow and 1-click Wallet Standard Solana subscription management to the LeptosKit Cloud console, along with semantic element hydration regression tests.

- **Invite-only redemption screen (`leptoskit_cloud_app`):** gates signed-in accounts with `whoami.admitted == false` to `/invitations` across `/`, `/welcome`, and console routes, offering an accessible invite-code form backed by `redeem_cloud_invite`, clear error reporting, a `lk cloud invite redeem <code>` CLI hint, and a sign-out escape hatch.
- **Browser Wallet Standard Solana transactions (`leptoskit_auth`, `leptoskit_cloud_app`):** exposes `connect_wallet`, `sign_and_send_solana_transaction`, `broadcast_signed_solana_transaction`, `SignedTransaction`, and `solana_chain_id` on `leptoskit_auth::client` using Wallet Standard `standard:connect`, `solana:signAndSendTransaction`, and `solana:signTransaction` fallback in pure Rust/Wasm, and wires 1-click subscribe, cancel, and resume controls on `/<org>/settings/billing` alongside CLI instructions.
- **Semantic element hydration tests (`leptoskit_native`):** audits the web renderer to confirm zero tachys `custom()` elements remain and adds regression coverage for every semantic `Tag` variant and labelled form inputs across reactive rebuilds.

#### Control-plane scaling, HA sweeper, CA TLS, and billing

_Owner:_ Ifiok Jr. · _Introduced in:_ [713fddf](https://github.com/leptoskit/leptoskit/commit/713fddf6095efdf17fbbbbd7e6ea87d9c2d586a6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- `leptoskit_db` now supports custom Postgres CA PEM bundles via `sslrootcert=` or `PGSSLROOTCERT`, and adds session-scoped `Db::try_advisory_lock` for HA leader coordination.
- `update_environment` enforces plan scale limits (`max_size`, `max_replicas`, `require_sleep`, also exposed on `PlanLimits` and enforced on `rollback`) and queues an immediate live-scale cluster release when the caller holds `Permission::Deploy` (allowing scale-down even over spend cap, skipping no-op rollouts, honoring cluster facts, and preserving `schema_uncertain`). Forward deploys clear `scale_differs` once applied.
- Added `cluster_environments` worker RPC so restarted cluster workers immediately re-hydrate tracked environments for status, logs, and compute metering.
- `ShippingSettings` gains O(1)-tracked `organization_runtime_log_cap` (via `log_usage.runtime_bytes`), `run_sweeper` (`LEPTOSKIT_CLOUD_SWEEPER`), and Postgres advisory-lock sweeper leader election across HA replicas.
- Hardened `S3Store` (disabled redirects, bounded streaming hash concurrency, `400`/`403`/`501` checksum fallback, content-length check), `Stripe` (sanitized error telemetry and key length check), `subscriptions` (concurrent checkout customer conflict handling and overdue sweep rotation), and `bootstrap_operator` (concurrency-safe, checks disabled accounts, runs once per database and is not repeated after a revoke).
- `leptoskit_cloud_app` adds a `production = ["ssr", "postgres"]` feature flag.

#### Responsive HTML emails with `leptoskit_email`

_Owner:_ Ifiok Jr. · _Introduced in:_ [a1483bc](https://github.com/leptoskit/leptoskit/commit/a1483bc734b5615aa5f878d221eeb9d7989959ea)

Adds a new `leptoskit_email` crate (re-exported as `leptoskit::email` behind the `email` feature) modeled on React Email for building responsive, cross-client HTML emails with automatic plain-text fallbacks:

- **Components**: `Html`, `Head`, `Font`, `Style`, `Preview`, `Body`, `Container`, `Section`, `Row`, `Column`, `Heading`, `Text`, `Button`, `Link`, `Img`, `Hr`, `CodeInline`, `CodeBlock`, `Markdown`, `Badge`, `Callout`, `Span`, `Strong`, `Em`, `Br`, and `RawHtml`.
- **Pixel-based Tailwind CSS inlining**: static utilities compile directly into inline `style` attributes in pixels for Outlook compatibility, while `dark:`, `sm:`, `md:`, `max-sm:`, and `hover:` variants emit deduplicated stylesheet rules in `<head>`.
- **Cross-client hardening**: XHTML 1.0 Transitional DOCTYPE, Outlook VML/Office XML 96 DPI scaling, MSO ghost-table container widths, MSO hair-space button padding, Yahoo/AOL body table wrapping, Outlook/Klaviyo `<td>` padding splitting, and spam-filter-safe inbox preheader padding.
- **HTML + plain-text delivery in `leptoskit_auth`**: `Mail` now carries an optional `html` body; `SmtpMailer` sends RFC 2046 `multipart/alternative` messages (`text/plain` fallback + `text/html`), `WebhookMailer` includes `"html"` in its signed JSON payload, and `AuthBuilder::email_renderer` lets apps customize templates (defaulting to `DefaultEmailRenderer`).
- **Branded LeptosKit Cloud emails**: sign-in verification codes, organization invitations, and account security notifications sent from LeptosKit Cloud now use `leptoskit_email` in the cloud console's paper-and-ink palette with dark mode support, mobile responsiveness, and plain-text fallbacks.

### Fixes

- **Count a request by its connection without the header.** With `client_ip_header` set, a request the header was missing from, or whose header wasn't an address, had no address at all, and the limits kept per address didn't count it. Such a request is now taken to come from its connection's address. _Owner:_ Ifiok Jr. · _Introduced in:_ [373ad29](https://github.com/leptoskit/leptoskit/commit/373ad295394a26e69e883a6b28983d35b7e3f02d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Sign-in's IP limits count an IPv6 /64 as one address.** The limits per IP address on sign-in, such as 20 emailed codes an hour and 120 sign-ins started a quarter of an hour, counted each IPv6 address on its own. A caller with one IPv6 network is given a whole `/64` of addresses, so using a different one for every request never reached a limit, and they could send, try and start far more than one address may. Each limit now counts a `/64` as one address, as the RPC guard and LeptosKit Cloud's rate limit already do. An IPv4 address still counts on its own, and the audit trail still records the exact address. _Owner:_ Ifiok Jr. · _Introduced in:_ [b0fc5c2](https://github.com/leptoskit/leptoskit/commit/b0fc5c2696b1e53a608da714995060114d0fd501) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **The development mailbox keeps the newest 500 emails.** `Mailbox` kept every email it was given for as long as the process ran. An app whose callers can trigger email, as a public demo's sign-in codes and invitations do, grew without end. It now keeps the newest 500, `Mailbox::CAP`, and drops the oldest past that, so what it holds and the page that shows it stay small. _Owner:_ Ifiok Jr. · _Introduced in:_ [5a3441c](https://github.com/leptoskit/leptoskit/commit/5a3441c2f08d5c39c8cccbb381e2e2a5097bbbf7) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Native sign-out clears the session query when offline.** `sign_out_mutation()` now clears a native app's session query when it forgets its local tokens, including when the server is unreachable or refuses the request. The mutation still reports that error: local sign-out does not claim the server revoked the session. A browser keeps its session query on failure because its cookie remains until the server removes it. _Owner:_ Ifiok Jr. · _Introduced in:_ [10a1d5d](https://github.com/leptoskit/leptoskit/commit/10a1d5dbcfd61ecb6eaefa14e0a55670a5680dcd) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_auth: sign-in and sessions

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_auth` is sign-in for leptoskit apps, stored in the app's own database: the `auth` schema pack, revocable sessions, email codes, authenticator apps with recovery codes and step-up, passkeys, third-party providers, opt-in passwords, Solana wallets, account merging, and the signed-in user that access policies read.

Enable `auth` on `leptoskit`, plus `auth-passkeys`, `auth-providers`, `auth-passwords`, `auth-solana`, `auth-smtp`, or `auth-webhook` in the server's crate for the parts that need them.

The headless client works on the web and in the generated iOS, Android, and macOS apps, where it uses the passkeys, web-auth, secure-store, and HTTP plugins.

`leptoskit_idp` turns the same accounts into an OIDC provider.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
