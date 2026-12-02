# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### prompt=login counts any sign-in since it asked

_Owner:_ Ifiok Jr. · _Introduced in:_ [63d5b48](https://github.com/leptoskit/leptoskit/commit/63d5b48962127806cc2c569b9d025c3abd4e9181)

An authorization request with `prompt=login` sends the person to your sign-in page and back with a five-minute `max_age`, so it doesn't ask forever. That five minutes replaced the app's own `max_age`, so an app that asked for one minute could get back a sign-in up to five minutes old, and a session from two minutes before the request came back satisfied without signing in again. With `max_age=0`, or a second step that took longer than the app's `max_age`, the person was sent round again forever.

The way back now carries `login_after`: the moment the person was asked to sign in again, less a few seconds, sealed with the server's keys and bound to every other parameter of the request. Any sign-in at or after it satisfies the request, however long it took, and one from before never does, whatever the `max_age`. A pushed request keeps it in its row, which lives at least as long. A stale sign-in for a plain `max_age` is asked again the same way. The `max_age` the way back carries is still the app's own when it's shorter than five minutes, and a pushed request's way back repeats it, with `login_after`, for your sign-in page to pass on to the provider it signs in with. `AuthorizeRequest` gains the `login_after` field for it; apps never set it, and `/oauth/par` drops one pushed to it.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_idp: an OIDC provider for your app

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_idp` lets other apps sign in with your app: an OAuth 2.1 and OpenID Connect provider built on the app's own database, sessions, and access policies.

It turns the accounts `leptoskit_auth` already manages into an identity provider, without a second user store. Authorization, consent, and token issuance stay in the app.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
