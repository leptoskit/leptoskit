# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_docs` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Fixes

- **Keep docs examples running when a browser extension fails.** Examples on the docs site's Examples page no longer stop with an error when a browser extension, such as a crypto wallet, throws inside their frame. _Owner:_ Ifiok Jr. · _Introduced in:_ [30ac46e](https://github.com/leptoskit/leptoskit/commit/30ac46ef2e14a4d66b32060d16e2227e5bb6f163)
- **Keep docs tree lines and contents bar steady.** On a phone, a note in a file tree that wraps now carries the tree's lines down beside every line it takes, so the lines no longer break. The "On this page" bar stays one line tall, so the page doesn't shift under it when the section changes. _Owner:_ Ifiok Jr. · _Introduced in:_ [7f61611](https://github.com/leptoskit/leptoskit/commit/7f61611e87f5131f0514e392d91a76274b154ba1)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_docs` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Breaking changes

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

### Features

#### Overhaul docs, MDT reuse, offline CLI skill, and site

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1438](https://github.com/leptoskit/leptoskit/pull/1438)

- Embed the complete `leptoskit` agent skill (root `SKILL.md` plus all 13 domain references) directly inside `leptoskit_cli`, adding offline `lk skill list`, `lk skill show <topic>`, and `lk skill install`, alongside agent-discoverable `lk --help` output.
- Upgrade `leptoskit_docs` with breadcrumb navigation, Copy Markdown / View Markdown / `llms.txt` page actions, language-labelled code block headers with non-overlapping Copy controls, collapsible nested sidebar branches, a mobile collapsible table of contents, a single-pass search highlighter fix, quick-jump search links, and Latin font subset loading (39 KB vs. 616 KB initial font transfer).
- Unify all 191 crate READMEs, crate `//!` module docs, root `readme.md`, public book chapters, and agent skill references under single-source MDT templates (`.templates/*.t.md`), removing migration guides and outdated version notes across the documentation.
- Fix `leptoskit_lint` to walk closures, iterators, conditionals, and non-tree arguments inside builder trees so nested lint violations (such as missing `Image` accessibility labels) are caught reliably.
- Preserve custom AI client deeplink schemes (such as `cursor://` and `vscode:`) in `leptoskit_mcp_ui::ConnectAi` when an explicit `.on_open_url(...)` handler is attached.

#### Docs pages: steadier loading, phone tables, better search

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1446](https://github.com/leptoskit/leptoskit/pull/1446)

A design review of the leptoskit website and docs led to these changes in the generated docs site:

- `Site::preload_font` preloads a font file from the page's `<head>`.
- Code block heads (language or title, and the Copy button) and the narrow-screen "On this page" box now come with the page instead of being added by script, so nothing moves while a page loads. The Copy button stays hidden until the script finds a clipboard.
- Each table cell carries its column heading in `data-label`. On a phone, a table of three or more columns becomes one card per row.
- Tables are wrapped in `div.lk-table > div.lk-table-scroll`, so a wide table scrolls inside its frame instead of the frame scrolling with it.
- Long inline code (and any code in a table) gets `<wbr>` break points before a method's `.` (not a file extension), after `::`, `,`, `/` and `|`, after the `-` of a hyphenated word (not `--flag`), and after `_` between long words of a long name. A call keeps its `(`. Inline code over 20 characters with a space in it carries `data-words` and wraps only at its spaces: each word is an `lk-tok` span that never breaks, so a flag such as `--platform` (or `--allow-destructive`) stays whole.
- Each sidebar part names the list under it (`aria-labelledby`), and `<main>` takes focus from the skip link.
- Search suggests the nearest spelling when nothing matches ("tabel" shows results for "table"), and its excerpts start and end on whole words.
- Callouts are `<div role="note">` instead of `<aside>`, so they no longer add complementary landmarks.
- Sidebar disclosure buttons and the narrow-screen contents bar are rendered with the page. The contents bar sticks under the header and names the section being read. Without script, every sidebar branch is open and the search and theme buttons are hidden.
- Search finds the components and types a table lists in its first column, so searching for `button` finds the row for `Button(label)`. Each section's names are in the new `Section::terms` and in `search.json`.
- Search is a labelled combobox whose results are announced, the theme button names the theme it switches to, and the chapter drawer keeps focus inside while it is open.
- The sidebar scrolls only itself to the current chapter, never the page.
- The lead paragraph style applies only to the paragraph right after the title.
- The header has a "Plain lettering" toggle (`data-lk-lettering`, `aria-pressed`) that sets the text and code in system faces, saved as `lk-lettering` and applied before first paint by `theme.js` (`data-lettering="plain"` on `<html>`).
- Search labels a component or term found in a section with its page, not the section.
- The breadcrumb separator and a card title's arrow are skipped by screen readers.
- The search dialog's `esc` hint is now a "Close search" button (`data-lk-search-close`), which reads "Close" on a touch screen.
- A code block's Copy button is labelled "Copy code".
- The header's repository link carries `lk-repository`, and the chapter drawer has its own repository link ("Source on GitHub"), shown on narrow phones in place of the header's.
- The plain lettering toggle's accessible name starts with its visible "Aa", and it has a tooltip.
- A phone-sized table's header row no longer widens the page.
- Each sidebar part's name is a disclosure button (`button.lk-nav-part`, `aria-expanded`, `aria-controls`); only the part holding the current page comes open. Without script every part is open.
- The plain lettering toggle shows the word "Plain" beside "Aa" on wide screens (`.lk-lettering-word`).
- Search puts the page that answers a question ("get started", "quickstart") first, shows a section that sibling pages share once, and starts a result's snippet at its section's start when the result was found by its name.
- The chapter drawer has its own "Plain lettering" switch (`button.lk-sidebar-lettering`), shown where the header has no room for the word, and the header's and drawer's switches stay in step.
- The repository link sits inside the chapters' `nav` landmark.
- Search opens with Ctrl K, or ⌘K on Apple devices (the key hint says which); the bare `/` shortcut is gone. Escape closes search from the field.
- A home page whose heading names the site takes that heading as its title ("Example docs"), so its tab is told apart from the project's own home page.
- The "On this page" list scrolls itself to keep the section being read in view.
- A page title that wraps gets its underline under the last line only (`--lk-title-last`).
- Prose renders with typographer's quotes (`'` and `"` in text become curly; code is untouched, and the search index keeps the text as written).
- The `<noscript>` rules that hide script-only controls and open the sidebar are `!important`, so the stylesheets loaded after them no longer undo them.
- A heading's room below the narrow-screen contents bar is its own scroll margin, so header, bar and sidebar controls no longer scroll the page as they take focus; on a short screen the contents bar keeps its frame around itself.
- An overflowing code block or table shows its focus ring around its frame.
- The narrow-screen contents box closes when the reader scrolls on.
- Search puts "Sign-in" first for "sign in", "login" and "auth", and the deploy guides first for "deploy"; its starting list leaves out the current page.
- Search highlights in dark use ink text, and keyboard hints keep a 12px floor.
- In a table, inline code with a space carries `data-words` at any length, so it wraps at its spaces rather than being cut on a phone.
- With the narrow-screen contents bar, links, buttons and code blocks in the article also take a scroll margin, so one that takes focus is never hidden under the bar.
- Every page but the home opens with its tools beside the breadcrumb (`div.lk-page-head > div.lk-page-tools`): "View Markdown", and a "Copy Markdown" button the script adds ahead of it; on a phone they stay in the footer. The script now adds a copy button beside every `[data-lk-md]` link, not only the first.
- Where `Site::home` leads out of the docs, the header's brand link is named "<title> home" and a "Docs" link (`a.lk-docs-home`) beside it leads to the docs' first page, from 48rem. The repository link is named "Source on GitHub" (or "Source code"), as in the drawer.
- Each code block's copy button is named for its block ("Copy code 3 of 11, Rust"), and "Copied …" while it says so. The pager's arrows are skipped by screen readers.
- A call's long argument may start a new line after its `(` in inline code (`.option_item(` / `SelectOption)`), and code in five-column tables wraps at those seams, so the tables fit their frame. On a phone, only tables stacked as cards break names anywhere; a two-column table keeps short names whole.
- Table headings are set as labels: mono capitals in the quiet ink. Code blocks are 14.4px. In dark, bold is a 40% sun band from 42% of the line down, with its words tinted toward sun. Only inline code that can wrap is cloned across lines, so paragraphs keep `text-wrap: pretty`. Sidebar and contents entries balance their lines.
- In the sidebar only the open part's name is coral, and a part's chapters hang from a dashed rule.
- Search excerpts always end on a whole word.
- The breadcrumb starts with the docs' first page ("Docs" where `Site::home` leads out of the docs, else the site's title, `a.lk-crumb-home`), so a phone has a way back to the docs' first page. A part's name is plain text (`span.lk-crumb-part`): a part has no overview page, and its first page isn't one.
- The lettering toggle has a space between "Aa" and "Plain", so its visible text matches its name.
- A wide code block or table is a labelled `group` rather than a `region`, so a page of them no longer fills the landmarks list. A table wider than its frame by any amount scrolls inside it with the fade; a phone's stacked table never does.
- Search results show up to two lines of snippet, cut on a whole word to about 110 characters; a list item or table cell ends with `·` in the search text, so a snippet doesn't run them together. `lk` also finds `leptoskit`, and "lk dev" puts "Building and serving" first.
- Only a page's title and lead paragraph rise into place as it loads.
- On wide screens (90rem and up) the sidebar is 18.5rem wide.
- Every page's column (`div.lk-column`, holding `<main>` and then the footer) ends with a site footer (`footer.lk-site-footer`, its own page-footer landmark): the site's name, then "Docs home" (where `Site::home` leads out of the docs), the source code, and on GitHub its releases and issues, and `llms.txt`. The page's own footer keeps only "Edit this page"; "View Markdown" and its copy button are at the page's top.
- The header's search button takes its name from its visible word, "Search" (no `aria-label`); on a phone the word is hidden only visually.
- Tabs move to the first and last tab with Home and End, and the tab list leaves room for a focused tab's ring.
- A search that finds nothing lists the first chapters to start from and, for a GitHub repository, "Ask on GitHub"; nothing is chosen until an arrow key chooses it. "webview" finds "web view", and "hot reload" or "live reload" put "Building and serving" first. A results list longer than the dialog fades at the edge it continues past.
- Without script on a phone, the chapter menu button is hidden and the chapters follow the page.
- The narrow-screen contents box stays open when it is opened after the bar has stuck.
- A table of three or more columns whose values are all short (24 characters or fewer) carries `data-compact`: on a phone its cards set the values two to a line.
- Closing the chapter drawer puts focus back on the menu button whenever focus is outside the header.
- The narrow-screen contents box also closes on a tap or click outside it.
- Search matches plurals ("secrets" finds "Secret management"), and "env", "env vars" and "environment variables" put "Secret management" and "Configuration" first.
- The "On this page" list comes before the page's column in the markup (the grid still draws it at the right), so a keyboard reaches it before the chapter's links. The chapter drawer makes the whole column inert while it is open.
- Sidebar titles, breadcrumbs, the pager and the "On this page" list show an apostrophe between letters as `’`, as the prose does.
- Search leaves out small words ("sign in with google" searches for "sign" and "google"), matches an "-ing" word's stem ("routing" finds "File routes"), and puts each sign-in provider's page first for its name.
- Hover styles on buttons and cards apply only where a pointer can hover, so a tapped button doesn't stay tilted on a touch screen.
- Every hover style, links and table rows included, applies only where a pointer can hover.
- A table of three or more columns carries explicit `table`, `rowgroup`, `row`, `columnheader` and `cell` roles, so its phone cards keep their table semantics where a browser drops them with the display. A column whose heading and values are single words of 14 characters or fewer marks its cells `data-fit` and takes only their width on wider screens.
- The current "On this page" entry is underlined under its words, on each line of an entry that wraps.
- The search dialog's close button is named "Esc, close search", so its name holds the word it shows on any screen.
- The 404 page has a "Search the docs for it" button (`data-lk-search-missing`) that searches for the words of the missing address.
- "oauth", "oidc" and "social login" put "Sign in with other sites" first, and a search answer can name a section ("deploy" leads with "Choosing a deployment track").
- Inline code of 16 characters or fewer with no space (a flag, a short name) is marked `data-short` and never splits, so `--auth` can't break after its dashes. A code chip's fill is drawn on each of its lines (`data-split`, set by the script) only where the chip does split, so the paragraph keeps `text-wrap: pretty`.
- A code block with no language (plain output, an error message) is marked `data-wrap` and wraps on a phone instead of scrolling, unless it draws with box characters or `|`. Code blocks set at a line height of 1.5.
- A two-column table whose first cells are code (a glossary) is marked `data-terms` and reads as a list on a phone: each name on its own line and what it is under it at full width. It carries the explicit table roles.
- The current sidebar entry's text is wrapped in `span.lk-nav-label`, so its marker is as wide as the words.
- Escape closes the narrow-screen "On this page" box and returns focus to it. The search results list is out of the tab order (`tabindex="-1"`): the search field drives it. The search announces "Top 12 of N results" when it shows fewer than it found.
- In forced colours, the search dialog has an edge, the chosen result an outline, and the current "On this page" entry a Highlight underline.
- The docs paint a phone's browser bar the paper's colour (`theme-color`) and repaint it when the theme changes. Taps show a sun wash, pressed controls give way a pixel, and on a touch screen a section's `#` shows faintly.
- In dark, bold text and the current sidebar entry take a soft amber wash behind the lower half of the words, in the words' own ink, and every frame on a page (callouts, the pager, the contents box and players too) is drawn equally soft.
- The "On this page" column shows from 80rem; below it the contents bar takes over, so the article never narrows to about 500px.
- A search result's badge names its sidebar group ("Sign-in", "Backend") rather than its folder. The search field's rule keeps 3:1 when unfocused.
- Prose is measured in em (35.5em, 33em in plain lettering), so lines stay about 66 characters on a tablet. Phone table labels are 13px, and code chips pad less.
- On a touch screen sidebar rows, toggles, group names and the player's buttons are 44px. A player's label wraps rather than being cut off. An address in a narrow table cell wraps.
- Switching the theme back to the system's own forgets the saved choice.
- The current "On this page" entry has an ink tick at its left, like the sidebar's, instead of a wavy underline that read as a link, and its focus ring is drawn inside the entry.
- Running text in the docs is set at 88% ink, so headings, bold and code stand a step darker; article H3s are 1.6rem.
- A code block's long title wraps rather than pushing Copy off its strip, a long page title breaks inside a word rather than overflowing, and the page tools never wrap under the breadcrumb.
- On a touch screen a Copy button is at least 44px wide as well as tall.
- "Deploying a server" is now "Self-hosting a server", and its sections are H2s, so "On this page" lists them; "managed" names LeptosKit Cloud only.
- Search highlights match a typed straight apostrophe against the page's curled one, and curl it as they mark it.
- The landing footer's links stand in two even rows of five beside the lockup on wide screens.
- The landing benchmark notes are two paragraphs, one per column, instead of one paragraph split across two columns mid-sentence.
- The landing GitHub link sits last in the phone header's row of links, after a short stroke.
- The landing install copy button's name says "Copied the install command" while it shows "Copied".
- After a scroll stops during a scene's redraw, the landing stage carries on at most 0.4 of a turn, settling back when the next scene is further.
- The phone widget map's platform labels line up with the code they describe.
- On a phone the first tap on a link at the edge of the landing's row of links follows it: the row moves a link to its middle only for keyboard focus, since Chrome on Android focuses a link as it is pressed.
- A docs player no longer stops on the browser's "ResizeObserver loop" notice, which refitting a wide app could raise, and an app that keeps a width of its own is shown whole on a phone too.
- The landing stage carries a stopped scroll on only forward, only after a wheel or touch scroll, and at most 0.3 of a turn; it never moves back, and leaves keyboard, link and script scrolls alone.
- Link hovers in light use the coral text colour (5.2:1), and hovers that lay a sun wash behind coral or quiet words turn them ink.
- Dark frames, prose and callout fills mix in OKLab, so softened frames stay cream rather than pink and the warning callout isn't brown. The dark Agents card is pink, a hue apart from Native's lilac.
- A code chip in a callout takes the callout's own colour.
- Table code stays whole where the table has room (`data-whole`, measured by the docs script): whole commands first, then whole names; a table that would scroll keeps its seams. Wide tables keep their outer cells inset from the frame, and a phone card's labels are set in the body face.
- The search list says when it shows only the top 12 results, and the search's close button reads "Close" in a phone-sized window.
- Plain lettering and `prefers-contrast: more` drop the dot grid from the paper.
- Display titles track -0.01em.
- The landing's comparison lines name their unit once, its footer has ten links in two rows (`llms.txt` added), its GitHub link is plain until hovered, its platform names are 44px targets on a touch screen, the live demo says leptoskit isn't built on Leptos, and an unpinned stage from 64rem puts the widget map beside the introduction.
- The database chapter names the public type by example (`PublicUser`) instead of `Public…`.
- A stage scroll that stops inside a scene's redraw goes on to the nearer end of it, back or forward (at most a fifth of a turn), so the stage never rests half wiped.
- Bold text in the drawn face is thickened by a hair of stroke, so it reads as bold where its band is faint or absent (around code); plain lettering and more contrast use the system face's bold.
- Behind the docs' reading column a veil of paper fades the dot grid, and running text on the landing and in the docs shares one colour token (`--sk-prose`).
- The docs home title wraps instead of widening the page under wider text spacing at 320px.
- "Plain" shows beside "Aa" in the docs phone header from 390px.
- The sidebar's group buttons carry their state as `data-open` in the page; the script adds `aria-expanded`, so without script no visible list is announced as collapsed.
- The search list's last option shows all results when it shows only the top 12.
- A command in a table with only its names kept whole keeps a column wide enough for about two words a line.
- The two `**Note:**` blockquotes are callouts, and the docs home sample fits its column.
- The landing source panel is a tab stop and region only while it scrolls; its benchmark figures sit a step under the section titles; the hero's comparison link leads to them; captions and comparison lines break before a dot, which leads the next line.
- The search dialog's height follows the dynamic viewport on phones.
- LeptosKit Cloud says it is an invite-only pilot on the landing page, and its chapter opens with "Join the pilot": redeeming an invite and joining the waitlist.
- Copy buttons ("Copy", "Copy Markdown") are in the page from the first paint and only shown by the script, so showing them moves nothing.
- The phone contents bar marks the section being read with an ink tick and a wash; the search field shows the dashed focus ring.
- Wide tables keep their columns readable and scroll instead; a figure stays with its unit; box-drawn trees join; prose links clear descenders; code chips are 0.94em.
- `Site::version` shows the documented version beside the name in the footer; "Writing docs" and "Brand" move to a "Contributing" group.
- The landing hero shows its drawing after the buttons on a phone, its code sample fits a phone, its captions read as sentences, its map labels never rest half faded, and its install Copy matches the docs'.
- Copy buttons now truly hold their place before the script shows them (they outrank the base `[hidden]` rule).
- Rust samples are wrapped at 80 columns; a long name stays whole on a wide screen; table headings follow plain lettering.
- Installation ends with the next step, "Running the examples" is its own page, long paragraphs in Sign-in, Creating a project and the Platform overview are lists, and searching "signal" finds Screen state.
- Search fills a short window; tab lists are named; the landing's benchmarks have their own heading and say which figures are leptoskit's.
- Landing: opaque header, the hero's one-sentence eyebrow in sentence case, even hero spacing, a phone row of links that rests on whole links, the wordmark kept at 320px, and no dimming on press.
- Tables that missed their column by a few pixels are set tight before they scroll (a size smaller, names breaking at more seams), so at 1440 only the real matrices scroll.
- Dark: bold and the current chapter are a straight sun stroke rather than a brown wash, and the landing's feature cards keep one lightness of their own hue.
- Landing: the benchmarks are their own numbered section, the version links to its release notes, comparison lines use commas, the demo jumps land on the card, stage captions sit on their tile's fill, workflow steps stay level, and ledes are real paragraphs.
- Docs: heading "#" links are hidden on touch screens, the examples index comes first with the studios linked from their component pages, the docs-home cards follow the sidebar, searching "pricing" finds billing, and forced colours keep the contents bar and code chips outlined.
- Tables stack into cards whenever the docs column is narrow (phones, and tablets or small laptops beside the sidebar), not only on phones; long CamelCase names and settings break between their words; a two-column table too wide for a phone reads as a list; so no docs table scrolls from 320 to 1440px apart from the real matrices.
- Dark: bold and the current chapter are set in sun with no line under them, so they never read as links.
- Log output wraps at every width, file trees reach screen readers as a list, and the Brand page's logos have alt text.
- Landing: tighter code leading, platform names above the hero's devices, "Version 0.4 ↗" in the quiet link style, the stage's progress rule clear of its caption, a phone's platform names keep the devices below the header, and the tablet nav fits from 701px.
- Docs: "Overview" is now "How leptoskit works", in plain sentences; scrolling benchmark matrices keep their row names in view; file-tree notes sit under their names on phones; search finds Configuration, The database and Migrations by `leptoskit.toml`, "sqlite" and "migration"; the sidebar no longer nudges its first entry under the header; list items sit further apart; phone body text is 16px; labels that carry information are 14px; search matches and the contents bar hold up in Windows contrast themes; dark callout bold matches the rest.
- Landing: a share card for links to it, a larger hero lede, stutter defined before the figures, calmer warm feature cards in dark, a phone row of links that visibly continues past "Get started", and press feedback on every button.
- Docs: a Wrap switch on code blocks that scroll sideways, remembered for every page; Copy Markdown and View Markdown repeated in the page footer on phones; dense tables read as cards on laptops too; table cells and paragraphs avoid one-word last lines; a long code title stays whole on a 320px phone; breadcrumb separators follow each crumb; a file-tree note written over two lines wraps as one on phones; linked cards are named by their titles; "Read and write" comes straight after "Declare a table" in The database.
- Landing: platform names on the hero's devices sit at each card's left edge, card shadows no longer show the card behind, the proof introduction is shorter and sits under its eyebrow, and the native feature card says how an app runs (signed WebAssembly inside a small native app, no web view) with a link to How leptoskit works.
- Docs: the Examples page shows its players first and closes with every example in the repository; Installation says "Next" right after checking your setup; Benchmarks moves to Reference; search offers the common tasks before a word is typed and names its keys under the results; deep pages keep their breadcrumb on one line with the Markdown tools under it; quiet links (breadcrumbs, page tools) have a 3:1 underline; a note on the line under a long file name in a file tree wraps under it on phones, the Platform overview's diagram fits a phone and is labelled "diagram"; `#[…]` headings keep their `#` in the contents; `llms.txt` is set in the code face; the search button is 44px on touch screens.
- Landing: on phones the header shows Docs, Examples and GitHub whole beside "Get started", every link 44px tall; the hero's platform names start at each card's left, the cards open without overshoot and the fan fits laptops 1181 to 1280px wide; the dark sign-in and motion cards are ochre and brick red; the benchmark figures say how far ahead they are, with the others nearest first in the text's ink; a wrapped install command hangs its next lines; the stage redraws in half the scroll, so a stop from the keyboard lands on a finished scene; the live example's code says "1 idea shipped".
- Docs: a wide example player never shrinks below 80% (an app with a fixed width scrolls sideways inside its frame instead); table cards are drawn by hand like code blocks, and on laptops a dense table's cards set two values a line; every table column has a heading; "How leptoskit works" compares leptoskit with Leptos, Dioxus, Tauri, Flutter and React Native, and the landing hero's "How it compares" leads there; sidebar and contents entries keep hyphenated words whole; search snippets start on a row, not its column headings; the Wrap switch stays put when pressed; a page's lead is larger and numbered steps' numerals are coral; the pager names the part it leads into ("Next · Shipping and production"); code block heads and page tools wrap under very large text; the platform diagram's arrows stay in the drawn mono.
- Landing: the dark sign-in card is a clearer ochre; the phone nav shows the page's sections again from 480px; the demo says "· try it" only where it can count, kept on one line; the live card's button is square under its drawn frame; no stray button peeks from behind the code card.
- Docs: sidebar and contents labels keep their spaces on touch screens (round 29's whole-word spans had split them); table cards sit further apart so their drawn frames never double up; a touch player is wide enough for its toolbar, and its Web/native switch is 44px tall; code block heads stay one row on a 320px phone; a long name kept whole on a laptop breaks at its seams where it would leave a ragged line; a code chip in a page's lead matches the code blocks; phone H2s have more room above than H3s; the docs home lists its other groups and names its builder functions; forced colours mark the chosen tab and pressed switches; search opens taller and a name found in a table shows its own row.
- Docs: a new "Choosing how to deploy" page leads "Shipping and production" and answers "deploy", so a self-hoster no longer starts in the Cloud pilot's page; The database moves shared and computed columns, schema packs and account merges to pages of their own.
- Landing: one quiet meta row under the hero (the version, where things stand, "How it compares"); the phone header's "Get started" is drawn on paper beside the hero's sun button; "Aa Plain" at every width; the tablet nav's gap opens up from 701px; tabbing along the stage's platform names turns the stage; dark warm cards share the others' lightness; the dark code card's shadow is amber; the hero Copy is 44px on touch; footer links share a baseline.
- Docs: a wide example player that scrolls opens on the app's own starting edge (an Arabic app at its right) and fades at the edges with more beyond them; docs cards are linked by their titles, stretched over the card, with a focus ring clear of the frame; "Project structure" (code reuse, host projects, plugins, targets, workspaces) is its own sidebar group beside Platforms; the docs home's lede steps down on phones and its mark never widens the page; the margin rule runs to the page's foot; the pager's cards sit as far apart as the docs home's; three example screens' small text passes 4.5:1.
- Landing: Benchmarks joins the header's links, parted from the pages by a gap rather than a "|", and phones keep only the site's pages in that row; the header's "Get started" is drawn on paper at every width; the live demo's column is wide enough for its caption on one line; the hero's opening sentence is larger.
- Landing: phones get a "Sections" menu in the header (the page's five sections, and GitHub where the top row has no room), so a phone reader can jump to the benchmarks or the deploy options; where the row runs short Live demo gives way rather than Benchmarks; on short laptops, tablets and phones the hero closes up so "Get started" and the install line are in the first screen; the live demo's caption sits right above its card; LeptosKit Cloud says who runs it.
- Docs: bold is a hair lighter (and butter rather than full sun in dark), so it never outweighs a heading; the search field's focus ring is ink; the docs home's second button is "How leptoskit works"; native platforms are "In development"; 48 code lines that scrolled their block by a few pixels are rewrapped; tablet text is 17px and the sidebar narrows just past the drawer; file-tree notes are quiet at every width; drawer rows, code tabs and the landing's platform names are 44px on touch; the phone header's name stands aside whole under wide text spacing; players in a gallery stand further apart, and Field opens on a Today screen with something on it; the gallery apps' secondary text is darker; Windows uses Consolas, not Courier New, while the drawn mono loads.
- Landing: the "Sections" menu now serves every width under 1000px and the header takes two rows up to 1365px, so no section ever drops out of reach; a dashed rule parts the pages from the sections; the hero's code card no longer wraps its longest line; the demo's "See app screens drawn by AppKit" is a button; the hero's last link says "Not Leptos, not a web view"; the footer says the site is a leptoskit app; phone stage sketches size to their cards; phone section titles stay a step under the hero.
- Docs: bold no longer leaves one word on a paragraph's last line; the open sidebar part has room under it, and mid-width sidebars use slightly smaller type so most names keep one line; long page ledes are split so the lede is one or two sentences; the docs home's counter player is called "Counter" as on the examples page.
- Docs: Sharing the RPC and Real-time screens are now short task pages with eleven child pages (queries and mutations, generated clients, live updates, the wire, Axum routers; paging, streams, signing in, offline, limits, channels); the phone contents list closes as soon as focus leaves it, keeping the next control in view; the contents mark the last sections at a page's foot; dark callouts colour their bold by kind; nothing fades during a theme switch; the search Close button is named "Close search".
- Landing: the Sections menu closes when focus moves past it; the live demo's panes end together; the widget map's labels pair up; benchmark figures and the deploy titles stay under the section titles on phones; the stage title fits short laptops.
- Landing: the theme switch stays in the header's sticky row from 701px, and the Sections menu also holds "Plain lettering" (and, on a phone, the theme), so both are in reach after the top row scrolls away; the menu serves every width under 1060px; the phone row of links wraps under wider text spacing; the hero says "Built with leptoskit ↗"; the demo's links fit one line; warm feature cards in dark are lighter and greyer; touch targets for the stage's platform names and the ownership links.
- Docs: Configuration moves to Reference and "Interaction and accessibility" joins Building UI, so Start here is the happy path; the platform overview links each platform and lists its pages first; the docs home's card titles are headings (`<Card level="3">`); the sidebar's group names hold one line from 865px; the contents column is wider on large screens; the search field keeps room at 320px; list and table links are finger-high on touch screens.
- Landing: focus on a phone's theme button brings the header back (a round 35 regression); the hero's meta line breaks only between whole phrases and says "This site is a leptoskit app ↗"; longer notes are set in the prose ink at 16px; HarmonyOS's world is aqua; the dark sign-in and motion cards are paper with a trace of their hue; the hero's Copy flashes mint; features sit two to a row below 1180px; on phones the platform names sit above the scenes.
- Docs: Creating a project keeps to the happy path (per-platform files and dependencies move to Code reuse across platforms, `wasm-bindgen` pinning to Applications in one workspace); the sidebar's first entry is "Docs home"; the page behind search holds still; dense-table cards keep one column edge; page leads take a shorter measure, and a smaller size on phones.
- Landing: the hero's meta line wraps as whole phrases with no line starting or ending on a dot, and its status wraps inside itself on a 320px phone instead of clipping; in dark each feature card's label takes its card's hue; the Motion card points to the animations guide that runs on every platform.
- Docs: links in running text have a straight underline at rest and take the wave on hover; plain lettering reaches section headings and callout, card and pager titles; the motion chapters say which platforms they cover and point to each other; the docs home and overview call Cloud an invite-only pilot; the site admin chapter moves to Shipping and production; wide example captions keep a readable line; at 1440px the reading column fits 80-column code again.
- Landing: the hero ends in two short rows, the links on (how it compares, this site's source) and then the facts (version, licence, status), with straight underlines at rest; with plain lettering the step, feature and deploy card titles take the system face's bold.
- Docs: the docs home leads with a card for every group, then the three-step start; quiet links (breadcrumbs, page tools) have straight underlines at rest; the search backdrop now dims the scrollbar gutter too; the Cloud quickstart's note is a callout, and callout text fills its frame; shell commands wrap on phones; the phone contents list draws its focus ring inside; a failed copy says so; the search close button's name includes "esc".
- Landing: the hero's links now offer "Try it in your browser →" (the playground), and the footer's tagline links the site's own source; the menu's lettering and theme switches follow the header's state however it changes; on the pinned stage Page Down, Page Up and Space step one platform at a time; in dark the frames are drawn at the docs' strength, the warm feature cards hold more of their hue, the fan's web button is amber, and the fan's offset blocks no longer darken where they overlap.
- Docs: a box-and-arrow diagram reaches a screen reader as a list of its steps; a pressed Wrap shows an ink bar as well as its fill; a shell comment wraps whole onto its own line on phones; the docs home shows its group cards as a two-column list of titles on phones, so the three-step start comes sooner; the drawer slides closed as it opens; the web motion chapter's title is "Scroll and entrance motion"; the MCP chapter's heading says "Interactive MCP Apps".
- Landing: from 701px both display switches, plain lettering and the theme, sit together in the header's sticky row before "Get started", and the Sections menu serves widths under 1152px; a hovered header link draws a quiet stroke, so only the current section is coral; the platform names fit two rows on a 320px phone; the fan's terminal button is readable; "Platform details" and "Platform status" open the platforms page at its status table; figures such as "108 ms" no longer gap after the "1".
- Docs: running text uses proportional figures (the sketch subset gains `pnum` and `tnum`, with a narrower "1"), while code and right-aligned table columns stay tabular; the search backdrop now dims the scrollbar gutter; search treats very common words ("add", "use") as optional beside a rarer one and drops the ellipsis after a full stop or the comma before it; the docs home's phone cards fit at 320px; touch screens hide the search shortcut hint; cards and the pager set down flat when pressed; Installation says when the WebAssembly target needs adding by hand.
- Landing: the hero's second action is "Try it in your browser →" (the playground), and "See it on every platform ↓" joins the comparison link, both with the page's wavy arrow-link line; sections on a phone are at least 80px apart; the header rule sits at the docs' insets; the Sections menu is a named group.
- Docs: with Wrap on, a wrapped code line hangs under the line it continues (each source line is now its own span); the search ranks a page named in the plural ("Passkeys") for the singular, and "router" and "notification" lead to File routes and Notifications; a player that scrolls sideways dims rather than fades its edges and says so in its bar; leads take a 1.5 leading and pager titles balance their lines; forced-colour themes get the plain faces, and the plain-lettering switch steps aside wherever the system already sets them; Installation's binaryen note and Creating a project's HarmonyOS note are callouts.
- Docs: `Site::footer_link` adds a link to every page's footer after "Docs home" (the leptoskit site adds the Playground); stacked table rows sit on the cards' paper rather than the code fill; the phone's "On this page" bar is a strip ruled above and below rather than a framed box; frames keep closed corners at any height; wrapped code lines carry a thin mark in their hang, and phone shell blocks wrap the same way; search corrects two typos from five letters ("pasky" finds Passkeys); inline code chips have a little more room at their sides; a lone last card on the docs home spans its row; accessibility and localization have a sidebar group of their own; body text stays 17px beside the sidebar on tablets.
- Landing: "Try it in your browser" is a paper button beside "Get started"; section eyebrows drop their numbers; the platform scenes are a list for screen readers; links that leave the site say so in their names; the live demo's two panes share one inset; the workflow steps stack on tablets; the closing title stays above the section titles on phones; the page's title says what leptoskit is.
- Landing: the platform stage's styles reach its scenes again (they stopped matching when the scenes became a list), with a test that every child rule in the landing styles matches the page; the live demo gives the code more of the board; the footer's tagline wraps between phrases under wider text spacing; the phone hero's two buttons share one width, and the Sections menu closes once the page scrolls on; notes and card text share the docs' prose leading.
- Docs: a frame's side edges meet the top and bottom rules at the corners instead of crossing them; "On this page" indents its level-3 entries; accessibility is a sidebar group of its own, with a card on the docs home; the docs home's lede takes a lead's 1.5 leading.
- Landing: the live demo's two panes are even halves and its Rust source is set in the docs' token colours; under larger text the header's name, then the switch's "Plain", give way instead of overlapping, and the theme button stops growing at 44px; the footer marks the links that leave the site; the Sections menu ends on the page gutter; the hero's underline is as long as its last line; the playground links back to the site and on into the docs.
- Docs: under larger text the header's icons and mark stop growing at a finger's size, so the mark no longer slides under the search button; the phone contents strip is ruled only below; secondary text is a step darker in the light theme (6.4:1); example captions are body size; the drawer and footer mark external links; the mono subset gains ≤ ≥ ≠ ▲ ▼, which the sketch face borrows; plain lettering names system faces before `system-ui`; "How it compares" is a real table; search finds the comparison for "Leptos", "Tauri" and "web view".
- Landing: the live demo's source keeps each line whole on a phone; the closing title's first line holds one line on a phone; the stage's description shows on laptops and tall tablets wherever it fits; on a tablet the widget map is as wide as its content, its labels over their columns; the demo card's words and button sit together; the phone hero's buttons span the column up to 480px.
- Docs: a phone page's lead is a clear step above the body (18px at a 1.55 leading); the breadcrumb and level-3 contents entries are 15px; a split code chip in a table carries one fill across its break; under 200% text a short name in a table card breaks instead of spilling; chips are measured again when the lettering changes; the page footer sits closer to the page; slash-joined words in the platform pages are written as lists.
- Playground: the preview says what will appear before the first run; the run button reads "Run ▶"; the title is a step smaller so the editor starts in the first screen.
- Landing: the hero's status names browser extensions beside the web as in production; Page Down into the platform stage stops on the first platform, and Page Up from below it on the last; the footer's columns keep one gap; light words on dark paper are smoothed as in the docs; "relay-backed" no longer breaks at its hyphen.
- Docs: "Where each platform stands" opens with what is in production, in development and experimental, and the shared feature list follows the tables; sessions, table rules and testing have pages of their own under Sign-in; a long breadcrumb title wraps instead of running off a 320px page; flags such as `--check` no longer split at their dashes on the narrowest phones; the RPC and platform diagrams fit a 320px phone, and a route beside a file in a tree sits under its name there; the header is solid paper and its mark stands over the sidebar; keycaps are at least 13px; the source link and nested sidebar toggles say where they lead; the home page's buttons end in arrows.
- Docs: a diagram's text alternative reads whole steps, with what passes between them ("Passes on: …") and its branches as nested lists; the docs home's buttons are the landing's size, full width on a phone, with their arrows no longer touching the words; "Edit this page" says it leaves the site; the sidebar keeps its place and shows the current chapter from the first frame of a page.
- Landing: the hero's status comes first in its facts row, so it holds one line on a laptop; a platform's caption in dark sits on a plate that fades into the scene instead of a box.
- Examples: the Field app and the router's sheets and modals set light text on their dark ground, so the app reads in dark.
- Docs: a long name in a phone's table breaks at its underscores, never inside a word (a name of 24 characters or more may break after any `_`, and a table keeps its names whole only where they fit their cells); each embedded example starts with a link past it for keyboard readers; only the sidebar group holding the current page is coral; the phone contents bar gives a long section name a second line; a search result's badge no longer repeats its page's name; the search key hint is drawn in the field's quiet ink; home links are 44px tall on touch screens.
- Landing: on a phone each card of the hero's fan names its platform down its visible strip, whole; the dark hero's code card sits on the sun; the hero's status and its version and licence are separate lines; the stacked live demo and deploy boards are framed edge by edge; the benchmarks' introduction sits under its title on wide screens.
- Playground: full Skribble design-system parity with the landing page and docs — shared header (Docs, Examples, `Aa Plain`, sun/moon theme icon, `Get started →`) with clean 2-row phone and 1-row landscape layouts, shared footer (Docs, Examples, Releases, GitHub, Report an issue, `llms.txt`), 4-edge rough-framed editor (`33rem` desktop height, mobile `white-space: pre` at `0.8125rem`) and matched-height preview pane, sun primary `Run ▶` button with `aria-keyshortcuts`, starter switcher with `Custom` modified state, AAA `prefers-contrast: more` and `forced-colors` support, 200% text-only zoom stacking, and No-JS guidance.
- Docs: full-width `0..600` horizontal `rule` strokes close 8px corner gaps on wide boards; `-webkit-mask` parity and a single-layer `.lk-toc-mobile::after` mask restore identical rough frames and mobile TOC rules across Chromium, WebKit, and Firefox; `<Play>` frames serve `img-src 'self' data:` and CORS headers so embedded examples load cleanly in WebKit; pre-paint 200% text-only zoom drawer layout (`rootFs > 17`), animation-gated drawer transitions, and rAF-wrapped `ResizeObserver`s eliminate zoom overflow, ghost drawer slides, and WebKit observer loops; progressive `<p data-lk-part>` sidebar headings upgraded pre-paint in `sidebar.js` remove dead `<noscript>` button tab stops; `fitBrand` observers prevent brand truncation under WCAG 1.4.12 text spacing; Brand swatches (`#34283f`/`#fffaf0`) and 2×2 rough-framed logo tiles, smart quotes in alerts and components, tightened leads, direct `/play/` search result and same-origin prose rewrite, AAA high-contrast heading weights, and HTTP 404 serving.
- Landing: AAA `prefers-contrast: more` and `forced-colors` contrast, hover-capability guards, 44×44 touch targets on `#ticker-skip` and `#brand`, horizontal coarse `#nav-lettering`, clean `nojs_390` navigation, `667×375` landscape single-row header keeping `Docs`, `Examples`, and `Sections` visible, and tight `390px`/`320px` spacing.

#### Remove `rstml` and `leptoskit::view!` in favor of builders

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1168](https://github.com/leptoskit/leptoskit/pull/1168)

- Removes `rstml`, `proc-macro2-diagnostics`, and the `leptoskit::view!` markup macro from `leptoskit_macros`, `leptoskit`, `leptoskit_fmt`, `leptoskit_lint`, and `leptoskit_docs`.
- Converts all workspace examples, tests, playground starters, and documentation snippets to typed uppercase builder calls (`View()`, `Text(…)`, `Button(…)`, `#[component]`, `#[derive(Props)]`, and `#[slot]`).
- Simplifies `leptoskit_fmt` to delegate directly to parallel cached `rustfmt` with no markup parser.
- Defaults `[lint] markup` in `leptoskit_config` to `"builder"` and replaces `rstml` in `leptoskit_lint` with a lightweight `proc_macro2` root-tag check.

- **Document LKW v1 wire transport and WASM codec benchmarks.** Document simultaneous JSON and LKW v1 columnar binary wire negotiation (`[rpc].transports`, `[rpc].default_transport`, compression modes, per-client SDK selection, and platform behavior) in the RPC wire reference, the Sharing the RPC guide, and `skills/leptoskit/SKILL.md`. Also add the `#![no_std]` universal Rust WASM fallback codec (`benchmarks/wire_wasm/`, ~28.3 KiB brotli / ~32.8 KiB gzip / ~88 KiB raw) and the comparative wire format benchmark suite (`benchmarks/wire/`) comparing LKW v1 against JSON, JSON+Gzip, Protobuf, rkyv, Postcard, Bincode, MessagePack, and CBOR. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1398](https://github.com/leptoskit/leptoskit/pull/1398)

### Fixes

- **Remove unused code-style switcher assets from docs.** Drop the retired `view!`/builder code-style toggle from `leptoskit_docs` site JavaScript and stylesheet assets now that docs standardize on builder syntax. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1310](https://github.com/leptoskit/leptoskit/pull/1310)

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### CanvistEditor: a place for a canvist text editor

_Owner:_ Ifiok Jr. · _Introduced in:_ [5c71502](https://github.com/leptoskit/leptoskit/commit/5c71502b830239c1bcbf9301497142aa2003aa9a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`CanvistEditor(id)` is a new element, with its own `NativeKind::CanvistEditor`, that marks where a [canvist](https://github.com/canvist/canvist) text editor shows. The app owns the editor through a state handle and gives the element the handle's id, so the document never travels through props. `placeholder`, `read_only`, and an accessible label work as on a `TextArea`, and the element must have a name like any text field.

This change adds only the place. On the web the element renders an empty `<div data-lk-canvist-editor="id">` that the editor's host looks for, and a server-rendered page names the browser's own editor on it when it hydrates; the host is the experimental, unpublished `leptoskit_canvist` crate, and the `leptoskit` component that joins the two comes next. macOS, iOS, Android, Linux, and Windows show an empty view, the terminal a dim block, and the watch surfaces refuse the element. The Swift and Kotlin renderers that generated apps use show an empty view too; the Swift ones used to stop on a kind they did not know.

The wire name is `canvist_editor`, appended last in the wire kind table, so existing codes keep their meaning.

- **Generate llms.txt, llms-full.txt, and Markdown chapters.** `leptoskit_docs::Site::build` now emits `llms.txt` (structured chapter index), `llms-full.txt` (concatenated single-file reference), and cleaned `.md` chapter copies beside each HTML page. The site packager and Axum router expose `/llms.txt` and `/llms-full.txt` at the domain root as well as under `/docs/`, and `skills/leptoskit` now ships a `references/platforms.md` catalog for coding agents. _Owner:_ Ifiok Jr. · _Introduced in:_ [42d6745](https://github.com/leptoskit/leptoskit/commit/42d6745bd392ec5ba225794fc9fbd8f7ca2c434f) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### TextArea: a field for several lines of text

_Owner:_ Ifiok Jr. · _Introduced in:_ [ce9d470](https://github.com/leptoskit/leptoskit/commit/ce9d470863cd327cdd87a36a12738c0fd356986c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`TextArea()` is a new component, with its own `NativeKind::TextArea`, for notes, comments and messages. Enter adds a line instead of submitting, long lines wrap, and the field scrolls its own content. It is controlled like `TextInput`: `on_change` receives the proposed text with lines separated by `\n`, and `placeholder`, `read_only`, `max_length`, `capitalize`, `autocorrect` and `autocomplete` apply. It never raises `Submit`.

The web renders a `<textarea>`; macOS an `NSTextView` in an `NSScrollView`; iOS a `UITextView`; Android a multi-line `EditText`; Linux a `gtk::TextView` in a `gtk::ScrolledWindow`; Windows a multi-line `EDIT` control; the terminal a wrapping editor with line-wise arrow keys. The Swift and Kotlin renderers that generated apps use draw it too. GTK and Windows show no placeholder, and HarmonyOS and the watch surfaces do not draw the component.

`aria_multiline(true)` on a `TextInput` or `PasswordInput` now fails validation, because a single-line field that calls itself multi-line misreports itself to assistive technology. Use `TextArea` instead.

### Fixes

- **Social images accept absolute URLs.** `Site::social_image` uses an absolute URL as it is instead of joining it onto the site's address, so a docs site can serve its social card from object storage. A relative path still joins the site URL as before. The leptoskit docs host their social card on Backblaze, which keeps the image out of the repository. _Owner:_ Ifiok Jr. · _Introduced in:_ [8f27e1f](https://github.com/leptoskit/leptoskit/commit/8f27e1f4cb00fc54c8b749d537b3bf8a31bd535d) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Modal and Popover show content above the screen

_Owner:_ Ifiok Jr. · _Introduced in:_ [08a70cb](https://github.com/leptoskit/leptoskit/commit/08a70cb0dbd8a153b2b8eb285099920fb6d2252c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`Modal(open)` blocks the screen until it is answered, and `Popover(anchor, open)` hangs from the element with that `id`. Both stay in the tree while closed. `.on_dismiss(...)` hears Escape and a press outside as a request to close, and the overlay closes when the next build says so. `.initial_focus(id)` names what takes focus on opening, and `.placement(Placement::BelowEnd)` picks a popover's side. In `view!` they are `<Modal open=…>` and `<Popover anchor=… open=…>`.

On the web a `Modal` is a `<dialog>` opened with `showModal()` and a `Popover` uses the `popover` attribute, so the browser supplies the top layer, the inert page, the focus trap and focus restore. The terminal draws overlays last, keeps Tab inside an open modal, and gives focus back on close.

macOS, iOS, Android, Linux and Windows draw an overlay as a layer in the right place for now. Nothing asks to dismiss it there, focus is not moved or kept inside, and a parent that clips or scrolls cuts it off.

For backend authors: `NativeKind` gains `Modal` and `Popover`, `NativeEvent` gains `Dismiss`, and `NativeProps` gains `overlay`. A backend that returns `true` from the new `NativeBackend::presents_overlays` is told the real kinds and given open overlays' frames in viewport coordinates. Every other backend is given a `View` with a frame relative to its parent. The guest event ABI gains kind 9 (dismiss), and the bridge event codes gain 10.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_docs: documentation sites

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_docs` turns Markdown with leptos components into a static site with navigation, search, highlighting, and checked links.

The leptoskit book is built with it, and apps can use the same generator for their own docs. It is MDX-shaped but Rust-native: components are leptos components, and mistakes fail the build with a location.

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
