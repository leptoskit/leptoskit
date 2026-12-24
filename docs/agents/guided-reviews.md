# Guided reviews

How `leptoskit review` works, what is built, and what comes next. The page for app authors is [`45-guided-reviews.md`](../src/guide/45-guided-reviews.md).

## What it is for

An agent can finish ten changes while its person looks at one diff. Screenshots and videos show what somebody chose to record, and they are out of date after the next commit. A guided review puts the person in the running app, before and after the change, at any moment while the work goes on. Whoever made the change leads the way. The person taps what they don't like, and the agent gets that element.

Three rules follow from that:

1. **Both versions are running apps.** Nothing in a review is a recording, except media a tour adds for what can't run there.
2. **It is one shared place.** The computer, the phone, and the agent see the same stop, the same version, and the same notes, and any of them can move the others.
3. **What is different comes from the apps.** The tour is what somebody says changed. The list beside it is what did.

## The parts

| Part                                 | Where                                    | What it does                                                                                                                                    |
| ------------------------------------ | ---------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| The model                            | `crates/leptoskit_review`                | The tour (`Review`, `Stop`), the room (`Room`, an append-only list of entries), what goes over the wire (`live`), and `compare`. No I/O.        |
| The command, the server, the watcher | `crates/leptoskit_cli/src/review`        | Checks both versions out, runs them, serves the page, proxies the apps, and works out what is going on.                                         |
| The page                             | `devtools/src/review`                    | A route of the DevTools app, `/review`, so it ships and is fetched with DevTools. A leptoskit app, tested on the host with `leptoskit_testing`. |
| The reporter in the app              | `crates/leptoskit_devtools`              | What DevTools already has, plus `Annotate`: labelled outlines over the app.                                                                     |
| The tools for agents                 | `crates/leptoskit_cli/src/mcp/review.rs` | `review_status`, `review_wait`, `review_act`, and `review_plan`, over the same local API as the `leptoskit review` subcommands.                 |

### Two versions

`checkout.rs` makes the version before from the merge base, as a git worktree in `.leptoskit/review/before`, and keeps it between reviews so its build stays warm. The version after is the working directory, edits included, or a second worktree for `--pr`. `app.rs` runs `leptoskit dev --platform web` in each, with `--progress`, which prints one JSON line for each build event. The version with the change builds first.

### One origin per version

An app owns its whole origin: absolute paths, cookies, storage, and service workers. So each version is proxied at a port of its own (`side.rs`), and the page is at a third. Cookies ignore ports, so the proxy renames the app's cookies per version. Otherwise signing in to one version would sign the other out. It also drops the headers that forbid framing, for the review's page only.

### Who is allowed in

The link carries a token, which the first request turns into an `HttpOnly` cookie. The page, the stream, both versions, and media refuse a request without it. The agent's API takes a different key, from `.leptoskit/review.json`, readable by its owner. Requests with another `Host` or a cross-site origin are refused, as in the DevTools hub. `--expose` binds the network's address, and nothing else changes.

### Where everyone is

`follow.rs` is one task that owns the live state. It hears each version's DevTools sessions, waits until they settle, and works everything out again: which copies are open, on which screen, what is different, and what to outline. When a person opens a screen in one version it sends the other there, and it ignores the echo of its own commands.

### What is different

`compare` aligns the two element trees level by level, using what elements say about themselves (key, kind, component, text, classes), and describes each pair in words. Moved-but-equal elements are not differences, and neither are the renderer's generated classes. A changed heading counts as changed, not as one removed and one added, when enough of it is alike.

### The room

Every message is an entry with a number, kept in `.leptoskit/review/rooms/<branch or pull request>-<base>.jsonl`, so a review survives restarts of the command, the page, and the agent. Builds are entries too: a note says which build it was made on, and the page can tell when an answer is in the app it shows.

## What comes next

- **Native apps on a phone.** `leptoskit dev` already swaps a native app's interface from a guest it serves. A review needs that for two versions: one address whose guest follows the version the room shows, one fixed address for each version, and a small bar in the development app with the step and the Before and After switch. The review stays inside development builds: App Store guideline [2.5.2](https://developer.apple.com/app-store/review/guidelines/) doesn't let a store app load code that changes what it does, and Expo moved its [pull request previews](https://expo.dev/blog/feature-previews-from-pull-requests) to development builds too.
- **Hosted reviews.** The same room and page on LeptosKit Cloud, over preview deployments of both commits, with the link and the code in a comment on the pull request.
- **Desktop windows.** The comparison and the outlines work on any session; the command only starts web versions today.
