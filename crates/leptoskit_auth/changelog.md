# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Ask a provider for a fresh sign-in with max_age

_Owner:_ Ifiok Jr. · _Introduced in:_ [63d5b48](https://github.com/leptoskit/leptoskit/commit/63d5b48962127806cc2c569b9d025c3abd4e9181)

`ProviderOptions` says what a provider sign-in asks for besides who the person is. `ProviderOptions::fresh(max_age)` sends OpenID Connect's `prompt=login` and `max_age`, and the callback then requires the ID token's `auth_time`, no older than `max_age` plus a minute of clock skew, as OpenID Connect Core §3.1.2.1 and §3.1.3.7 say. A token without one, with an older one, or with one in the future fails the sign-in with the `provider` error code. The `max_age` is kept with the flow on the server, beside the nonce and PKCE verifier, so a browser that strips it from the authorization address loosens nothing.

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

`authenticated_within` says when a session started, or, through a provider that says so, when its owner last authenticated there. A session started by an email code, or by a provider that doesn't send `auth_time`, is dated by when it started here, so it doesn't prove its owner signed in again; the guide says so, and how to ask for a second factor too.

- **Make `Keys::seal` and `Keys::open` public.** Another crate can now seal bytes under a set of rotating keys, bound to the context parts it names, the way sessions and codes already are. `Keys::shares_key_with` says whether two sets hold the same key under any name, so a server can refuse to use one key for two jobs. _Owner:_ Ifiok Jr. · _Introduced in:_ [25cddbe](https://github.com/leptoskit/leptoskit/commit/25cddbed387b5b2483808d0171a5b063884ba739) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Ask a provider to sign in again

_Owner:_ Ifiok Jr. · _Introduced in:_ [f25ea8c](https://github.com/leptoskit/leptoskit/commit/f25ea8c94f5875355ce081afae5ac92a652cee48) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`StartProvider` has a `prompt` field. `Some(Prompt::Login)` asks the provider to sign the person in again even when someone is already signed in there, which is how a person switches to another account. `Some(Prompt::SelectAccount)` shows the provider's account picker. The value reaches the provider's authorization page as OpenID Connect's `prompt` parameter, and a provider that doesn't know the parameter ignores it.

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

Enable `auth` on `leptoskit`, plus `auth-passkeys`, `auth-providers`, `auth-passwords`, `auth-solana`, `auth-smtp`, or `auth-webhook` in the server's crate for the parts that need them. The headless client works on the web and in the generated iOS, Android, and macOS apps, where it uses the passkeys, web-auth, secure-store, and HTTP plugins. `leptoskit_idp` turns the same accounts into an OIDC provider.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
