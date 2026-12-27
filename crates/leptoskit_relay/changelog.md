# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_relay` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Give a review a link that opens anywhere

_Owner:_ Ifiok Jr. · _Introduced in:_ [38c4a64](https://github.com/leptoskit/leptoskit/commit/38c4a64cde61cd108f33026c6cf939da047dab08)

`lk review --share` gives a guided review a public address, also when it runs on a computer nobody can reach, such as an agent's container. The page, the version before, and the version after each get a name at a relay. The link stays the same the next time you review that branch or pull request.

```sh
export LEPTOSKIT_RELAY=https://reviews.example.com LEPTOSKIT_RELAY_TOKEN=…
lk review --share
```

`lk review relay https://reviews.example.com` runs a relay on a server of yours, behind anything that ends TLS for the domain and the names right under it.

The new `leptoskit_relay` crate has both sides. The computer calls the relay, and one WebSocket carries every request back to it, with streaming bodies and WebSockets.

In the review, tapping an element now puts the cursor in the comment. Before, what you typed still went to the app.
