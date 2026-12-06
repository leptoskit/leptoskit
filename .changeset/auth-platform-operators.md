---
"leptoskit_auth": minor
"leptoskit": minor
"leptoskit_cloud": patch
"leptoskit_admin": patch
---

# The platform hosting an app can act on its accounts

With `leptoskit_auth`'s new `platform` feature (`auth-platform` in `leptoskit`), an app trusts the platform hosting it, such as LeptosKit Cloud, to act on its accounts as its operators do: `AuthBuilder::platform(Platform { issuer, audience, name })`, or `LEPTOSKIT_PLATFORM_ISSUER` and `LEPTOSKIT_PLATFORM_AUDIENCE` for `Auth::from_config`. The platform calls the `/auth/operator` routes with a token in the `leptoskit-platform` header (`PLATFORM_HEADER`): a JWS of type `lk-platform+jwt`, signed with a key its OpenID discovery document publishes, whose `PlatformClaims` name this deployment, one `PlatformOperation`, and the person acting, and which works once and lives five minutes at most. A refused token answers `401` with `platform_token` (`AuthError::PlatformToken`).

Changes keep an operator's rules: a sign-in at the platform in the last five minutes, never an operator's account, and the app's own hooks. Events gain `actor_name`, such as "LeptosKit Cloud: Ana Lima", which operators see on `Activity`; owners see only `by_operator`. Sessions gain a private `impersonator_name`. The platform's impersonation link needs no session and keeps its reason as the event's detail, so `Auth::impersonate_with` takes `Option<&SignedIn>`, and `Operator::account` is an `Option`. Cloud and Huddle gain a migration for each database, and the admin shows who acted for the platform in an account's activity.
