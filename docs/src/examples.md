# Examples

Every example on this page is the real web build of an app from the leptoskit repository, running in your browser: tap, type, scroll, and navigate in it. Each screen is one Rust function that returns a tree of leptoskit components, styled with Tailwind classes, and the same functions draw real native widgets on the other platforms. To write one of your own without installing anything, the [playground](https://leptoskit.dev/play/) compiles and runs a component in your browser.

Switch a player to **AppKit** to see that screen drawn natively instead: real AppKit views, rendered offscreen at 2x by the [`leptoskit_appkit`](https://github.com/leptoskit/leptoskit/tree/main/crates/leptoskit_appkit) backend crate, with layout from [`leptoskit_yoga`](https://github.com/leptoskit/leptoskit/tree/main/crates/leptoskit_yoga). Text is an `NSTextField`, and buttons are AppKit controls. The phone screens use a 390×844 viewport. Both the backend crates and the generated macOS, iOS, Android, Linux, and Windows apps draw all built-in controls; see [platforms](platforms/readme.md#generated-apps-and-backend-crates).

## App screens

<Gallery>
	<Play app="gallery" start="?screen=counter" title="Counter" description="A counter screen: a large count of 12, a progress bar at 60%, and a round minus button beside an Add one button." native="https://f002.backblazeb2.com/file/leptoskit/examples/macos/counter.png">A centred card, a progress bar from nested flex boxes, and a pill button that grows to fill the row. Press **Add one**, or the minus button.</Play>
	<Play app="gallery" start="?screen=profile" title="Profile" description="A profile screen with a landscape header, an avatar overlapping it, Message and Follow buttons, a bio, a stats row, and three recent work thumbnails." native="https://f002.backblazeb2.com/file/leptoskit/examples/macos/profile.png">An avatar positioned over the header, wrapping bio text measured with each platform's font metrics, and a three-column stats card. Press **Follow**.</Play>
	<Play app="gallery" start="?screen=settings" title="Settings" description="A settings screen with a search field, an account card, and grouped rows with coloured icons, values, chevrons, and switches." native="https://f002.backblazeb2.com/file/leptoskit/docs/settings.png">Grouped rows with inset separators, trailing values and chevrons, and controlled switches. Flip one, or type in the search field.</Play>
	<Play app="gallery" start="?screen=photos" title="Photos" description="A photo library with a segmented control and a grid of landscape thumbnails, one spanning two rows and two columns, with video durations overlaid." native="https://f002.backblazeb2.com/file/leptoskit/examples/macos/photos.png">CSS grid inside a scroll view, with one item spanning two rows and two columns and duration badges positioned over the tiles. Scroll the library.</Play>
	<Play app="gallery" start="?screen=chat" title="Chat" description="A chat thread with grey incoming bubbles, indigo outgoing bubbles, an image message, a read receipt, and a message composer." native="https://f002.backblazeb2.com/file/leptoskit/examples/macos/chat.png">Bubbles capped with `max_width` so text wraps inside them, aligned left or right by `align_self`. Type in the composer.</Play>
	<Play app="gallery" start="?screen=dashboard" title="Dashboard" description="A desktop store dashboard with a dark sidebar, four stat cards, a revenue bar chart with a 7 days, 30 days, and 12 months range picker, and a list of top products." width="1200" height="800" native="https://f002.backblazeb2.com/file/leptoskit/examples/macos/dashboard.png">A 1200×800 desktop layout: a fixed sidebar, a row of stat cards that share the width, a bar chart built from flex items, and a product list. Pick another range for the chart.</Play>
</Gallery>

## Component studios

The studios hold every built-in control, grouped as the [component gallery](components/readme.md) is.

<Gallery>
	<Play app="gallery" start="?screen=components" title="Component studio" description="The component studio with native input controls, a layered composition, a custom purple button, and a scrolling preview list." width="1200" height="800" native="https://f002.backblazeb2.com/file/leptoskit/docs/component-studio.png">Shared builders compose real native controls, typed layouts, clipping, decorative labels, and an eager scrolling list. The custom pressable supports keyboard and accessibility activation. Drag the slider, or tick a box.</Play>
	<Play app="gallery" start="?screen=forms" title="Forms studio" description="The Forms and Inputs studio with a native Form, TextInput, PasswordInput, grouped Select, NumberInput, DatePicker, TimePicker, ColorPicker, FileInput, tri-state Checkboxes, Radio group, and submit Button." width="1200" height="800">Native HTML form elements on the web and native controls everywhere else. Enter a project name and press **Save project** — or explore the [live Forms components](components/forms.md).</Play>
	<Play app="gallery" start="?screen=overlays" title="Overlays studio" description="The Overlays and Feedback studio with interactive AlertDialog, Sheet, Tooltip, four Callout tones, Status banner, ActivityIndicator, LinearProgressIndicator, and Skeleton placeholders." width="1200" height="800">Top-layer dialogs, slide-over sheets, anchored tooltips, callouts, and loading feedback. Press **Open AlertDialog** or see [Overlays and feedback](components/overlays.md).</Play>
	<Play app="gallery" start="?screen=navigation" title="Navigation studio" description="The Navigation and Layout studio with StatCards, Breadcrumb trail, SegmentedControl, Pagination, Avatar sizes, external Link, Accordion FAQ, and EmptyState." width="1200" height="800">Accessible navigation, disclosure, and summary components built from shared primitives. Switch the billing interval or see [Navigation and layout](components/navigation.md).</Play>
	<Play app="gallery" start="?screen=content" title="Rich content studio" description="The Rich Content and Data studio with a Vector icon, sanitized RichText HTML fragment, Heading typography scale, and accessible Component Coverage Matrix table." width="1200" height="800">Sanitized HTML on the web with plain-text extraction on native and terminal, vectors, and accessible tables. Press **Test interaction** or see [Rich content and data](components/content.md).</Play>
</Gallery>

## Worked examples

The gallery shows what screens look like. These apps show how the pieces work together, each with tests that drive it the way a person would.

<Gallery>
	<Play app="observatory" title="Observatory" description="The Observatory app: a star catalogue table with sortable headers and a plate pager beside a ribbon of moon-phase night cards above a sky log of observations rated with stars." width="1280" height="820" native="https://f002.backblazeb2.com/file/leptoskit/docs/observatory.png">A sortable, searchable star catalogue from `leptoskit_table`, beside a year of sky observations and a ribbon of nights, both virtualized lists from `leptoskit_virtual`. Sort the stars, or pick a night.</Play>
	<Play app="postcard" start="?lang=ar" title="Postcard" description="The Postcard app in Arabic, laid out right to left: the card's greeting and lines read from the right, language stamps with ar selected, and a gauge of plural categories per language." width="1000" height="720" native="https://f002.backblazeb2.com/file/leptoskit/docs/postcard.png">A card home in five languages from ARB files and `leptoskit l10n`, mirrored right to left in Arabic, with a gauge of the plural form each language picks for the same number. Press another language's stamp.</Play>
	<Play app="field" title="Field" description="Field, a notes app, on its Today tab: a large Today heading above a tab bar of Today, Map, Notes, and You.">A notes app whose screens are files, from the [file routes guide](guide/10-file-routes.md): tabs, layouts, typed links, and the back button. Open **Notes**, then a note, then press back in the toolbar.</Play>
</Gallery>

The players run the web build in a sandboxed frame. The examples further down don't play here, because each needs more than a page can give it: see [what plays here](#what-plays-here).

## A screen in a few lines

Each of these screens is built the same way as this card, which is a column on phones and a row from the `md` breakpoint up:

```rust
use leptoskit::prelude::*;

#[component]
pub fn Card() -> Element {
	View()
		.class("gap-3 rounded-xl bg-slate-100 p-4 md:flex-row")
		.child(Text("Built once").class("text-xl font-semibold"))
		.child(Button("Continue").class("rounded-lg bg-indigo-500 px-4 py-2 text-white"))
}
```

The [shared component guide](guide/07-shared-components.md) shows how the same function renders natively and on the web. The [CSS coverage reference](reference/css-coverage.md) lists the Tailwind utilities you can use.

## The examples

Every example lives in the leptoskit repository, most under `examples/`:

| Example                                                                                                                         | What it shows                                                                                                                                                                                                 | Where it runs                                                                               |
| ------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------- |
| [`file_routes`](https://github.com/leptoskit/leptoskit/tree/main/examples/file_routes)                                          | Field, a notes app whose screens are files: the file router, layouts, typed links, and the whole build pipeline                                                                                               | Web and every native destination, through the same commands as an app you scaffold yourself |
| [`dev_client`](https://github.com/leptoskit/leptoskit/tree/main/examples/dev_client)                                            | The LeptosKit app: scan the QR code `leptoskit dev` prints, or paste the address, and run that guest on a phone                                                                                               | Android and iOS, and the same screen in the browser                                         |
| [`gallery`](https://github.com/leptoskit/leptoskit/tree/main/examples/gallery)                                                  | Eleven screens on every platform: flexbox, grid, native forms, overlays, navigation UI kit, rich text, charts, and chat bubbles                                                                               | Every native backend and the browser; `window` and `snapshot` need macOS, Linux, or Windows |
| [`opencode`](https://github.com/leptoskit/leptoskit/tree/main/examples/opencode)                                                | Coding agent interface with file routes, split diffs, shell output, and command palette                                                                                                                       | Terminal (`--platform tui`) and the browser                                                 |
| [`typefaces`](https://github.com/leptoskit/leptoskit/tree/main/examples/typefaces)                                              | Custom bundled fonts (`[theme.fonts]`) including variable weights 300–900 rendered on every platform                                                                                                          | Web, iOS, Android, and macOS                                                                |
| [`commonplace`](https://github.com/leptoskit/leptoskit/tree/main/examples/commonplace)                                          | Multi-surface research notebook with browser extension popup/content-script overlays, web client, native hosts, and SQLite server                                                                             | Browser extension (Chromium, Firefox, Safari), web, iOS, Android, macOS, and SQLite server  |
| [`islands`](https://github.com/leptoskit/leptoskit/tree/main/examples/islands)                                                  | Server rendering with leptoskit islands, one lazy chunk, and an 80 KiB initial-load budget                                                                                                                    | Web                                                                                         |
| [`counter`](https://github.com/leptoskit/leptoskit/tree/main/examples/counter)                                                  | The element tree, layout, mutation diffing, and a code push release, written with builder calls                                                                                                               | The host, headlessly                                                                        |
| [`observatory`](https://github.com/leptoskit/leptoskit/tree/main/examples/observatory)                                          | A star catalogue and a year of sky observations: [tables](guide/18-tables.md) and [virtualized lists](guide/17-virtualized-lists.md)                                                                          | A macOS or Linux window, or headlessly on any platform                                      |
| [`postcard`](https://github.com/leptoskit/leptoskit/tree/main/examples/postcard)                                                | A postcard in five languages: [typed translations](guide/19-localization.md) with plurals, selects, fallback, and right-to-left layout                                                                        | A macOS or Linux window, or headlessly on any platform                                      |
| [`scene3d`](https://github.com/leptoskit/leptoskit/tree/main/examples/scene3d)                                                  | Turntable: a skinned character swaying as it turns on a stand, in a [3D scene](guide/33-3d-scenes.md)                                                                                                         | The browser with `leptoskit dev`, and the generated iOS, macOS, and Android apps            |
| [`sketchnote`](https://github.com/leptoskit/leptoskit/tree/main/examples/sketchnote)                                            | Sketchnote, a notebook page where drawings sit between the paragraphs: the canvist editor with ink, pens, and undo                                                                                            | The browser with `leptoskit dev`                                                            |
| [`harbor`](https://github.com/leptoskit/leptoskit/tree/main/examples/harbor)                                                    | A departure board: [queries](guide/11-fetching-data.md), hooks, and [server functions](guide/06-server-functions.md) with a [generated client](guide/13-sharing-the-rpc.md)                                   | The host, headlessly                                                                        |
| [`exact`](https://github.com/leptoskit/leptoskit/tree/main/examples/exact)                                                      | The example apps from Exact: Caltrain, a calendar, galleries, a chat, and the rest of that list                                                                                                               | A headless summary on every platform, and the browser                                       |
| [`huddle`](https://github.com/leptoskit/leptoskit/tree/main/examples/huddle)                                                    | A team chat and task board: [live queries, channels, and presence](guide/24-real-time.md), [jobs, actions, and the inbox](guide/24-background-work.md), and [sign-in](guide/23-sign-in.md)                    | The browser, macOS, iOS, and Linux, against its own server; Fly or Compose to deploy        |
| [`analytics`](https://github.com/leptoskit/leptoskit/tree/main/examples/analytics)                                              | Separate [analytics service](guide/32-services.md) running beside an SSR web app with its own database                                                                                                        | Web SSR + service process                                                                   |
| [`auth_pages`](https://github.com/leptoskit/leptoskit/tree/main/examples/auth_pages)                                            | Ejected `leptoskit generate auth` sign-in and OIDC IdP routes compiled against current hooks                                                                                                                  | The host, headlessly                                                                        |
| [`mcp_budget`](https://github.com/leptoskit/leptoskit/tree/main/examples/mcp_budget)                                            | End-to-end [MCP server](guide/43-mcp.md): hierarchical access levels, single-source guide, MRTR confirmations, Tasks, MCP Apps, opt-in Events, builder connection/consent UI, and zero-drift provider plugins | `stdio` or headless tests on any host                                                       |
| [`admin_demo`](https://github.com/leptoskit/leptoskit/tree/main/examples/admin_demo)                                            | Embedded [site admin](guide/32-admin.md) console with notifications, sign-in, and analytics                                                                                                                   | Axum server + browser                                                                       |
| [`soundboard`](https://github.com/leptoskit/leptoskit/tree/main/examples/soundboard)                                            | Compiled Wasm guest exercising the [audio plugin](guide/34-audio.md) mixer and voice endings                                                                                                                  | Native Wasm host                                                                            |
| [`game/lantern`](https://github.com/leptoskit/leptoskit/tree/main/game/lantern)                                                 | Minimal [game host](guide/39-game-engine.md): Rust gameplay loop over a `wgpu` surface with leptoskit builder menus (`leptoskit game`)                                                                        | Linux, macOS, and Windows                                                                   |
| [`release_lifecycle`](https://github.com/leptoskit/leptoskit/tree/main/crates/leptoskit_codepush/examples/release_lifecycle.rs) | A [code push](guide/05-code-push.md) release from signing to a device that confirms it, a delta, a rollback, and a mirrored bucket                                                                            | The host, headlessly                                                                        |

### What plays here

The gallery (including all four [component gallery](components/readme.md) studios), Observatory, Postcard, and Field play on this page, as the same web build `leptoskit build --platform web` makes. The others run elsewhere:

- `huddle`, `commonplace`, `analytics`, and `admin_demo` run their own servers (for live queries, sign-in, extensions, services, or admin APIs), and a static page has none.
- `harbor` reads its board through server functions, and it has no browser client: it prints what a screen reader would read.
- `islands` renders on a server and hydrates islands of it in the browser.
- `counter`, `auth_pages`, `mcp_budget`, `soundboard`, `game/lantern`, and `release_lifecycle` run headlessly or as native binaries to verify trees, MCP servers, audio, games, or release pipelines.
- `sketchnote`, `scene3d`, `typefaces`, `opencode`, and `exact` open directly in a browser (or terminal/device) via `leptoskit dev` in their folder.

Run any of them yourself with the commands below.

## Run them yourself

### file_routes

Field is a complete app in the shape `leptoskit new` produces: one shared application, and runner projects for each platform. From the repository root:

```bash
cd examples/file_routes
leptoskit dev                        # the web app, rebuilding on change
leptoskit build --platform ios       # the six destinations all work
leptoskit plugin:router routes      # regenerate src/routes.rs after adding a screen
```

Its screens are files under `src/routes/`; the [file routes guide](guide/10-file-routes.md) walks through every convention.

### gallery

```bash
cargo run -p gallery -- list                  # the screen names
cargo run -p gallery -- window dashboard      # open one in a real native window
cargo run -p gallery -- snapshot screenshots  # render every screen to PNG
```

`window` and `snapshot` draw with AppKit on macOS, GTK 4 on Linux, and Win32 controls on Windows. On macOS the snapshots are at 2x. On other platforms they say so and exit with an error.

The browser version renders the same eleven screens, with working controls. The leptoskit CLI builds and serves it, and rebuilds when a file changes:

```bash
cd examples/gallery
leptoskit dev
```

### observatory and postcard

```bash
cargo run -p observatory_example                       # open it in a macOS or Linux window
cargo run -p observatory_example -- snapshot sky.png   # render it to PNG on macOS or Linux
cargo run -p observatory_example -- summary            # print what a screen reader would read, anywhere
cargo run -p postcard_example -- summary ar            # the postcard, in Arabic
```

On macOS the window draws with AppKit and the snapshot is at 2x; on Linux both draw with GTK 4. On other platforms the window prints the summary instead, and `snapshot` exits with an error. The postcard opens in the language your `LANG` names when it has a translation, and in English otherwise. `summary` and `snapshot` take a tag, such as `pl` or `ja`, to choose one.

### scene3d

```bash
cd examples/scene3d
leptoskit dev                   # in the browser, with WebGPU or WebGL2
cargo test -p scene3d_example   # the screen, the model, and one drawn frame
```

### sketchnote

Sketchnote is a notebook page for the things that are quicker to draw than to describe. It opens on a walk written up with one sketch already in it. **Add a sketch** puts a fresh sheet where the caret is, the round buttons pick a colour, **Fine** and **Marker** pick a nib, and every stroke is one step of **Undo**.

```bash
cd examples/sketchnote
leptoskit dev                      # in the browser
cargo test -p sketchnote_example   # the screen, the page it ships, and the buttons
```

The page is one [canvist](https://github.com/canvist/canvist) editor from the `leptoskit_canvist` crate, with its `ink` feature. The editor draws itself in the browser only for now: the other platforms show the same screen around an empty view.

### Exact's examples

[Exact](https://github.com/expo/exact) publishes a set of example apps and a set of list benchmarks. The screens are in [`examples/exact`](https://github.com/leptoskit/leptoskit/tree/main/examples/exact). The game engine is not among them.

```bash
cargo run -p exact_examples -- caltrain    # the departure board, printed for a screen reader
cd examples/exact
leptoskit dev                              # the same screens in the browser
```

Add `?screen=shelf` (or any other name `cargo run -p exact_examples` prints) to open one screen. The summary command lays the tree out and prints it on macOS, Linux, and Windows. The browser shows the same screens. iOS, Android, the terminal, HarmonyOS, and the watches are not separate runners for this example. The benchmarks that follow Exact's published list workloads are `cargo run --release -p exact_bench`.

### harbor

```bash
cargo run -p harbor_example   # a short morning at the harbour, printed as a screen reader reads it
```

Its TypeScript client in `examples/harbor/clients/typescript` is generated. After changing a server function, run `leptoskit rpc generate` in `examples/harbor` to write it again.

### huddle

Huddle is a team chat with a task board, built to show every real-time piece at once: a sidebar whose private channels appear and vanish with their memberships, unread counts that agree with the messages, sending that shows at once and turns solid when the server has it, "Ada is typing…" and who's here, a board two people can rearrange at the same moment, an emailed invite that goes from _Sending…_ to _Email sent_, a reminder, a tip settled by a background job against a simulated service (with **Retry** when it fails), a bell, a summary, and an admin signing someone out everywhere.

```bash
cd examples/huddle
leptoskit dev                    # the server and the web app, at http://127.0.0.1:3000
leptoskit dev --platform macos   # the same app as native widgets, against the same server
```

Open it in two browser windows and sign in as two people with the development buttons, then type in one. The [example's readme](https://github.com/leptoskit/leptoskit/tree/main/examples/huddle) covers the iOS simulator, deploying it to Fly to try it across machines, and its load generator, which opens thousands of simulated clients and measures the time from a write committing to each client's update.

### release_lifecycle

```bash
cargo run -p leptoskit_codepush --example release_lifecycle
```

It prints each step of a release as it happens: the store build, a release staged and confirmed, a delta, a rejected release and its fallback, and a mirror to a bucket.

## A coding agent, in the terminal and the browser

[`examples/opencode`](https://github.com/leptoskit/leptoskit/tree/main/examples/opencode) recreates the interface of the opencode coding agent's terminal app, cell for cell: the two-tone logo, the prompt, a conversation with markdown, a diff that splits side by side on wide screens, shell output, a context sidebar, and a command palette over a dimmed screen. Its screens are [file routes](guide/10-file-routes.md), one element tree run in your terminal and in your browser, and the leptoskit CLI builds both. Every reply is scripted, so it runs offline:

```bash
cd examples/opencode
leptoskit dev                   # in the browser
leptoskit dev --platform tui    # in this terminal
```
