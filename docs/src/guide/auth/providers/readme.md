# Sign in with other sites

Many people would rather "Continue with Google" than wait for an email. This is sign-in through another site's OAuth 2.0 or OpenID Connect. leptoskit has built-in definitions for Google, Apple, Microsoft, GitHub, Facebook, X, Discord, LinkedIn, GitLab, Slack, Twitch, Spotify, Reddit, Amazon, Dropbox, Bitbucket, Notion, Zoom, TikTok, and Yahoo, and signs in with any OpenID Connect provider, such as Okta, Auth0, Keycloak, or your company's Entra tenant, and with [another leptoskit app](leptoskit.md) by its address alone. Each has a [setup page](google.md).

Add one from the command line, which writes its `[auth.providers.<id>]` table and prints its setup steps:

```sh
leptoskit auth provider add google
leptoskit auth provider add company --issuer https://sso.example.com
leptoskit auth provider add myapp --app https://myapp.com
```

```toml
[auth.providers.google]
client_id_env = "GOOGLE_CLIENT_ID"
client_secret_env = "GOOGLE_CLIENT_SECRET"

[auth.providers.company]
name = "Company SSO"
issuer = "https://sso.example.com"
client_id_env = "COMPANY_CLIENT_ID"
client_secret_env = "COMPANY_CLIENT_SECRET"
```

Then turn on the `auth-providers` feature on your server's `leptoskit` dependency. `Auth::from_config` reads each provider's secrets from the variables it names; `AuthBuilder::provider(auth::Provider::google(…))` does the same in code.

## Signing in

```rust
use leptoskit::auth::StartProvider;
use leptoskit::auth::client::provider_outcome;
use leptoskit::auth::client::sign_in_with_provider;
use leptoskit::auth::client::use_providers;

let providers = use_providers();               // [ProviderInfo { id: "google", name: "Google" }, …]
let start = use_mutation(sign_in_with_provider());
start.mutate(StartProvider { provider: "google".into(), redirect_to: Some("/notes".into()), prompt: None });
```

`prompt` asks the provider what to show before it answers. `Some(Prompt::Login)` signs the person in again even when someone is signed in there already, so they can switch accounts. `Some(Prompt::SelectAccount)` shows the provider's account picker. `None` lets the provider decide, which usually means it reuses whoever is signed in there. It is OpenID Connect's `prompt` parameter, and a provider that doesn't know it ignores it.

The page goes to the provider's sign-in page, and comes back to `redirect_to` (a path on your site; anything else is refused) with the outcome in its query, which `provider_outcome()` reads. A native app opens the provider's page in the system browser instead, or Sign in with Apple's own sheet for Apple on an Apple device; the mutation resolves once it's back, and then `provider_outcome()` says the same:

| Outcome            | Meaning                                                                                   |
| ------------------ | ----------------------------------------------------------------------------------------- |
| `SignedIn`         | Signed in, or signed up                                                                   |
| `SecondFactor(..)` | The account has two-step verification; finish with a code or a passkey, as after an email |
| `EmailInUse`       | Another account already has the provider's email address; see below                       |
| `Linked`           | Connected to the signed-in account                                                        |
| `AlreadyLinked`    | It was connected already                                                                  |
| `Merge`            | It belongs to another account here, which can be merged into this one                     |
| `Failed(code)`     | It didn't work: `cancelled`, `sign_in_expired`, `provider`, `locked`, …                   |

Who someone is at a provider is the provider's own ID for them, never their email address: some providers let people set any address, and trusting it is how accounts get taken over. So a provider sign-in never signs in to an account just because the email matches. When it does match, the outcome is `EmailInUse`: the person can sign in to that account with their email and connect the provider from its security screen, or `continue_provider_sign_up()` for a separate account without that address. Only an address the provider vouches for joins the account confirmed, or can match another account.

## Which addresses a provider vouches for

Most providers checked an address once, when the person made their account there, and still say so after the mailbox has changed hands; some let an administrator set any address. Believing them would let someone claim an address before its owner signs up. So each provider has an `email_trust`, which says which of its addresses it vouches for:

| `email_trust`     | Which addresses count                                                                                                             |
| ----------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| `"authoritative"` | Only those it hosts itself and says it checked: Gmail and Google Workspace addresses at Google; iCloud and Hide My Email at Apple |
| `"verified"`      | Any it says it checked: the ID token's `email_verified`, its API's flag, or Microsoft's `xms_edov`                                |
| `"never"`         | None                                                                                                                              |

Google and Apple are `"authoritative"`, as [Google advises](https://developers.google.com/identity/gsi/web/guides/verify-google-id-token), and every other provider is `"never"`. To believe a provider's flag, such as your company's own sign-in or GitHub's, set it in its table, or with `Provider::email_trust(EmailTrust::Verified)` in code:

```toml
[auth.providers.github]
client_id_env = "GITHUB_CLIENT_ID"
client_secret_env = "GITHUB_CLIENT_SECRET"
email_trust = "verified"
```

Only Google and Apple host the addresses they vouch for, so `"authoritative"` on any other provider is a configuration error. Microsoft's ID tokens have no `email_verified`: with `"verified"`, its `xms_edov` claim counts, which says the person's organization verified the address's domain, and which Microsoft sends only when your app registration asks for it as an optional claim.

An address the provider doesn't vouch for is kept on the connected account, and the person adds it by typing a code sent to it, as in [managing addresses](../screens.md#manage-their-email-addresses). `use_identities()` says which addresses are waiting: a connected account whose `email_confirmed` is false has one to offer.

```rust
let waiting = identities.iter().find(|identity| !identity.email_confirmed).and_then(|identity| identity.email.clone());

if let Some(address) = waiting {
    add.mutate(address);                        // "Add it to your account?": emails it a code
}
```

So signing up with GitHub stays one tap, and the address joins the account once the person shows they receive its mail. Addresses already on accounts stay there.

## A fresh sign-in for a dangerous action

Before something hard to undo, such as a message to everyone, an app can ask the provider to sign the person in again and to prove they did so recently. On the server, start the sign-in with `ProviderOptions::fresh`, which sends OpenID Connect's `prompt=login` and `max_age`:

```rust
use std::time::Duration;

use leptoskit::auth::ProviderOptions;

// In an axum handler: a 303 to the provider, with the cookie that binds the flow to this browser.
auth.provider_sign_in_redirect("main", Some("/danger"), ProviderOptions::fresh(Duration::from_mins(5)), &request).await
```

`Auth::start_provider_with` does the same and returns the URL and the binding, for a route that sets the cookie itself. `ProviderOptions::new().max_age(…)` asks for the maximum age without `prompt=login`.

When the provider sends the person back, the ID token must carry `auth_time`, and it must be no older than `max_age`, with a minute's leeway for clocks that disagree. A token without it, with one older, or with one in the future fails the sign-in with `Failed("provider")`, and the person stays signed in as they were. The `max_age` is kept with the flow on your server, beside its nonce, so a browser that removes it from the provider's address doesn't loosen it. Only providers that issue ID tokens can say when someone signed in, so asking another provider, such as GitHub, for a `max_age` is refused with `unsupported` before the sign-in starts.

A session that a fresh sign-in starts is dated by the provider's `auth_time`. Then `me.authenticated_within(window)` answers "did this person sign in within `window`?", and `SignedIn::authenticated_at` says when. To date every session from a provider that way, not only fresh ones, set `Provider::trust_auth_time(true)`. Every sign-in through it then needs an `auth_time`, and a session can start already older than the time since it began here. That's how the [admin](../../32-admin.md#a-fresh-sign-in-for-dangerous-actions) knows how long ago someone last signed in at your site. Without either, a session is dated by when it started here, as before, whatever the provider says. Only a provider that issues ID tokens has an `auth_time` to trust, so `build()` refuses `trust_auth_time(true)` on any other, such as GitHub. When the account has a second factor, the session that the code finishes is dated by the provider's `auth_time` too, not by when the code was typed.

**What `authenticated_within` proves.** It says when the session's owner last signed in, as far as this server knows, which is not always when they last proved who they are. A session is dated by the provider's `auth_time` only after a fresh sign-in, or with a provider set to `trust_auth_time`; every other session is dated by when it started here. So someone at a laptop its owner left open can start a session that counts as fresh without knowing any secret: with a provider the browser is still signed in to, which answers at once and never says when, or with a code sent to an inbox that's open in the next tab. A passkey, a password, or a provider with `trust_auth_time` does prove it. For an action that must not happen without its owner, ask for a second factor too, with `me.require_step_up(window)`, or turn off the ways to sign in that prove nothing for the accounts that matter.

**Signing in for an app that asked for a fresh sign-in.** When your site is a provider itself, with `leptoskit_idp`, and an app asks it for `prompt=login` or a `max_age`, `/oauth/authorize` sends the person to your sign-in page with `return_to` back to `/oauth/authorize`, saying the `max_age` and, when it asks them to sign in again, a `login_after`. A provider sign-in started with that `return_to` as its `redirect_to` passes the request on: the provider is asked for the same `max_age`, and with `login_after` for `prompt=login`, and the sign-in fails unless its ID token's `auth_time` says it happened that recently. The session is dated by that `auth_time`, so a sign-in from days ago at Google can't come back looking like one from now. A provider without ID tokens, such as GitHub, can't say when, so it's refused with `unsupported` for such a sign-in: the person signs in another way. Your sign-in page must pass `return_to` on to `sign_in_with_provider` as `redirect_to` for this, and it only covers sign-ins on their way back to the request: someone at an open laptop can still start an ordinary sign-in from another page and then go back, so the limits above still hold.

## Connecting, disconnecting, and merging

From the security screen, `link_provider()` connects a provider to the signed-in account, after a recent sign-in or step-up. `use_identities()` lists connected accounts, and `unlink_identity()` disconnects one, as long as the account keeps a way to sign in.

If the provider's account already has its own account here, say from signing up with GitHub months ago, the outcome is `Merge`. `use_merge_offer()` describes the other account, with a preview of its data, and `merge_accounts()` merges it after the person confirms, with `confirm: true`:

```rust
use leptoskit::auth::MergeMode;
use leptoskit::auth::client::MergeInput;
use leptoskit::auth::client::merge_accounts;

let merge = use_mutation(merge_accounts());
merge.mutate(MergeInput { mode: Some(MergeMode::BringData), confirm: true, code: Some(code_from_its_authenticator), ..MergeInput::default() });
```

Merging moves the other account's email addresses, connected accounts, passkeys, and wallets here, and either brings its data along, as your tables' `on_account_merge` strategies say, or deletes it. It can't be undone, and needs a recent sign-in or step-up on this account and the other account's second factor when it has one. [Merging accounts](../merging.md) covers both modes, the preview, and your own merge code.

## Call a provider's API

Signing in only needs to know who someone is, so leptoskit forgets a provider's tokens once sign-in is done. When your app also calls the provider's API for the person, such as listing their GitHub repositories, keep the tokens with `store_tokens`:

```toml
[auth.providers.github]
client_id_env = "GITHUB_CLIENT_ID"
client_secret_env = "GITHUB_CLIENT_SECRET"
scopes = ["read:user", "user:email", "repo"]
store_tokens = true
```

Then, on your server, ask for an access token whenever you need one:

```rust
let Some(github) = auth.provider_access_token(me.account, "github").await? else {
	// Not connected, or the grant ended: ask them to connect GitHub again with `link_provider()`.
	return Err(MyError::ConnectGitHub);
};
let repositories = client
	.get("https://api.github.com/user/repos")
	.bearer_auth(&github.access_token)
	.send()
	.await?;
```

- The tokens are encrypted with `AUTH_ENCRYPTION_KEYS` and tied to the connected account they came with, so a copy of the database calls no one's API. Nothing reads them directly, not even their owner; `leptoskit auth rotate-keys` re-encrypts them with the rest.
- An access token about to expire is refreshed first. Where a provider needs asking for a refresh token (Google's `access_type=offline`, the `offline_access` scope for Microsoft and OpenID Connect providers, X's `offline.access`, Dropbox's offline access, Reddit's permanent grant), sign-in asks for it when `store_tokens` is on. When the provider has ended the grant, the tokens are deleted and the answer is `None`.
- Disconnecting the provider, merging its account into another, or `auth.delete_account(account, &request)` deletes the tokens, and revokes them at providers that let apps do that: Google, Apple, X, Discord, LinkedIn, GitLab, Twitch, Reddit, Zoom, TikTok, Yahoo, and any OpenID Connect provider whose discovery document names a `revocation_endpoint`. Apple asks apps to revoke its tokens when someone deletes their account.
- It runs on the server only; the client functions never see the tokens, on any platform.

A provider configured with `userinfo = true` (OpenID Connect issuers only) fetches `/userinfo` with the access token right after the code exchange, checks its `sub` against the ID token's, and makes the merged claims available to your [`SignInGate`](#who-may-sign-in). For an issuer that releases roles or other claims about a person only there — such as your own site, signing an admin app in.

## Who may sign in

Some apps shouldn't take sign-ins except through your main site, and some shouldn't take them from everyone. `[auth] methods` names the ways people may sign in:

```toml
[auth]
methods = [
	"oidc:main",
] # or "email", "password", "passkey", "wallet", or a provider's id
```

Everything not named is off: its routes answer 404, and the sign-in pages read none of it. Leave `methods` out to keep every way on, which is the default.

To refuse people rather than methods — an admin app that only your admins may enter — register `AuthBuilder::gate(AdminGate)`, whose `SignInGate::check(&tx, &attempt)` sees the method, the provider's subject, and the provider's claims (`attempt.roles()` reads the `roles` claim your own site releases through `leptoskit_idp`), on the sign-in's own transaction. A refusal makes no session and no account, and the sign-in page gets the `not_allowed` error code. [An admin app that signs in through yours](../../25-sign-in-with-your-app.md#use-your-sites-sign-in-for-an-admin-app) puts all of this together.

For pages and functions only some roles may use, guard with `auth::require_role("admin")?` in a server function, extract `auth::WithRole<Admin>` in an axum handler, or call `auth.require_role(&me, "admin").await?`. Roles are read on every call through the `Roles` hook, so a role taken away applies at once.

## On every platform

| Platform                 | Third-party sign-in                                                                                                                                    |
| ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Web                      | Everything above                                                                                                                                       |
| iOS and macOS apps       | Everything above, in an `ASWebAuthenticationSession`; Apple through Sign in with Apple's own sheet                                                     |
| Android apps             | Everything above, in Chrome's Auth Tab (Chrome 137 or later as the default browser); with another browser the outcome is `Failed("unsupported")`       |
| Linux apps               | Everything above in the default browser, which comes back to the app on a loopback address                                                             |
| Windows apps             | Everything above in the default browser, for a host that registers `web-auth` itself; the generated runner can't host plugins yet and answers `config` |
| HarmonyOS (experimental) | `sign_in_with_provider()` and `link_provider()` answer `config`; listing and disconnecting work                                                        |

Your providers need no extra setup for apps: the provider sends the browser back to your site's `/auth/callback/…` address, as for the web, and your site sends it on to the app.

## How it's kept safe

- Every flow uses PKCE (`S256`), except with Notion and TikTok, whose web sign-ins don't take it, a random `state`, and, for OpenID Connect, a `nonce`. They're kept on the server, encrypted, for ten minutes, and the browser keeps only a random token in an `HttpOnly` cookie, so a sign-in only finishes in the browser that started it.
- ID tokens must be signed by a key the provider publishes (RS256, PS256, ES256, ES384, or EdDSA; never `none` or a shared secret), for your client, from the right issuer (for Microsoft, the person's own tenant), unexpired, and with the flow's nonce. A flow that asked for a `max_age`, or a provider set to `trust_auth_time`, also needs a recent enough `auth_time`, checked against the `max_age` the server kept, not the one in the browser's address.
- An address joins an account, or makes a sign-up ask about another account, only when the provider vouches for it by its [`email_trust`](#which-addresses-a-provider-vouches-for); by default only Google and Apple do, for the addresses they host.
- Apple posts its answer from its own site, which `SameSite` cookies don't follow, so that post only gets a page that posts it again from your site; it never signs anyone in by itself.
- Provider secrets come from environment variables; Apple's client secret is signed for each request from your `.p8` key, so there's nothing to rotate.
- A native app signs in in the system browser, never a web view inside the app, so the app never sees the person's password at the provider. Your site sends the browser back to the app with the provider's answer, and the app finishes with a token that never left it: an answer intercepted on the way, or a sign-in link someone else started, signs no one in. The app's return address must be one of its own: `<package id>:/auth/native/return`, your site's `/auth/native/return`, or a loopback address on the device.
- Sign in with Apple on the device must return an ID token signed by Apple, for your app's bundle ID, with the nonce your server issued for that sign-in.
