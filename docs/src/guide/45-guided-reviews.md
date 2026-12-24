# Guided reviews

An agent says it fixed the reading list. The diff is 14 files long, the screenshots in the pull request are of yesterday's version, and to see the change yourself you have to check out the branch, build it, and work out which screen to open. By then you no longer remember how the list looked before.

`leptoskit review` gives you the app instead. It runs the version before the change and the version after it, side by side, and walks you through what is different. You use both, tap whatever you don't like, and say so. The agent hears it, fixes it, and the app in front of you updates.

## Starting one

On a branch with a change, committed or not:

```sh
leptoskit review --open
```

It checks out the commit your branch started from in `.leptoskit/review/before`, builds both versions with `leptoskit dev`, and opens one page with the two apps running in it. The first build of the version before takes as long as any first build. Later reviews build only what differs.

To review somebody else's pull request, or the one an agent opened, give its number. Your own files stay as they are:

```sh
leptoskit review --pr 42 --open
```

<Callout kind="warning" title="This runs the pull request's code">

A review builds and runs the change on your computer, as `leptoskit dev` would after checking out the branch. Only review pull requests from people you would run code from.

</Callout>

| Flag              | What it does                                                                                 |
| ----------------- | -------------------------------------------------------------------------------------------- |
| `--base <commit>` | Compares with another branch or commit than the one your branch started from.                |
| `--pr <number>`   | Reviews a pull request instead of your working directory.                                    |
| `--tour <file>`   | Follows a tour you or an agent wrote.                                                        |
| `--expose`        | Lets other devices on your network open the review with its link, and shows a code to scan.  |
| `--host <host>`   | The name or address other devices reach this computer by. Includes `--expose`.               |
| `--phone`         | Also builds the native app, to use in the LeptosKit app on your phone. Includes `--expose`.  |
| `--share`         | Gives the review a link that opens anywhere, through a [relay](#a-link-that-opens-anywhere). |
| `--comment`       | Puts the review [on the pull request](#on-the-pull-request). Includes `--share`.             |
| `--open`          | Opens the review in your browser.                                                            |
| `--port <port>`   | Puts the page on another port than 7350. The two versions take the ports after it.           |
| `--no-secrets`    | Uses the environment as it is instead of resolving `monosecret.toml`.                        |

A review runs the web version of your app, so the app has to have one. Both versions use the environment you start the review in, so if your app writes to a database, they write to the same one.

## Looking around

The page has the tour on one side and the apps on the other.

- **Before, After, and Side by side** choose what you see. Both versions keep running while one is hidden, so switching keeps your place in each.
- **Phone size** shows the apps as wide as a phone.
- **Different on this screen** lists what is new, gone, moved, or changed on the screen you have open, in words: `corners: lg → full`. The list comes from the two running apps, not from the diff, so it follows you to any screen, including the ones the change wasn't supposed to touch. Press an entry to point at it in both versions.
- **Outline what's different** draws those differences over the apps.
- **Keep both on the same screen** takes the other version along when you open a screen in one.

Press **Comment** and tap an element to say something about it. The agent gets your words with the element, the screen, and the line of code that built it. When you have seen enough, press **Approve** or **Ask for changes**.

## Opening it on your phone

With `--expose`, the page's **Open on a phone** button shows a code to scan. Your phone opens the same review: when you go to a step on either one, both follow, and what you do on the phone shows on the computer. There is also a link to each version alone, for when you want the app without anything around it.

Your phone has to be on the same network. On a Mac with the firewall on, macOS asks once whether `leptoskit` may accept connections, and phones wait until you allow it. Away from your network, [Tailscale](https://tailscale.com/kb/1017/install) puts your computer and your phone on a private network of their own. Give your computer's name there, and the link works from anywhere:

```sh
leptoskit review --host my-mac.tail1234.ts.net
```

The link carries a token, and nothing answers without it. Anyone with the link can use both versions and comment, so share it as you would the app itself.

### A link that opens anywhere

An agent often works on a computer that you can't reach, such as a container in the cloud. `--share` gives its review a public address, through [LeptosKit Cloud](41-leptoskit-cloud.md):

```sh
leptoskit cloud login
leptoskit review --share
```

On a computer where nobody can sign in, set `LEPTOSKIT_CLOUD_TOKEN` to an API token with the `deploy` scope instead.

The computer that runs the review calls a relay in LeptosKit Cloud, and the relay passes on what people do at the public address. So there is no port to open, and no network to join. It works from behind a proxy too. The page and both versions get an address each, such as `https://r-….example.com` and `https://r-…-after.example.com`.

There are two ways in, and the command prints both:

- **The link with a key**, such as `https://r-….example.com/r/<key>`, opens the review for whoever has it. Send it to one person, or scan its code.
- **The address without the key**, such as `https://r-….example.com`, asks people to sign in to LeptosKit Cloud first. It opens for you, and for everyone who may deploy the project that the app is [linked to](41-leptoskit-cloud.md). Put this one where others can read it, such as on a pull request. With `/before` or `/after` at the end, it opens that version by itself.

Both stay the same when you start the review of that branch or pull request again. While nothing runs, they say so, and they open the review once it is back. To get new ones and end the old ones, delete the branch's file in `.leptoskit/review/links`.

<Callout kind="warning" title="Whoever gets in can use the app">

They can use both versions and comment for as long as the command runs. The app under review is a development build with the environment you started the review in, so don't share one that reaches real customers' data.

</Callout>

#### On the pull request

`--comment` writes the address without the key on the pull request, with links to each version and a code to scan:

```sh
leptoskit review --pr 42 --comment
```

Without `--pr`, it finds the open pull request of the branch you are on. There is one comment. Starting the review again brings it up to date, and stopping the review says so there. It is written with [GitHub's command line tool](https://cli.github.com), as the person who is signed in to it.

The links work while the review runs. For an address that stays up while the pull request is open, without your computer, give the pull request a [preview](41-leptoskit-cloud.md#a-preview-for-every-pull-request).

A relay of your own can't ask people to sign in, so then the comment has the link with the key. The command refuses that in a public repository.

#### A relay of your own

To use another relay instead of LeptosKit Cloud's, name it in two environment variables:

| Variable                | What it holds                                              |
| ----------------------- | ---------------------------------------------------------- |
| `LEPTOSKIT_RELAY`       | The relay's address, such as `https://reviews.example.com` |
| `LEPTOSKIT_RELAY_TOKEN` | The relay's secret                                         |

To run a relay, you need a server, a domain with a wildcard certificate, and something in front that ends TLS, such as [Caddy](https://caddyserver.com/docs/automatic-https#wildcard-certificates). Send the domain and every name right under it to the relay:

```sh
LEPTOSKIT_RELAY_TOKEN=<secret> leptoskit review relay https://reviews.example.com
```

A relay of your own knows nobody, so a review it shares opens only with the link that has the key. It listens on `127.0.0.1:7360`, or where `--listen` says. It keeps no data. Everything it passes on goes through its memory, so use one that you trust.

### The native app, before and after

`--expose` opens the web version of your app in the phone's browser. If your app is built for iOS or Android, `--phone` puts the native app in your hand too:

```sh
leptoskit review --phone --open
```

Scan the code with the LeptosKit app, the development app in [`examples/dev_client`](https://github.com/leptoskit/leptoskit/tree/main/examples/dev_client) that you install once. It runs the change right away, without a build of its own, and follows the review from there:

- **A card over the app leads you through the review.** It says what changed at each step and what to try, and **Next step** opens the right screen. What the agent answers shows there too. **Hide** folds the card away, and you can drag it to the top of the screen when it covers something.
- **Before and After switch the app itself.** Press one on the card or on the computer, or let the agent do it, and the phone runs that version, on the screen you were on.
- **The review sees the phone.** The page says which screen it is on. Open a screen on the phone, and the versions on the computer go there too. The differences on that screen are in the list, also when the phone is the only device in use: the review remembers how a screen looked in the other version.
- **Everything that changed is outlined**, in the native app as in the browser, with a few words on each outline.
- **Comments work on the phone alone.** Press **Comment** on the card, tap an element, and write what should be different. The agent gets your words and the line of code that made the element. After the last step, **Finish** asks whether the change can go in.

The same code opens the review in the browser when you scan it with the phone's camera. **Open in the app** there goes on in the LeptosKit app, which names the computer and asks first. The codes for **Before** and **After** by themselves work in the LeptosKit app as well, and stay with their version.

`leptoskit review --phone --share` does the same from anywhere. The LeptosKit app then shows where the code leads, and opens it when you press **Connect**.

The LeptosKit app has to be a debug build, since a release build refuses code nobody signed. App stores don't let an app load code that changes what it does (Apple's guideline [2.5.2](https://developer.apple.com/app-store/review/guidelines/)), so it is an app you install yourself, as with [Expo's development builds](https://expo.dev/blog/feature-previews-from-pull-requests). A change to native code, such as a new plugin, needs a build of your own app, which [`leptoskit dev`](02-creating.md) makes.

## Writing the tour

Without a tour, the review makes one step for each screen whose route file changed. A tour says more: what changed, why, and what to try. It is a small TOML or JSON file:

```toml title="review.toml"
title = "Pin articles to the top of your reading list"
summary = "People lost long reads under newer ones."

[[stops]]
title = "Pin from the list"
changed = "Every row has a pin. Pinned articles stay first."
try = ["Pin the third article", "Reload the page"]
route = "/reading"
look_at = [{ text = "Pin", kind = "Button" }]

[[stops]]
title = "Nothing pinned yet"
changed = "An empty list explains what pins are for."
route = "/reading?filter=pinned"
media = [{ file = "review/empty.mp4", caption = "The empty list, on iOS" }]
```

| Field     | What it holds                                                                                               |
| --------- | ----------------------------------------------------------------------------------------------------------- |
| `title`   | What the step shows. The only field a step needs.                                                           |
| `changed` | What changed here, and why.                                                                                 |
| `try`     | What to do, one action each.                                                                                |
| `route`   | The screen to open. Both versions go there when the reviewer reaches the step.                              |
| `look_at` | Elements to outline, by their `text`, `kind`, and the `component` that made them. All given must match.     |
| `media`   | Pictures and videos for what can't be tried here, such as another platform. Paths start at the tour's file. |

Put the tour in the pull request's description, in a code block marked `leptoskit-review`, and everyone who runs `leptoskit review --pr 42` follows it:

````markdown
```toml leptoskit-review
title = "Pin articles to the top of your reading list"

[[stops]]
title = "Pin from the list"
route = "/reading"
```
````

Reading it takes the [GitHub command line tool](https://cli.github.com), signed in.

## Letting an agent lead

An agent can run the whole review: write the tour, notice where you are, answer what you ask, and fix what you dislike while you keep using the app. Ask for it in your own words, such as "show me what you changed". Agents connected to [`leptoskit mcp`](43-mcp.md) have these tools, and the commands do the same from a terminal:

<!-- {=mcpReviewTools} -->

| Tool            | CLI equivalent                              | What it does                                                                                                               |
| --------------- | ------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- |
| `review_plan`   | `lk review plan <file>`                     | Writes the tour the reviewer follows, or replaces it                                                                       |
| `review_status` | `lk review status`                          | Says where the review stands: both builds, the screen the reviewer is on, what is different there, and what they asked for |
| `review_wait`   | `lk review wait --after <entry>`            | Waits until the reviewer comments, marks a step, or gives a verdict, and says what they did                                |
| `review_act`    | `lk review say`, `go`, `show`, and `answer` | Speaks to the reviewer, takes them to a step or a version, or answers a comment                                            |

<!-- {/mcpReviewTools} -->

`leptoskit review wait` returns as soon as you comment, with everything the agent needs to act on it:

```text
note 28: “I hate this green. Use the indigo from before, and keep the rounder shape.”
  about “Water a plant” button in the after version, on /, made by Page,
  at garden_app/src/routes/index.rs:42
```

The agent edits the file, `leptoskit dev` rebuilds the version after, and the open page loads it on the screen you were on. Then `leptoskit review answer 28 "It's the indigo from before now." --done` closes your comment.

You can join late or leave and come back. The review keeps what was said in `.leptoskit/review`, next to the project, and starting it again on the same branch goes on where you stopped.

## When something isn't listed

- **A version says it reports nothing.** The review learns what is on screen from the app's DevTools reporter, which a generated app installs when `leptoskit dev` builds it. An older version of your app may not have it. You can still use that version and comment on the screen, without outlines.
- **Screens don't follow each other.** In an app without `leptoskit::devtools::track_router`, the page loads the address again instead of navigating, which starts that version over. See [Debugging with DevTools](26-devtools.md).
- **A picture looks different, and the list is empty.** The list compares elements, their text, and their classes. A new image at the same address, or a changed stylesheet, shows only in the apps.
