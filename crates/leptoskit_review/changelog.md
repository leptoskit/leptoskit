# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_review` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Guided reviews of a change with `lk review`

_Owner:_ Ifiok Jr. · _Introduced in:_ [9dbb975](https://github.com/leptoskit/leptoskit/commit/9dbb9752b553415a562823fd0bd9be99b5faa358)

`lk review` runs your app before and after a change, side by side, and shows you around. Both versions are the app itself: tap through either one, and the other follows. The page lists what is different on the screen you have open and outlines it in both.

```sh
lk review --open       # this branch, with the edits you haven't committed
lk review --pr 42      # a pull request, without touching your files
lk review --expose     # also on your phone, with a code to scan
```

Press **Comment** and tap an element to say something about it. An agent gets your words with the element, the screen, and the line of code, through `lk review wait` or the new MCP tools `review_status`, `review_wait`, `review_act`, and `review_plan`. When it changes the code, the page in front of you loads the new build.

A tour says what changed and what to try, step by step. It is a small TOML or JSON file, or a code block marked `leptoskit-review` in a pull request's description.

The new `leptoskit_review` crate holds the tour, the conversation, and the comparison of two element trees. Apps report one more DevTools capability, `Annotations`, and draw labelled outlines when they get `Command::Annotate`.

#### Open a review in the LeptosKit app from a link

_Owner:_ Ifiok Jr. · _Introduced in:_ [207a34e](https://github.com/leptoskit/leptoskit/commit/207a34e99008bf6929bca9d40df5e91af0563c1e)

With `lk review --phone`, the review's page has **Open in the app** on a phone. One press goes from the browser to the LeptosKit app, which runs the native app before and after the change. So one code is enough: scan it with the phone's camera, look around in the browser, and go on in the app.

The link is `leptoskit://open?url=<address>`, and any page can have one. The LeptosKit app names the computer it leads to, and waits for a press on **Open**. Build the app again from `examples/dev_client` to have it.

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

### Fixes

- **Know what runs after a review starts again.** A review remembers what was said when you start it again, and it remembered its builds too. So the page, the phone, and the agent took both versions for running while they were still being built. Now they wait for the new builds. _Owner:_ Ifiok Jr. · _Introduced in:_ [44e64ee](https://github.com/leptoskit/leptoskit/commit/44e64ee6126830a493823ec30bed6d5c01f7ebed)
