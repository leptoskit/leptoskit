# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Logos for projects and organisations, and profile pictures

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1791](https://github.com/leptoskit/leptoskit/pull/1791)

A project and an organisation can each have a logo in the LeptosKit Cloud console, and a person can have a profile picture. They show beside the name in the side rail, the list of organisations, the project cards, the members list, and the account button; without one, the first letter of the name shows instead, as before.

An organisation's owners change its logo under **Settings → General**, and a project's owners, admins, and developers change its logo on the project's settings page. Each person changes their own picture on their account page. Pick a PNG, JPEG, WebP, or SVG file: the console turns it into a square PNG 256 pixels across before it sends it, showing a logo whole and a photo's middle square.

The control plane keeps the pictures itself and refuses anything but a square PNG from 32 to 512 pixels a side and at most 256 KiB. `set_organization_picture`, `remove_organization_picture`, `set_project_picture`, and `remove_project_picture` change them, and `OrganizationSummary`, `ProjectSummary`, and `Member` carry a `picture` address when there is one. A person's picture belongs to their personal organisation, so it goes when that organisation stops being personal.

`OrganizationProfile` in `leptoskit_auth_ui` takes `logo(mark, field)` and `member_mark(mark)`, so an app that keeps logos itself can show its own mark in the header and the members list and its own field in place of the logo address.

### Fixes

- **Let a password manager answer "Confirm it's you".** While a step-up passkey ceremony runs, the "Confirm it's you" modal closes without dropping the waiting change so browser-extension passkey managers (such as 1Password) are no longer blocked behind the modal `<dialog>` backdrop and inert page. If the passkey fails or is cancelled, the dialog returns with any problem shown; on success, the waiting change runs as before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1785](https://github.com/leptoskit/leptoskit/pull/1785)
- **Keep what is typed in auth fields on the web.** Text fields in the drop-in auth screens, the auth pages and notes app written by `leptoskit new` and `leptoskit generate auth`, and the MCP personal access token form snapped back to their last drawn value on the web, one keystroke at a time. They keep what is typed now. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1789](https://github.com/leptoskit/leptoskit/pull/1789)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

#### Let a role not see an organization's members

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1561](https://github.com/leptoskit/leptoskit/pull/1561)

A role your app adds in `[auth.organizations.roles]` now has only the permissions you list for it. Before, every role could also see who is in the organization. List `members:read` for the roles that should keep it. The organization page leaves Members out for a role without it.

`OnOrganization` also hears `OrganizationChange::Accept` once someone has accepted an invitation, with the membership it gave them.

#### Account screens keep focus and say what happened

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1545](https://github.com/leptoskit/leptoskit/pull/1545)

The drop-in account and organization screens now keep keyboard focus when a form is refused or a row goes away, and announce what was done, such as "Removed ana@example.com". A code can be sent again after 30 seconds, with the wait counted down. A slug is checked as it is typed, and a problem with it names every character that has to go.

`Messages` has new methods for these sentences, each with an English default. `SlugError::characters` in `leptoskit_config` returns the same list for your own forms.

### Fixes

#### Per-environment Test & Seeding MCP for LeptosKit Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1612](https://github.com/leptoskit/leptoskit/pull/1612)

LeptosKit Cloud deployments now provide a dedicated, per-environment Streamable HTTP MCP (`2026-07-28`) endpoint (`/api/{org}/{project}/{env}/test-mcp`) so AI agents and QA teams can create synthetic test users, sign in via one-time browser links or short-lived bearer tokens, read intercepted verification emails, seed backdated historical data with typed `#[mcp::fixture]` handlers, call app RPCs under real row-level security, and clean up entire test runs—while strictly isolating real customer accounts and keeping production locked behind a three-key defense.

- **`leptoskit_db`:** Added `Id::at(Timestamp)` for backdated UUIDv7 primary keys and `insert_row` / `insert_rows` for seeding rows with explicit IDs.
- **`leptoskit_config`:** Added `[cloud.test_mcp]`, `[cloud.test_mcp.production]`, and non-production `[cloud.environments.<name>].test_mcp` configuration with updated JSON schemas.
- **`leptoskit_auth`:** Added `auth.test_accounts` synthetic-user tracking, `Purpose::TestSignIn` one-time sign-in links (`/auth/test-sign-in`), in-memory `TestInterceptMailer` / `TestMailbox` isolation, fail-closed `TestEnvironmentKind` detection from `LEPTOSKIT_ENVIRONMENT_KIND`, and `/auth/test/*` platform endpoints that refuse real accounts (`403 not_synthetic_account`).
- **`leptoskit_mcp` & `leptoskit_mcp_macros`:** Added `#[mcp::fixture(canary = ..., environments = [...])]`, `FixtureCx` (`create_user`, `require_synthetic`, `backdate_days`/`backdate_hours`, `id_at`, `insert_row`/`insert_rows`, `as_synthetic`), and `TestHarness` (`/_leptoskit/test/*`).
- **`leptoskit_cloud`, `leptoskit_cli` & `leptoskit_cloud_app`:** Added `LEPTOSKIT_ENVIRONMENT_KIND` release injection, environment-bound `test_data` / `test_canary` API tokens, per-environment `EnvironmentTestPolicy` (`Disabled`, `Enabled`, time-boxed `Window`, bounded `Canary`) requiring Owner/Admin fresh-MFA on `Production`, the Streamable HTTP Test MCP server, `lk cloud test {status, enable, disable, token create, mcp-config}`, read-only `cloud_test_status` in `lk mcp`, and the Console UI Test & Seeding MCP card.

- **Keep operator account actions visible on narrow screens.** Account actions now wrap below the account details so operators can see the full Delete account button. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1469](https://github.com/leptoskit/leptoskit/pull/1469)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_auth_ui` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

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

#### Remember how this device signed in last

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1219](https://github.com/leptoskit/leptoskit/pull/1219)

`leptoskit::auth::client::last_sign_in()` and `use_last_sign_in()` say how this device signed in last, as a `SignInMethod`: an emailed code, a password, a passkey, a provider such as `google`, or a wallet such as `Phantom`.

Every first step that works keeps its way, in the browser's `localStorage` or a native app's secure store.

It never leaves the device, and signing out keeps it.

`SignIn` puts that way first and marks it "Last used", so the person comes back the way they came before instead of making a second account.

The words come from `Messages::last_used`.

#### Organization switcher, organization page, and join page

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1268](https://github.com/leptoskit/leptoskit/pull/1268)

`leptoskit_auth`'s client has a query or a change for each organization route, the same in the browser, in native apps, and while the server renders a page: `use_organizations()`, `use_active_organization()`, `members()`, `organization_invitations()`, `my_invitations()`, and `invitation()`, and `organization_roles()` read them, and `create_organization()`, `update_organization()`, `delete_organization()`, `set_member_role()`, `remove_member()`, `leave_organization()`, `invite_member()`, `revoke_invitation()`, `accept_invitation()`, `accept_my_invitation()`, `decline_invitation()`, and `choose_organization()` change them and refresh what they touch.

The new `GET /auth/session/organization` answers which organization the session works in, `GET /auth/organizations/roles` (`Auth::organization_roles`, `RoleInfo`) lists the roles to choose from with the default one marked, and `ActiveOrganization::can` checks a permission, with an owner allowed everything.

`leptoskit_auth_ui` adds `OrganizationSwitcher`, like Clerk's `<OrganizationSwitcher />`: the organization the session works in, with its logo or initials, and a menu that switches to the person's other organizations or their personal account, joins the ones they were invited to, and makes a new one in a dialog.

"Manage organization" opens `OrganizationProfile` in a dialog, or runs `.manage_organization(..)`, `.on_switch(..)` runs after a switch, and `Element::OrganizationButton` and `Element::OrganizationLogo` take more classes.

`OrganizationProfile`, like Clerk's `<OrganizationProfile />`, is the organization's page: General changes its name, short name and logo, leaves it, and deletes it for an owner who types its name and confirms it's them; Members lists everyone with their roles, invites people by email with a role, and revokes unanswered invitations, each as far as the person's role allows; `.page(..)` adds the app's own pages.

`JoinOrganization` is the page an invitation's link opens: who invited them to what, then Join or Decline, with the sign-in screen first for someone signed out.

With `[auth.organizations]`, `lk generate auth` puts `OrganizationSwitcher` in the bar over the app and adds `/organization` and `/join` routes (or `auth::screens().organization()` and `.join(invitation)` for apps without the file router).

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

#### Drop in an account page with `Account`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1213](https://github.com/leptoskit/leptoskit/pull/1213)

`leptoskit_auth_ui::Account` is a drop-in account page, like Clerk's `<UserProfile />`, on the web and natively.

Call `leptoskit_auth_ui::provide(appearance)` once when the app starts, then draw `Account::new()` wherever the app keeps its settings.

- **Profile** lists the person's email addresses with Primary and Unconfirmed badges. They add another with a code sent to it, make a confirmed one primary, or remove one.
- **Security** lists their active devices ("Firefox 133 on macOS", "Lagos, NG · 203.0.113.9", "This device") with a sign-out button for each and for every other device, then their recent activity a page at a time, then deleting the account once they type "delete my account". `Account::delete_account(false)` hides that for apps that turn `[auth] account_deletion` off.
- A change the server wants fresh proof for opens a "Confirm it's you" dialog that offers only the factors the account has: a passkey, the authenticator app, or a backup code. Then the change goes through. When the server wants a fresh sign-in instead, the dialog says so and offers to sign out.
- `Account::page("Billing", billing)` adds the app's own pages after Security.

Every word comes from the new `Messages` trait, with English defaults for each method.

Override the ones you change, or answer them from `leptoskit_l10n`, and pass yours to `provide_messages`.

Each page's queries run only while it's shown.

New `Element` parts (`Sidebar`, `SidebarHeader`, `Overlay`, `RowText`, `RowHeading`, `RowActions`) take classes like the rest.

#### Connected accounts, wallets, and merging on Account

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1216](https://github.com/leptoskit/leptoskit/pull/1216)

The `Account` page's Profile page now has everything Clerk's does, plus merging:

- **Connected accounts** list each provider the person signs in with ("Google", "Ada Lovelace · connected 18 November 2026"), with Disconnect, and a Connect button for each provider the server offers that isn't connected yet. Coming back from the provider, the page says whether it connected, was already connected, or why it failed. When a provider gave an address it doesn't vouch for, "Add ada@users.example" sends that address a code through Email addresses.
- **Merging.** When connecting a provider or a wallet, or adding an address, finds another account of the person's, the page offers to merge it in. The offer says when that account was made and what moves (addresses, connected accounts, wallets, passkeys). The person chooses whether its data comes too, with the app's preview ("Moves 12 posts."). The page asks for the other account's code or passkey when it has two-step verification.
- **Wallets**, when the server takes them: each linked Solana wallet with Private or Public and Can sign in, showing or hiding it on the profile, letting it sign in or not, and unlinking it. There is a Link button for each wallet app the browser offers.
- `Account::profile_details(render)` puts the app's own profile details, such as a name and picture, at the top of the page.

New `Element` parts `Choice` and `ChoiceSelected` take classes like the rest, and `Messages` gains the words for these sections.

#### Manage passkeys and two-step on the Account page

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1215](https://github.com/leptoskit/leptoskit/pull/1215)

The `Account` page's Security page now covers every way the person signs in, above their devices:

- **Password**, when the server takes passwords: set one, change it (which signs out other devices), or remove it. The rules show under the field, and an empty, short or long password is caught before it's sent.
- **Passkeys**, each named ("1Password"), with when it was created and last used and whether it's synced. Add one, rename it in place, or remove it.
- **Two-step verification**: set up an authenticator app from a QR code drawn on the device (or the setup key, in groups of four), turn it on with a code from it, or turn it off. Backup codes show how many are left and can be made again. New codes, from the first second factor or made again, show once with "I've saved them".

Every change goes through "Confirm it's you" when the server asks for it.

Closing a passkey prompt shows no error.

New `Element` parts `QrCode`, `Secret` and `Codes` take classes like the rest, and `Messages` gains the words for these sections.

#### Style the drop-in sign-in screens with an Appearance

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1212](https://github.com/leptoskit/leptoskit/pull/1212)

A new crate, `leptoskit_auth_ui` (the `auth-ui` feature, `leptoskit::auth_ui`), will hold drop-in sign-in and account screens.

This first part is the `Appearance` they draw with, on the web and natively:

- `Variables` sets a light and a dark colour for each `Role` (`primary`, `card`, `muted-foreground`, and the rest), the corner radii, and a typeface. Each colour is a CSS custom property (`--lk-auth-primary`, `--lk-auth-primary-dark`) with the appearance's colour as its fallback, so a stylesheet or `Theme::set_color` can recolour the screens too.
- `Appearance::element(Element::PrimaryButton, "rounded-full")` gives any part more Tailwind classes. A default class gives way to an app class that sets the same properties, so `bg-violet-600` replaces the default background in light and dark and on hover without `!important`, while `px-6` refines the default padding.
- `Appearance::unstyled()` keeps only the classes each part needs to work.
- `Layout` holds the app's logo and name, where the provider buttons go, and the footer's links.

`provide_appearance` and `use_appearance` pass it to the screens.

The default colours reach WCAG's 4.5:1 for text and 3:1 for field edges in both appearances.

#### Drop-in consent and device screens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1238](https://github.com/leptoskit/leptoskit/pull/1238)

With the `idp` feature (on in `leptoskit` when `auth-ui` and `idp` are), `leptoskit_auth_ui` has the two screens "Sign in with your app" needs, in the look of the other drop-in screens.

`Consent::new(request)` names the app asking, and the host it's served from when it signs in by URL.

It lists what the app asks for, warns when it sends people back to their own device, and goes back to the app after either answer.

`DeviceCode::new(user_code)` takes the code a CLI or a TV shows, or reads it from the device's link, then asks the same way.

Someone signed out sees `SignIn` first.

`Element::Permissions` and `Element::Permission` style the list of what an app asks for, and `Messages` has their words.

`leptoskit_auth::client::go_to` sends the browser to an address, such as back to the app a consent page answered.

- **A Developers page for the apps people register.** With the `idp` feature, `Account::developer_apps()` adds a Developers page after Security, for a server whose `[auth.idp] developer_portal` is on. It lists the apps the person registered, each with its client ID, where its sign-in comes back to, and what it may ask for; a form registers another, with a secret or without one for a browser or phone app; and "New secret" and "Delete" each say what they'll do and ask first. A new secret is shown once, beside the app's client ID, until the person says they copied it. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1240](https://github.com/leptoskit/leptoskit/pull/1240)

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

#### Organization screens for verified domains and requests

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1278](https://github.com/leptoskit/leptoskit/pull/1278)

`OrganizationProfile`'s General page lists the organization's verified domains for those with `domains:manage`.

They add a domain and verify it with a code sent to an address there, or by adding the DNS record it shows and checking it.

They choose how people there join: invitation only, join at once, or ask to join.

They can also remove a domain.

Its Members page lists requests to join, with Accept and Decline.

`OrganizationSwitcher`'s menu suggests the organizations whose domains let the person in, with "Join" or "Request to join", and shows "Requested" until someone answers.

`Messages` gains the words for these, such as `domains_title`, `enrollment`, `domain_dns_hint`, `requests_title`, and `suggestions_title`.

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

- **Sign in again the app's way.** `provide_sign_in_again(f)` says how someone signs in again when a change needs a recent sign-in. "Confirm it's you" then shows **Sign in again**, which runs `f`, in place of **Sign out to sign in again**. An app whose sessions come from another site provides it, such as `leptoskit-admin`, which sends the person to sign in at its main site and back to the page they were on. The new message is `Messages::sign_in_again_elsewhere`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1378](https://github.com/leptoskit/leptoskit/pull/1378)

#### Passwords and provider marks on SignIn

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1218](https://github.com/leptoskit/leptoskit/pull/1218)

`SignIn` signs in with a password when the server takes them.

"Sign in with a password" opens the address and password fields, which tell password managers what they hold.

"Forgot your password?" emails a code, and the reset step takes the code and a new password, checked against the server's length rules before it's sent.

Provider buttons show the provider's mark: all 20 built-in providers have one, Google's and Microsoft's in their colours and the rest in the button's text colour, so they read in light and dark.

Past three providers, the `Layout`'s automatic style shows a row of marks, each named for screen readers.

A provider without a mark shows its name.

Wallet buttons show the wallet app's own icon.

#### Drop-in SignIn and SecondStep screens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1217](https://github.com/leptoskit/leptoskit/pull/1217)

`leptoskit_auth_ui::SignIn` is the sign-in screen, like Clerk's `<SignIn />`, drawn from leptoskit's components so it renders in the browser and natively:

- An email address, then the code emailed to it. The same steps sign up a new address. The code field offers the code from the email where the system can, and a rate limit counts down on the button ("Try again in 30 s").
- "Continue with …" for every provider the server set up, above or below the address as the `Layout` says, as buttons with words or, past three, a row. Coming back from a provider, the screen says how it ended, and offers a separate account when the provider's address belongs to another one.
- A passkey, from its button or the email field's suggestions, and a Solana wallet when wallets may sign in.
- The second step for an account with two-step verification, after any first step: the authenticator app, a backup code, or a passkey, offering only what the account has.
- The `Layout`'s logo and app name ("Sign in to Acme") and its footer links. `SignIn::redirect_to` names the page a provider sign-in comes back to, and `SignIn::signed_in` shows the app's own screen once someone is signed in.

`SecondStep` shows the second step on its own, for a page a provider sign-in comes back to that doesn't show `SignIn`.

New `Element` parts `Providers` and `ProviderRow` take classes like the rest, the footer's links sit further apart, and `Messages` gains the sign-in words.

- **Apps can keep an organization from being deleted.** `OrganizationProfile::undeletable(why)` keeps the drop-in organization page from offering to delete the organization. Its owner reads `why` where the button would be, such as for an organization that goes with its owner's account. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1337](https://github.com/leptoskit/leptoskit/pull/1337)

#### Add the drop-in UserButton

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1221](https://github.com/leptoskit/leptoskit/pull/1221)

`UserButton` is the signed-in person's picture, or their initials, like Clerk's `<UserButton />`.

Pressing it opens a menu with their name and primary address, "Manage account", the app's own entries (`item` and `link`), and "Sign out".

"Manage account" opens the `Account` page in a dialog, or runs the app's `manage_account`, such as going to a settings route.

The app gives the person's name and picture with `name` and `picture`, and `show_name` shows the name beside the picture.

The button shows nothing while no one is signed in, and the menu and dialog close when the person is signed out some other way.

New `Element` parts restyle the menu's top (`MenuHeader`, `MenuTitle`, `MenuDetail`) and the dialog (`Dialog`, `DialogClose`).

New `Messages`: `account_menu`, `manage_account`, `close`.

#### People can delete their Cloud account

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1229](https://github.com/leptoskit/leptoskit/pull/1229)

The console's Security page now offers **Delete account**.

The control plane deletes the person's own organisations along with the account, once those have no projects and no subscription that will charge again.

It takes them out of organisations other people stay in, stopping their tokens and the invitations they sent there, and takes away their operator role.

Some things have to be dealt with first: being the only owner of a team others are in, an organisation that still has projects or a renewing subscription, or being this cloud's only operator.

When any of these remain, nothing is deleted, and one sentence names all of them.

Once the account is gone, the browser loads a fresh sign-in page.

`leptoskit_auth_ui`'s `Account` gains `on_deleted`, which says where to go once the account is gone.

Its alerts and notices now wrap a long message inside their box instead of cutting it off.

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

#### A CLI can ask for a recent sign-in

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1384](https://github.com/leptoskit/leptoskit/pull/1384)

A device that signs in with the device flow can now ask for a recent sign-in, as an app can at `/oauth/authorize`, so a CLI can do what needs one.

- `POST /oauth/device_authorization` takes `max_age`, in seconds. Approving with an older proof answers `step_up_required`, or `reauthenticate` for someone with no second factor, until the person confirms it's them; any proof given after the device asked counts, so `max_age=0` asks for a new one every time. The tokens' `auth_time` is when the person last proved who they are, a step-up included. `Idp::authorize_device` takes the `max_age`, and the device codes table gains a column for it.
- `leptoskit_auth_ui`'s `DeviceCode` asks the person to confirm it's them, or to sign in again, then approves. `ConfirmItsYou` is the same dialog for an app's own screens.
- `lk cloud login --fresh` asks for one, and LeptosKit Cloud's device page asks the person to confirm it's them before approving it. Changes that need a recent sign-in, such as changing an app's users, then work from the CLI for five minutes.

#### Add leptoskit_mcp_ui screens and Consent access levels

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1376](https://github.com/leptoskit/leptoskit/pull/1376)

Add drop-in MCP UI components (`leptoskit_mcp_ui`, exposed via `leptoskit/mcp-ui`) and downgradeable access-level consent pickers (`Consent::access_levels` in `leptoskit_auth_ui`):

- `ConnectAi` with extensible `ProviderCardRegistry` (Claude, Claude Desktop, ChatGPT/Codex, Gemini, Grok/xAI, Meta Muse, Cursor & VS Code deeplinks, plus custom provider registration/hiding/reordering).
- `ConnectedAiApps` unified screen for OAuth 2.1 connected AI assistants and Personal Access Tokens with access-level badges and instant Disconnect / Revoke.
- `PersonalAccessTokens` creation sheet with `default_cap` preselection, expiry presets, one-time secret reveal, and revocation.
- Typed `leptoskit_mcp::ConnectMetadata` shared between `/.well-known/mcp-connect.json` and client UIs.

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

### Fixes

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

#### Passkey managers drop removed passkeys

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1250](https://github.com/leptoskit/leptoskit/pull/1250)

The browser client now keeps the person's passkey manager in step with the server, through the [WebAuthn Signal API](https://developer.chrome.com/docs/identity/webauthn-signal-api), where the browser has it (Chrome and Edge 132 and later, Safari 26).

- After each sign-in, each passkey added or removed, and each change of primary address, it reads the new `GET /auth/passkeys/signals` (`PasskeySignals`) and tells the passkey manager which passkeys the account still has, and the name they show. It stops offering removed ones. A browser without the API asks nothing.
- Signing in with a passkey no account has answers `404 unknown_passkey` (`AuthError::UnknownPasskey`) instead of `passkey_failed`, and the client tells the passkey manager to forget it.
- A passkey that came along when two accounts merged now signs in on its own. It carries the other account's user handle, which sign-in used to refuse.
- `ErrorResponse::passkey_was_chosen()` says whether a passkey sign-in failed after the person picked a passkey. The drop-in `SignIn`, the generated sign-in page, and Huddle now show such a failure when it began in the email field's suggestions, not only from the "Sign in with a passkey" button.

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

- **Password and wallet settings answer when they're off.** `GET /auth/password/config` and `GET /auth/wallets/config` now answer even when `sign_in_methods` leaves passwords or wallets out, and say they're off, so the drop-in `Account` asks without a 404 in the browser's console. `Auth::password_settings` and `Auth::wallet_settings` say the same. A row's actions in `Account` now go under its words once the words would be narrower than 180px, rather than squeezing them. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1227](https://github.com/leptoskit/leptoskit/pull/1227)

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

#### Cloud's account page is the drop-in Account

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1227](https://github.com/leptoskit/leptoskit/pull/1227)

LeptosKit Cloud's `/account` is now `leptoskit::auth_ui::Account` in the console's own look, so the console gains what apps get from `lk generate auth`: email addresses with a primary one, connected accounts, passkeys named after their provider, an authenticator app and backup codes, devices with their browser and version, and recent activity.

The username stays first on Profile, Sign out stays under the panel, and deleting the account stays off until it can hand over the person's organisations.

The panel's colours are the console's tokens (`--lk-auth-<role>: var(--cloud-<token>)`), and while focus is in it, `/` and `W` stay in its fields.

`Account` no longer claims the `main` landmark (its page is a labelled region, since the app's page or a dialog holds it), and it's as tall as what it shows: stacked under its navigation on a phone, or in a scrolling page, it no longer grows to the window's height.

#### Add MCP config, RPC dispatch seam, and OAuth hardening

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1364](https://github.com/leptoskit/leptoskit/pull/1364)

Prepares the core configuration, authentication, RPC, and identity-provider seams for first-class Model Context Protocol (MCP) support:

- **`leptoskit_config`**: Adds the `[mcp]` configuration table (`path`, `expose = "annotated" | "scoped" | "public"`, `auth`, `scope_visibility`, `allowed_origins`, `max_body_bytes`, `rate_limit_per_minute`, `[mcp.providers]`, and extensible `[mcp.plugins]` with `[mcp.plugins.custom.<id>]` custom provider hooks) plus MCP-ready `[auth.idp]` hardening options (`redirect_schemes`, `trusted_proxy_hops`, `oauth_rate_limits`, `gemini_non_rotating_refresh`).
- **`leptoskit_auth`**: Adds `Delegation::grant_id` and updates `Identify for Auth` so delegated OAuth tokens and machine clients derive isolated RPC caller keys instead of colliding on the nil session ID for rate limits and mutation idempotency receipts.
- **`leptoskit_rpc` & `leptoskit_rpc_macros`**: Adds `Via::Mcp`, exposes `Server::identify_caller`, `Server::dispatch_json`, and `Server::dispatch_json_with_identity` so non-HTTP frontends share full guard, rate-limit, transaction, and receipt semantics, and diagnoses misplaced `#[mcp::...]` attributes placed below `#[rpc::*]`.
- **`leptoskit_idp`**: Populates `Delegation::grant_id` from the token family, auto-registers `[mcp].path` as a protected resource in `Idp::from_config`, adds optional consent scope narrowing (`ConsentDecision::scopes` / `Idp::decide_with_scopes`), supports non-rotating refresh tokens solely for confidential Google Gemini clients (`oauth-redirect*.googleusercontent.com`) while rotating every public and CIMD client, validates SEP-837 `application_type`, allowlists built-in and configurable desktop redirect URI schemes (`cursor`, `vscode`, `vscode-insiders`, `windsurf`, plus `[auth.idp].redirect_schemes`), enforces a pre-auth 64 KiB body cap (`413`) and per-IP OAuth rate limits with `trusted_proxy_hops`, and adds `Idp::prune_unused_dynamic_clients` and `Idp::www_authenticate_challenge`.
