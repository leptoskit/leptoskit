# Sign-ups, bots, and limits

Three guards stand in front of sign-in: rules about which addresses may make an account, a check that a person is there before a code is emailed or a password is tried, and a limit on every step.

## Which addresses may sign up

By default any address may sign up. `[auth.addresses]` narrows that:

```toml
[auth.addresses]
allow = [
	"example.com",
	"*.example.org",
	"ada@gmail.com",
] # only these, when any are named
block = ["contractors.example.com"] # never these, even when allowed
block_disposable = true # no throwaway domains
block_subaddresses = true # no ada+trial2@example.com
```

Each entry is a domain (`example.com` itself), every domain under one (`*.example.org`), or one address, compared without case. A company's own app sets `allow` to its domain; a free trial that people sign up for again and again sets `block_disposable` and `block_subaddresses`. The throwaway domains are the 10,000-odd of the [disposable-email-domains](https://github.com/disposable-email-domains/disposable-email-domains) list (CC0), bundled with `leptoskit_auth`, and every domain under them. `AuthBuilder::addresses(auth::AddressRules { … })` does the same in code.

An address the rules refuse is refused with `AuthError::AddressNotAllowed` (`address_not_allowed`, saying why in words) wherever it enters: no code is emailed to it, no account is made for it, it can't be added to an account, and a provider's sign-up with it fails. With an allow list, a provider's sign-up needs an address the provider [vouched for](providers/readme.md#which-addresses-a-provider-vouches-for), since an unchecked address proves nothing about its domain. The rules don't reach accounts that already exist: they keep signing in with passkeys, providers, and passwords, though a refused address gets no more codes. Every address gets the same answer whether or not it has an account, so the rules reveal nothing about who has one.

## Bot checks

Bots send emailed codes in bulk, to fill strangers' inboxes or make accounts, and try leaked passwords against every app at once. A bot check asks for proof a person is there before either: before a code is emailed (which signs in, signs up, and resets a password) and before a password is checked. [Cloudflare Turnstile](https://developers.cloudflare.com/turnstile/) is built in. Turn on `leptoskit`'s `auth-turnstile` feature in the server's crate (or `leptoskit_auth`'s `turnstile`), make a widget in the Cloudflare dashboard for your site's host, and add:

```toml
[auth.human_check]
kind = "turnstile"
site_key = "0x4AAAAAAA…" # public: the browser runs the widget with it
secret_env = "TURNSTILE_SECRET_KEY" # the default
native_apps = false # the default; see below
```

`leptoskit generate auth` turns `auth-turnstile` on for your server when the table is there, and `leptoskit auth doctor` checks that the secret is set.

Nothing else changes in the app. A request without proof is refused with `AuthError::NotHuman` (`human_check`), and the browser client then reads the check from `GET /auth/human-check`, runs Turnstile's widget in `interaction-only` mode, and sends the request again with the token in the `leptoskit-human` header. Most people never see the widget; the few Turnstile isn't sure about get its box over the page, as [Clerk's challenges](https://clerk.com/docs/guides/protect/bot-protection) show. After the first refusal the client runs the check before each guarded request, so it isn't refused again. The page's Content Security Policy must allow `https://challenges.cloudflare.com` as a script and frame source.

The server asks [`siteverify`](https://developers.cloudflare.com/turnstile/get-started/server-side-validation/) about each token, with the request's IP address. A token works once, for five minutes, only for the action it was made for (`send_code` or `password_sign_in`), and only on the host of `[auth] origin`. The check runs before rate limits count the request, so a bot's tries don't use up a person's. When Cloudflare can't be reached the request is refused, since letting it through would let every bot through.

Native apps can't run the widget yet. With `native_apps = false`, their emailed codes and passwords answer `human_check`, and they sign in with passkeys and providers; that suits an app that's only on the web. `native_apps = true` lets requests that say they come from a native app (the `leptoskit-client: native` header the native client sends) through without a token. Any client can say that, so it lets bots that do through too, as Clerk's native apps are let through; rate limits still apply.

For another check, such as hCaptcha or one that only asks unfamiliar networks, implement `auth::HumanCheck` and pass it to `AuthBuilder::human_check`. Its `check` sees the action, the proof, and the request; `challenge` is what `GET /auth/human-check` serves.

## Limits

Every step is rate limited, by address and by IP address:

| Step                                            | Default limit                                        |
| ----------------------------------------------- | ---------------------------------------------------- |
| Sending code                                    | 5 per address per 15 minutes; 20 per IP per hour     |
| Checking one                                    | 30 per IP per 15 minutes, and 5 guesses per code     |
| Authenticator or recovery code                  | 10 per account per 15 minutes, and 5 per second step |
| Starting a passkey, provider, or wallet request | 120 per IP per 15 minutes                            |
| Signing in with a wallet                        | 30 per IP per 15 minutes                             |
| Wrong second factors                            | 20 per account per day, then locked for an hour      |
| Passwords tried for one address                 | 10 per 15 minutes                                    |
| Wrong passwords for one address                 | 20 per day, then password sign-in pauses for an hour |
| Invitations from one organization               | 50 per hour                                          |

A [bot check](#bot-checks) can refuse emailed codes and password sign-ins before they count. Change the limits with `Limits`. An attempt over the limit fails with `AuthError::RateLimited`, which says how long to wait. An IPv6 caller is counted by their /64 rather than their exact address: one network hands a machine a whole /64, so changing address inside it doesn't reset the count. The counters live in `auth.rate_limits`, and concurrent attempts can't both take the last one. To count somewhere faster, such as Redis, implement `auth::RateLimiter`.
