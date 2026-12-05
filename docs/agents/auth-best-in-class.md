# Design brief: best-in-class sign-in, for apps and for LeptosKit Cloud

Written 4 December 2026, against `main` at `c52b9ab2`. **Status: accepted, in progress** (steps 1 to 6 of the order of work are done). It builds on [auth-plan.md](auth-plan.md), whose phases Auth 1–6 and IdP 1–3 are built, and on the [threat model](auth-threat-model.md).

## What the owner asked for

Sign-in that feels like Clerk's in T3 Code, on every platform, and better: Clerk, WorkOS, and the rest researched, then leptoskit given everything they have and more. In particular:

- a sign-in and account UI that is built in, and that Tailwind can restyle completely;
- two-step verification with an authenticator app, a passkey as the second step after an emailed code, and the second step still asked for after "Continue with Google" or any linked account;
- single sign-on for companies (SAML and OpenID Connect);
- any OAuth or OpenID Connect provider, where only providers that really prove someone owns an address count as verifying it, and the developer can change which;
- an app that is itself the identity provider ("Sign in with MyApp"), made seamless;
- the same experience in LeptosKit Cloud's own console.

The reference is Clerk's account panel: a profile with the primary address and connected accounts; passkeys named "1Password" with when each was added and last used; an authenticator app marked "Default" and backup codes; active devices with the browser and its version, the IP address and city, and "This device"; and deleting the account.

## What leptoskit has today

Most of the hard parts exist. Checked against the code on `main`:

| Area                     | Built                                                                                                                                                                                                                                                                                 | Not built                                                                                                                           |
| ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| First factors            | Emailed codes, passkeys (with autofill), opt-in passwords (NIST 800-63B rules, breach check), 20 providers plus any OpenID Connect issuer, Solana wallets                                                                                                                             | Phone numbers, anonymous users, magic links (deliberately codes)                                                                    |
| Second factors           | TOTP, recovery codes, a passkey as the second step after any first factor, step-up, required two-step per role, lockout                                                                                                                                                               | "Default" factor choice; Signals API; automatic passkey upgrades                                                                    |
| After a provider sign-in | A known identity with a second factor gets the second step (`ProviderOutcome::SecondFactor`); so does a wallet sign-in                                                                                                                                                                | Nothing missing: this already beats Better Auth, whose 2FA gates only password-style routes by default                              |
| Linking                  | Never automatic; link, unlink, and merge (moving only the login, or the data too, by each table's strategy)                                                                                                                                                                           | Per-provider trust in vouched-for addresses (all but Microsoft are trusted today); adding and confirming more addresses             |
| Sessions                 | Opaque tokens, cookie on the web, rotating refresh tokens natively, a device list, revoke one, others, or all                                                                                                                                                                         | The device's browser version, kind, IP address, and place; a "new sign-in" email; self-service account deletion; recent activity    |
| UI                       | Headless hooks the same on every platform; `lk generate auth` writes Tailwind screens the app owns (sign-in, security, devices, consent, device code, connected and developer apps)                                                                                                   | Drop-in components that stay up to date, a theming API, a profile page, a user button                                               |
| Native                   | Passkeys and Sign in with Apple through the passkeys plugin (iOS, macOS, Android), providers through the system browser (`ASWebAuthenticationSession`, Auth Tab, loopback)                                                                                                            | Windows and Linux passkeys; associated-domain entitlements in the generated Xcode projects                                          |
| Identity provider        | `leptoskit_idp`: discovery, JWKS, code + PKCE, refresh rotation with reuse detection, pairwise subjects, consent, typed scopes on `#[api]`, PAR, device flow, client credentials, `private_key_jwt`, DPoP, dynamic registration, a developer portal, `lk login` for the app's own CLI | RFC 8414 metadata, RFC 9728 protected resource metadata, RFC 8707 resource indicators, Client ID Metadata Documents, token exchange |
| Enterprise               | Generic OpenID Connect as an app-wide provider                                                                                                                                                                                                                                        | Organizations, SSO connections per customer, SAML, domain verification, SCIM, a setup link for customers' IT admins                 |
| Operators                | `Auth::disable`, `unlock`, `reset_mfa`, `delete_account`; an audit trail                                                                                                                                                                                                              | A Users area in the admin; impersonation; bot checks; disposable-address blocking                                                   |
| LeptosKit Cloud          | The console's own sign-in and account pages over the hooks: GitHub, Google, email codes, passkeys, wallets, devices                                                                                                                                                                   | Two-step verification in the console at all; the richer device list; addresses                                                      |

## How the others do it

From each vendor's documentation, read on 4 December 2026.

- **Clerk** ships drop-in components (`SignIn`, `UserButton`, `UserProfile`, `OrganizationSwitcher`, `OAuthConsent`, and more) styled through an `appearance` prop, CSS variables, and a Tailwind v4 CSS layer ([components](https://clerk.com/docs/nextjs/reference/components/overview), [CSS layer](https://clerk.com/changelog/2025-06-17-css-layer-name)), plus "session tasks" that hold a new session until the person sets up MFA ([options](https://clerk.com/docs/guides/configure/auth-strategies/sign-up-sign-in-options.md)). A passkey became a second factor on 29 October 2026 ([changelog](https://clerk.com/changelog/2026-10-29-passkey-second-factor.md)). The device list carries the browser and version, the device type, the IP address, and the city and country ([session activity](https://clerk.com/docs/js-frontend/reference/types/session-with-activities)). Clerk links accounts **automatically** by verified address ([account linking](https://clerk.com/docs/guides/configure/auth-strategies/social-connections/account-linking)), with no per-provider override. Enterprise SSO is SAML, OIDC, and EASIE, tied to organizations, with self-serve setup inside `OrganizationProfile` since June 2026 and SCIM since April 2026 ([self-serve SSO](https://clerk.com/changelog/2026-06-26-self-serve-sso.md), [directory sync](https://clerk.com/changelog/2026-04-16-directory-sync.md)). Its OAuth server takes Client ID Metadata Documents and opt-in dynamic registration ([how Clerk implements OAuth](https://clerk.com/docs/guides/configure/auth-strategies/oauth/how-clerk-implements-oauth)). "Clerk Protect" bundles bot checks, lockout, device trust, and disposable-address blocking ([changelog](https://clerk.com/changelog/2026-10-23-introducing-clerk-protect.md)).
- **WorkOS** is organization-first: verified domains route people to their company's SSO, add them to it, and skip email verification ([AuthKit SSO](https://workos.com/docs/authkit/sso)); an Admin Portal link lets a customer's IT admin set up SSO, SCIM, domains, and log streams alone ([portal links](https://workos.com/docs/reference/admin-portal/portal-link/generate)); SAML certificates are watched and rotated ([certificates](https://workos.com/docs/sso/signing-certificates)). Its widgets are React-only on Radix ([widgets](https://workos.com/docs/widgets/quick-start)); passkeys work only in the hosted UI and people can't manage them ([passkeys](https://workos.com/docs/authkit/passkeys)); required MFA never applies to SSO users ([MFA](https://workos.com/docs/authkit/mfa)). It treats Microsoft work and school addresses as unverified ([Microsoft](https://workos.com/docs/integrations/microsoft-oauth)). WorkOS Connect makes an app an OAuth provider, with MCP support through CIMD, resource indicators, and protected resource metadata ([MCP](https://workos.com/docs/authkit/mcp)).
- **Better Auth** is the closest open-source peer: plugins for multi-session, a "last used" sign-in badge, anonymous users, organizations, SSO with SAML, an OAuth 2.1 provider, CIMD (with careful fetch hardening), API keys, admin impersonation, and captchas ([plugins](https://better-auth.com/docs/plugins.md), [CIMD](https://better-auth.com/docs/plugins/cimd.md)). Its 2FA gates only the password-style sign-ins by default ([2FA](https://www.better-auth.com/docs/plugins/2fa)), and it trusts a provider's `email_verified` unless you list `trustedProviders` ([accounts](https://www.better-auth.com/docs/concepts/users-accounts)).
- **Supabase** has anonymous sign-ins, `aal`/`amr` claims enforced by row-level security, an OAuth 2.1 server with a helper that publishes protected resource metadata, and auth hooks ([MFA](https://supabase.com/docs/guides/auth/auth-mfa), [OAuth server](https://supabase.com/docs/guides/auth/oauth-server.md), [hooks](https://supabase.com/docs/guides/auth/auth-hooks)).
- **Auth0** adds adaptive MFA from new-device, impossible-travel, and untrusted-IP signals, separate brute-force and per-IP throttles, and a Token Vault that trades the app's token for a provider's ([adaptive MFA](https://auth0.com/docs/secure/multi-factor-authentication/adaptive-mfa), [Token Vault](https://auth0.com/docs/secure/call-apis-on-users-behalf/token-vault.md)).
- **Standards since the plan:** MCP's 2026-07-28 revision prefers Client ID Metadata Documents and deprecates dynamic registration ([client registration](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/client-registration)); the WebAuthn Signals API tells password managers when a passkey is gone or renamed ([Chrome](https://developer.chrome.com/docs/identity/webauthn-signal-api)); the community AAGUID list closes in January 2027 in favour of FIDO's Metadata Service.

## Where leptoskit already goes further

- **No automatic linking.** Clerk and Supabase link by address; leptoskit links only with proof of both sides, and can merge the data too.
- **Passkeys everywhere, managed everywhere**, including as the second step and on native apps, where WorkOS has neither.
- **The second step applies to every first factor**, provider and wallet sign-ins included.
- **An identity provider with PAR, DPoP, the device flow, pairwise subjects, and typed scopes** on the app's own functions, which none of the hosted vendors expose to the app this way.
- **It's the app's own database and policies**, with no per-user pricing.

## The gaps, and what to build

### 1. Drop-in components that Tailwind can restyle completely

A new crate, `leptoskit_auth_ui` (facade feature `auth-ui`), holds the screens as components: `SignIn`, `SecondStep`, `UserButton` (avatar and menu), `Account` (Profile, Security, Connected apps, and the app's own pages), `Consent`, `DeviceCode`, `ConnectedApps`, `DeveloperApps`. They are built from leptoskit's components, so one component renders on the web and natively on iOS, Android, macOS, Windows, Linux, and in the terminal. Clerk needs a separate SDK per platform for that.

Theming is an `Appearance` value:

- **Variables:** colours, radius, and font as CSS custom properties. The web resolves them in the stylesheet; native hosts resolve them through `Theme`.
- **Elements:** extra Tailwind classes per element. The keys are an enum (`Element::PrimaryButton`, `Element::Card`, …), so a typo is a compile error rather than a silent no-op, as Clerk's string keys are.
- **Unstyled:** `Appearance::unstyled()` drops every default class, so the app's classes are the whole look.
- **Layout and text:** a logo, where provider buttons go, and every string through `leptoskit_l10n`.

leptoskit's Tailwind compiler parses classes at run time on every platform. A class passed at run time therefore works without a build step scanning for it, which Clerk's Tailwind integration needs.

`lk generate auth` mounts these components by default. `lk generate auth --eject` copies their source into the app, for full control, as today's generated screens do. Decision A8 in the plan ("hooks plus generated pages") becomes "hooks, drop-in components, and eject".

### 2. The account page, field for field with Clerk's

- **Passkeys named after their provider**: done in [#1194](https://github.com/leptoskit/leptoskit/pull/1194). A later step reads FIDO MDS `friendlyNames` when the community list closes.
- **Devices:** the session keeps the user agent, IP address, and an optional place. `Device` gains the browser and its version, the operating system, the device kind (including Electron and leptoskit's own native apps), the IP address, and a place. The place comes from a `Locate` trait: one implementation reads the edge's headers (Cloudflare's `CF-IPCity`/`CF-IPCountry`, and the same headers from other edges) when the app trusts its proxy; a GeoIP database is the app's to add. "This device" is already `Device.current`.
- **Addresses:** add, confirm by emailed code, make primary, remove, and confirm a provider's unvouched address in one step.
- **Profile:** name and picture are the app's `User` columns. The drop-in profile section reads and writes them through a small `AccountProfile` trait that the app implements next to `OnSignUp`.
- **Delete account:** a route over `Auth::delete_account`, behind step-up.
- **Recent activity:** `GET /auth/activity`, recent audit events for the signed-in person (the plan left this for later).
- **New-device email:** a notice when a sign-in comes from a device and network the account hasn't used.
- **"Last used" on the sign-in screen:** remembered on the device, never sent to the server.

### 3. Which providers vouch for an address

Today every provider's `email_verified` is believed except Microsoft's. Google's own guidance is the right bar. Google is **authoritative** for an `@gmail.com` address, or a Workspace address (`email_verified` with `hd` set). For any other address, `email_verified` only means Google checked it once, when the account was made, and "ownership of the third party email account may have since changed" ([Google](https://developers.google.com/identity/gsi/web/guides/verify-google-id-token)).

`[auth.providers.<id>] email_trust` becomes one of:

- `"authoritative"`: only addresses the provider itself hosts;
- `"verified"`: whatever the provider marks verified;
- `"never"`.

The defaults:

| Provider                                                                | Default                                                                        | Why                                                                                                   |
| ----------------------------------------------------------------------- | ------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------- |
| Google                                                                  | `authoritative`: `@gmail.com`/`@googlemail.com`, or `email_verified` with `hd` | Google's guidance above                                                                               |
| Apple                                                                   | `authoritative`: Apple's private relay, `@icloud.com`, `@me.com`, `@mac.com`   | Apple hosts those mailboxes; other addresses were checked once, like Google's                         |
| Microsoft                                                               | `never`                                                                        | nOAuth: Entra addresses are set by tenant admins; WorkOS treats them as unverified, Clerk adds checks |
| Generic OpenID Connect, Slack, GitLab self-managed                      | `never`                                                                        | An administrator can set the address                                                                  |
| GitHub, GitLab.com, Discord, LinkedIn, Twitch, Dropbox, Zoom, Bitbucket | `never`                                                                        | They confirmed the address once; they don't host it                                                   |
| Yahoo                                                                   | `never`                                                                        | It hosts its own addresses, but across many country domains not yet mapped                            |
| Facebook, X, Spotify, Reddit, Amazon, Notion, TikTok                    | `never` (as today)                                                             | No verification flag                                                                                  |

An app that wants GitHub's flag believed sets `email_trust = "verified"`. When a provider gives an address it doesn't vouch for, the sign-in offers to confirm it with an emailed code. That keeps today's one-tap feel for GitHub sign-ups without trusting GitHub with someone's inbox. Since accounts are never linked automatically, the risk being closed is pre-account takeover: someone claiming an address before its owner signs up.

### 4. Second factors, finished

These exist: TOTP, a passkey as the second step, recovery codes, step-up, and the second step after provider and wallet sign-ins. To add:

- the person's default factor;
- the WebAuthn Signals API on passkey removal, rename, and sign-in, so password managers drop deleted passkeys;
- automatic passkey upgrades (conditional create) after an emailed-code or password sign-in;
- device trust for passwords: a correct password from a new device, on an account without a second factor, asks for an emailed code too, as Clerk does.

SMS stays out: NIST 800-63B rev. 4 restricts it, and the authenticator app, passkeys, and recovery codes cover it.

### 5. Enterprise: organizations, SSO, SCIM

This needs a decision (below), because SSO connections, verified domains, SCIM, and an IT admin's setup link all belong to an organization. The proposed shape, in `leptoskit_auth` behind an `organizations` feature:

- **Organizations:** members with roles (typed like scopes), invitations, verified domains (DNS TXT, or an emailed code to an address at the domain), and policies per organization (sign-in methods, required second step, session length).
- **SSO connections** per organization:
  - OpenID Connect first, reusing the provider core;
  - SAML 2.0 next, written in Rust over a strict subset: signed responses or assertions only, exclusive canonicalisation, the signed element found by ID and only its content used, no DTDs, and a corpus of real IdP responses plus fuzzing;
  - routing by the address's verified domain;
  - just-in-time membership;
  - the second step still asked for unless the connection says the IdP's `amr` covers it. WorkOS can't apply MFA to SSO users at all.
- **SCIM 2.0** server endpoints per connection; deprovisioning disables the account and ends its sessions.
- **Setup links:** an organization owner sends a time-limited link to their IT admin, who sets up the connection, tests it, and verifies the domain, as WorkOS's Admin Portal does. Clerk and WorkOS charge for this.

LeptosKit Cloud's own organizations, members, and invitations move onto the same tables once they exist.

### 6. "Sign in with MyApp", seamless

`leptoskit_idp` is strong; it needs to be easy, and ready for MCP:

- **Metadata:** `/.well-known/oauth-authorization-server` (RFC 8414) beside OpenID discovery.
- **Resource servers:** a resource-server layer that serves `/.well-known/oauth-protected-resource` (RFC 9728) and answers `WWW-Authenticate` with `resource_metadata`. With it, an MCP server written in leptoskit is protected in one line.
- **Audience:** `resource` (RFC 8707) at authorize and token, so the access token's `aud` is the server it's for.
- **Client ID Metadata Documents**, with Better Auth's hardening: resolve once and pin the address, refuse private addresses, follow no redirects, cap the size, cache, start new clients with no scopes, and show the client's host on consent. Dynamic registration stays opt-in.
- **`kind = "leptoskit"`:** for another leptoskit app, the provider is just `issuer = "https://myapp.com"`, with its scopes read from discovery.
- **One command:** `lk auth idp enable` turns on `[auth.idp]` and mounts the consent page (now a drop-in component).
- **Later:** token exchange (RFC 8693), back-channel logout, and a token vault over `provider_tokens`.

### 7. Abuse protection and operators

- A `HumanCheck` trait for sign-up and code sending, with Cloudflare Turnstile built in.
- A bundled disposable-domain list (off by default), and allowlist/blocklist presets over the existing `SignInGate`.
- In the admin, a Users area: search, a person's methods, devices, and activity; disable with a reason and an expiry, unlock, reset two-step, delete; and impersonation that expires after an hour, can't target operators, and is marked on every event.

How the Users area is built. The admin is its own app, signed in through the main site's `leptoskit_idp`, with no reach into the main site's database; the auth tables live in the main site. So:

1. **Operators in `leptoskit_auth`.** `[auth] operator_roles` (default `["admin"]`, read through the app's `Roles` hook; without one there are no operators) says who may act on other people's accounts. `/auth/operator/*` serves them: search accounts by address or ID, an account's overview (addresses, providers, passkeys, authenticator and recovery codes left, wallets, devices with places, recent activity, disabled and locked state), and the actions (disable with a reason and an optional end, enable, unlock, reset two-step, delete). Each action needs the operator's own second step within the last five minutes, records the operator as the event's actor, and refuses a target who is an operator too. A request through an access token, as the admin sends, needs the token's `operate` scope.
2. **The `operate` scope in `leptoskit_idp`.** Like `roles`: only first-party apps may ask for it, and it's offered only when `operator_roles` is set. The admin asks for it and calls `/auth/operator/*` with the operator's own token (`provider_tokens`), so the main site checks the person, not a shared secret.
3. **Impersonation.** `POST /auth/operator/accounts/{id}/impersonate` returns a one-time link to the main site, good for a minute; following it starts a session as the target that ends after an hour, carries `impersonator_id`, shows a banner through `PublicSession::impersonated_by`, and records the operator on every event it causes. It can't target an operator, never satisfies step-up (so it can't change factors, addresses, or delete the account), and ending it signs out.
4. **The admin's Users area** in `leptoskit_admin`: the list with search, a person's page, the actions behind the admin's own fresh sign-in and a confirm, and a Workings drawer that shows the `/auth/operator` call and the `Auth` method behind each.

Tables: `accounts.disabled_reason`, `accounts.disabled_until`, `sessions.impersonator_id`, and `events.actor_id`, in one migration.

### 8. LeptosKit Cloud

The console replaces its own account screens with `Account`, which gives it two-step verification, recovery codes, the richer device list, and addresses. Its organizations move to §5's tables when they land.

## Order of work

Each step is one small pull request, merged on its own:

1. ~~Passkeys named after their provider~~ ([#1194](https://github.com/leptoskit/leptoskit/pull/1194)).
2. ~~This brief~~ (with #1194).
3. ~~Addresses: add, confirm, make primary, remove; confirm a provider's unvouched address~~ (`src/emails.rs`).
4. ~~`email_trust` per provider, with the defaults above~~ (`EmailTrust`; Microsoft's `verified` reads `xms_edov`; `IdentityInfo::email_confirmed` offers the confirm-by-code step).
5. Devices: ~~browser and version, kind, IP address, place (`Locate`)~~ (`Device` gains them; `[auth] location_headers` reads Cloudflare's, Vercel's or CloudFront's headers; Cloud's control plane gets its own setting with the console's device list in step 8), ~~and a new-device email~~ (a `__Host-device` cookie names a browser; a new device on a new /24, /48 or city emails the account; `new_sign_in_email` turns it off).
6. ~~Delete account, and recent activity~~ (`Auth::delete_own_account` behind step-up, with an `OnDeleteAccount` hook that can refuse and `account_deletion` to turn it off; `Auth::activity` pages the audit trail, which now keeps the place; Cloud keeps deletion off until step 8 deals with organisations and billing).
7. `leptoskit_auth_ui`: ~~`Appearance`~~ (shadcn-style colour `Role`s as `--lk-auth-*` properties with fallbacks, an `Element` enum, app classes that replace the defaults setting the same properties under the same or broader variants, `unstyled()` keeping structure only, and `Layout`), then `Account` (~~Profile's email addresses, Security's devices, activity and delete, the "Confirm it's you" dialog, `Messages`, app pages~~; ~~then passkeys, the authenticator app, backup codes and password~~; ~~then connected accounts, merging, wallets and the app's profile details~~), then `SignIn` and `SecondStep` (~~email code, providers with placement and style, passkey, wallets, second step, rate-limit countdown, came-back outcomes~~; ~~then password sign-in and reset, and provider marks~~; ~~then "last used" on the device~~), ~~then `UserButton`~~, each its own pull request; ~~then `lk generate auth` mounting them, with `--eject`~~, ~~and `--idp` mounting them too~~ (`Consent`, `DeviceCode`, `SignIn::return_to`, connected apps on Account's Security page, and `Account::developer_apps`).
8. ~~Cloud's console on `Account`~~ (`/account` is the drop-in panel in the console's look, with the username as its profile details; connecting a provider now comes back to the page it started on), ~~Cloud's device places~~ (`LEPTOSKIT_CLOUD_LOCATION_HEADERS`: `cloudflare`, `vercel`, `cloudfront`, or two headers' names), ~~account deletion~~ (Cloud's `Leaving` hook deletes the person's own organisations, leaves others', and otherwise refuses naming everything to do first; `Account::on_deleted`).
9. The identity provider: ~~RFC 8414, RFC 8707~~ (`/.well-known/oauth-authorization-server` serves the discovery document, which lists `protected_resources`; `resources` registers other servers; a `resource` at authorize, PAR, the device flow or the token endpoint sets the access token's `aud`, and the grant keeps it; `verify_access_token_for`), ~~RFC 9728 with the resource-server layer~~ (`/.well-known/oauth-protected-resource{path}` describes the audience and each resource on the issuer's origin; a resource with a path on this site is guarded by `IdpLayer`, which answers a missing or wrong token with `WWW-Authenticate: Bearer resource_metadata=…` and lets the token's holder through as its person; API refusals name the audience's metadata too), ~~CIMD~~ (`client_documents`: a URL `client_id` is fetched through a public-addresses-only fetcher with no redirects, no proxy, 5 KB and five seconds, kept as a client row with `document_refresh_at`, refreshed per `Cache-Control` within five minutes to a day; public or `private_key_jwt` with `jwks`/`jwks_uri`, never `client_credentials`, always consent with `app.site` and `returns_to_device`; logos and a block list are left for later), ~~`kind = "leptoskit"`~~ (`Provider::leptoskit`: the issuer alone; this app serves its own document at `/auth/client/{id}` and sends that URL as its client ID, so the other app needs only `client_documents`; `lk auth provider add <id> --app <url>`; scopes are this app's own, `openid email profile` by default, rather than read from discovery), ~~and `lk auth idp enable`~~ (the same as `lk generate auth --idp`, which now mounts the drop-in screens: `/consent`, `/device`, and a `/sign-in` with `?return_to=`; a provider sign-in comes back to the sign-in page to finish a second step, and is still asked for the request's `max_age`).
10. Second factors: ~~default factor~~ (`Auth::set_default_factor`, `MfaStatus::default_factor`; a passkey comes first until the person chooses the app; the screens start with the default, with "Use another method" for the rest), ~~Signals API~~ (`GET /auth/passkeys/signals`, `PasskeySignals`, `AuthError::UnknownPasskey`; the browser client signals after each sign-in, passkey change, and primary-address change, and on `unknown_passkey`; passkeys a merge brought now sign in on their own; native apps' signals, through iOS 26's `ASCredentialUpdater` and Android 15's `signalCredentialState`, wait on the passkeys plugin), ~~automatic passkey upgrades~~ (`POST /auth/passkey/upgrade/options` and `/auth/passkey/upgrade`, `[auth] automatic_passkeys`, `Passkey::automatic`; the browser client asks with conditional create after a password sign-in and its second step, since browsers only save one after a password their manager filled, not after an emailed code; a saved one turns on no second step until the person chooses one, because nobody confirmed it; webauthn-rs refuses registrations without user presence, so the server sets those flags on `none`-attestation responses, which nothing signs; iOS 18's `ASAuthorizationPlatformPublicKeyCredentialProvider` conditional registration and Android's conditional create wait on the passkeys plugin), ~~device trust for passwords~~ (a right password on a device the account hasn't signed in from, with no second step, sends an ordinary email sign-in code through `EmailRenderer::new_device_code` and answers `AuthError::NewDevice`, `new_device`; `verify_email_code` with it finishes; `[auth.passwords] confirm_new_devices`, on by default; browsers are known by the `__Host-device` cookie, native apps by a key the server issues in `Tokens::device_key`, kept in the secure store past sign-out and sent as the `leptoskit-device` header; accounts with a second step get that instead; Cloud has no passwords, so it needs nothing).
11. Abuse protection: ~~bot checks~~ (`HumanCheck` and `AuthBuilder::human_check`, with `Turnstile` built in behind the `turnstile` feature and `[auth.human_check]`; emailed codes and password sign-ins ask before rate limits count them; `AuthError::NotHuman`, `human_check`; `GET /auth/human-check` serves the challenge, and the browser client runs the widget in `interaction-only` mode over the page and sends the token as `leptoskit-human`, then runs it first for later requests; a token must be `success`, for its action, on the origin's host; `siteverify` unreachable refuses; native apps send `leptoskit-client: native`, let through only with `native_apps = true`, since they can't run the widget yet; App Attest and Play Integrity would prove a native app later), ~~disposable-address blocking and allow/block lists~~ (`AddressRules` and `AuthBuilder::addresses`, `[auth.addresses]`: `allow`, `block`, each a domain, `*.` domain, or address; `block_disposable` with the bundled CC0 disposable-email-domains list, matching parent domains; `block_subaddresses`; checked on sending a code, an emailed sign-up, adding an address, and a provider's sign-up, which needs a vouched-for address when there's an allow list; `AuthError::AddressNotAllowed`, `address_not_allowed`), ~~operators and impersonation~~ (`Auth::operator` gives an `Operator` to anyone with one of `[auth] operator_roles`, `["admin"]` by default, read through the `Roles` hook: `search`, `overview`, `activity`, and, after a step-up or sign-in within `OPERATOR_WINDOW` (five minutes), `disable` with a reason and an optional end, `enable`, `unlock`, `reset_two_step`, `delete`, `impersonate`; never an operator's account; `RequestInfo::actor` becomes `events.actor_id`, and owners see `Activity::by_operator` without the operator's device; `/auth/operator/*` routes, which a delegated token reaches only with the `operate` scope and a sign-in under five minutes old; an impersonation link works once, for a minute, in the operator's own signed-in browser, and starts an hour-long session with `impersonator_id` that never counts as fresh or stepped up, `SessionResponse::impersonated`; one migration, demo format 16), ~~the `operate` scope in `leptoskit_idp`~~ (only a first-party app may ask, it's offered while someone can be an operator, and no app gets it acting as itself; the idp layer lets a token through to `/auth/operator/*` only with it; `offline_access` is accepted and grants nothing more, since every app gets a refresh token), ~~and the admin's Users area~~ (`MainSite::operate` and `lk admin serve --operate` ask for the scope and keep the token with `store_tokens`; the list, a person's page, and the actions behind the admin's fresh sign-in and the confirm sheet, with Workings drawers; operators' accounts offer nothing).
12. ~~Organizations~~ (the `organizations` feature, `[auth.organizations]` and `OrganizationOptions`: `auth.organizations`, `auth.memberships` and `auth.invitations`, which exist whether or not the feature is on, as the wallets table does, so feature unification can't change an app's schema; built-in `owner`, `admin` and `member` roles with `organization:update`, `members:manage` and `members:read`, and the app's own roles and `area:action` permissions, as Clerk's `org:<feature>:<permission>` are; the last owner stays, as Better Auth's does; invitations are emailed links that work once, for seven days, only for someone signed in with the invited address, replacing the address's older one, at 50 an hour per organization; each session works in one organization, `sessions.organization_id`, reported by `GET /auth/session`, switched by `POST /auth/session/organization`, and kept for the next sign-in; deleting an account deletes the organizations it was alone in and refuses while it's the only owner of one with others; merges move memberships; one migration, demo format 17), ~~the drop-in organization screens~~ (the client's organization queries and mutations, with `PATCH` and `DELETE` on every transport and the reads in process while the server renders; `OrganizationSwitcher`, whose "Manage organization" opens `OrganizationProfile` in a dialog as Clerk's does; `OrganizationProfile` with General and Members pages, a role menu fed by `GET /auth/organizations/roles`, and deleting behind "Confirm it's you"; `JoinOrganization` at `/join`, with the sign-in screen first for someone signed out; `lk generate auth` mounting the switcher, `/organization` and `/join` for `[auth.organizations]`), then verified domains, OpenID Connect SSO, SAML, SCIM, and setup links (decided below).

## Decisions for the owner

1. **Organizations in `leptoskit_auth`.** Decided 4 December 2026: yes, behind a feature, with SSO, domains, and SCIM built on them and LeptosKit Cloud moving onto them. The alternative was SSO connections set app-wide with no organizations, which can't route each company to its own IdP or give its admin a setup link.
2. **Auth hosted by LeptosKit Cloud.** Should Cloud also manage sign-in for apps deployed on it (a Users page per environment, SSO connections, setup links), as Clerk's and WorkOS's dashboards do? Recommended: later, once §5 and §7 exist, since it would be the admin's Users area over the same APIs. Not decided yet.

Merging: each PR in this stream is squash-merged as soon as it's ready, without waiting for its CI; main's CI is watched instead.

## Risks

- **SAML is where auth libraries get broken** (signature wrapping, comment truncation, canonicalisation bugs). It ships only after the corpus, fuzzing, and an external review, which the plan already asks for before a stable release.
- **Changing the email trust defaults changes behaviour** for apps that relied on GitHub's or Discord's flag. The changeset says so, and the confirm-by-code step (step 3) lands first, so sign-ups still end with a confirmed address.
- **Session columns** (user agent, IP address, place) are new columns in the `auth` pack, so apps generate a migration, LeptosKit Cloud's included. The IP address is `private`, and the place is coarse (a city at most).
