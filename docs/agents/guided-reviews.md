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

### A public address

`--share` gives a review an address that opens anywhere. `crates/leptoskit_relay` has both sides. The computer calls the relay with one WebSocket, which carries an HTTP/2 connection the other way around: the relay is its client. Every request is a stream, so an endless one, such as the page's updates, holds up nothing. A WebSocket of the app under review becomes an extended `CONNECT`.

A review has three origins, so it gets three names, `r-<id>`, `r-<id>-before`, and `r-<id>-after`, all right under one domain, which one wildcard certificate covers. The id is a hash of the account and a key that only this computer has. So a restart gets the same address, nobody else can take it, and the relay stores nothing. The key and the link's token are kept in `.leptoskit/review/links`, one file for each branch or pull request.

A page on one of those hosts can't give another one its cookie. So the page loads each version at `/_leptoskit/review/open/<token>/<screen>` on that version's own origin (`address.rs`, `side.rs`), which sets the cookie there and redirects. It does so on ports too, so there is one way in. Over TLS the cookie is `SameSite=None; Secure; Partitioned`, because a domain on the public suffix list makes the versions other sites than the page, and browsers keep only a partitioned cookie in such a frame.

The relay removes `Domain` from cookies, so an app can't set one for its neighbours.

LeptosKit Cloud runs a relay: `leptoskit-cloud-control relay`, at `relay.<apps domain>`, with the reviews beside the apps, under the certificate that is already there. An environment never gets a label that could be a review's (`leptoskit_cloud::reviews::is_relay_label`). A signed-in computer asks the control plane for a ticket (`share_review`), a JWT of a type of its own that names the account and the relay and lasts two minutes, and gets a new one for each call. The relay checks it with the control plane's published keys. So it has no database, no secret, and one replica, and in the cluster it can reach only DNS and the control plane. `LEPTOSKIT_RELAY` and `LEPTOSKIT_RELAY_TOKEN` point at another relay, which `leptoskit review relay` runs with one shared secret.

A link with a token lets anyone in who reads it, and in a public repository everyone reads a pull request. So the address without the token has a door (`cloud::Door`), when the relay is the cloud's:

1. A stranger at `/`, `/review`, `/before`, or `/after` goes to the console's `/review?at=r-<id>`, with the project the app is linked to.
2. The console has them sign in, asks whether to open the review, and calls `open_review`. That gives an entry: a JWT of a type of its own, for this one review, which lasts a minute. It says who they are, and names the project only when they may deploy it, by the session they have and what the organisation asks of it.
3. The browser takes the entry to `/r/enter/<entry>` on the review. The review can't tell what the entry is worth, so it asks the cloud (`admit_reviewer`) as the person who shares it. The cloud lets in that person's own account, and whoever the entry says may deploy the same project.
4. The review sets its cookie, as it does for the token.

The review never sees a session or a token of the cloud's, and the cloud never gets the link's token. `/code.svg` is a code for that address. It is the only thing on it that answers without a cookie and isn't a redirect.

`--comment` (`comment.rs`) puts that address on the pull request, in one comment that starts with a mark. With a relay that has no door, the links in it need the token, so it asks GitHub first whether the repository is private.

### Where everyone is

`follow.rs` is one task that owns the live state. It hears each version's DevTools sessions, waits until they settle, and works everything out again: which copies are open, on which screen, what is different, and what to outline. When a person opens a screen in one version it sends the other there, and it ignores the echo of its own commands.

### Native apps on a phone

A phone runs a native app's interface as a guest, which the LeptosKit app follows at an address and replaces while it runs. `leptoskit dev` serves such an address for one version. With `--phone`, `phone.rs` serves one whose guest is the version the room shows, and on each version's port one that stays with it. Guests aren't copied: a request goes on to the `leptoskit dev` of the version it is about, and is answered again when the room switches.

The response that carries a guest names the hub to report to, in the `leptoskit-devtools` header. It can only be a path on the same server, so a guest's server never has an app report anywhere but to where its code came from. The app closes its session with one version and opens one with the other as the new guest renders, so each version's sessions stay its own, as with a browser. Debug builds of an app with the `dev-client` plugin always have the reporter; any other build has it when `leptoskit dev` makes it.

A phone draws the same outlines as a browser. The reporter keeps the list the review sent (`Command::Annotate`) and places each element as it does the DevTools highlight. The overlays in `DevtoolsOverlay.swift` and `NativeWidgetRenderer.kt` read it with `lk_devtools_overlay`, as JSON, ten times a second. They leave out an element that a scroll view has scrolled away.

The same call carries the panel: a card over the app with the step, the switch between the versions, and a place to write. `review/panel.rs` decides everything on it, words and buttons, and sends it with `Command::Panel`. The app draws it (`DevtoolsPanel.swift`, `NativeDevtoolsPanel.kt`) and answers with `Event::Pressed` and the button's id. So an installed app shows what a newer review has to say, and what a button does is tested here, without a phone. Only iOS and Android have it (`Capability::Panel`), since a computer has room for the page beside the app. Each version reports to a hub of its own, so the reporter keeps the last panel for three seconds when the hub changes.

A press on the panel can approve the change, so it has to come from a person. A web page under review reports to the same sessions, and the app's own code can send what the agent in it can. So `Agents::Page` in `devtools/sessions.rs` drops `Pressed`, and only the phone's address, which carries the link's token, takes it. A native app's code runs as a guest, and its host sends the event.

A phone shows one version at a time. So `follow.rs` keeps the last tree of each screen a phone showed, to compare the versions with, and the screen it was on, to open that one in the other version. A new build of a version clears what is kept of it.

The review stays inside development builds. App Store guideline [2.5.2](https://developer.apple.com/app-store/review/guidelines/) doesn't let a store app load code that changes what it does, and Expo moved its [pull request previews](https://expo.dev/blog/feature-previews-from-pull-requests) to development builds too.

### What is different

`compare` aligns the two element trees level by level, using what elements say about themselves (key, kind, component, text, classes), and describes each pair in words. Moved-but-equal elements are not differences, and neither are the renderer's generated classes. A changed heading counts as changed, not as one removed and one added, when enough of it is alike.

### The room

Every message is an entry with a number, kept in `.leptoskit/review/rooms/<branch or pull request>-<base>.jsonl`, so a review survives restarts of the command, the page, and the agent. Builds are entries too: a note says which build it was made on, and the page can tell when an answer is in the app it shows.

## What comes next

- **Hosted reviews.** The same room and page over preview deployments (`lk cloud preview`), so a review doesn't need the computer that made the change.
- **Desktop windows.** The comparison and the outlines work on any session; the command only starts web versions today.
