---
"leptoskit_auth": minor
"leptoskit_config": minor
"leptoskit": minor
"leptoskit_cli": patch
---

# Ask Cloudflare Turnstile before emailing codes or passwords

Apps can now ask for proof a person, not a bot, is there before a sign-in code is emailed (which signs in, signs up, and resets a password) and before a password is checked. Cloudflare Turnstile is built in: turn on `leptoskit`'s `auth-turnstile` feature (`leptoskit_auth`'s `turnstile`) on the server and add `[auth.human_check]` with `kind = "turnstile"`, the widget's `site_key`, and `secret_env` (default `TURNSTILE_SECRET_KEY`). `AuthBuilder::human_check` takes `auth::Turnstile` or any `auth::HumanCheck` of your own.

A request without proof is refused with `AuthError::NotHuman` (`human_check`) before rate limits count it. The browser client then reads `GET /auth/human-check`, runs Turnstile's widget in `interaction-only` mode, showing its box over the page only when Turnstile asks something, and sends the request again with the token in the `leptoskit-human` header; after that it runs the check first. The server accepts a token only from `siteverify`, only for its action (`send_code` or `password_sign_in`), and only on the host of `[auth] origin`, and refuses when Cloudflare can't be reached.

Native apps can't run the widget yet: their requests carry `leptoskit-client: native`, and `native_apps = true` lets them through without a token, which any client can claim. `leptoskit generate auth` turns `auth-turnstile` on for the server when `[auth.human_check]` is set, and `leptoskit auth doctor` checks the secret and warns about native apps.
