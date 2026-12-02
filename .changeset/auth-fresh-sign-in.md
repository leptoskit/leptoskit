---
"leptoskit_auth": minor
---

# Ask a provider for a fresh sign-in with max_age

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
