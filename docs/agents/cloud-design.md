# Cloud design direction

Design direction for the LeptosKit Cloud console: the leptoskit app in `crates/leptoskit_cloud_app` where a developer signs up, ships an app, and runs it. It replaces the hosted pilot's console (`crates/leptoskit_app/src/screen.rs`) in spirit. The product, its vocabulary and its API come from the cloud architecture contract (the planning note the foundation slice adds as `docs/agents/cloud.md`); section numbers like "contract §6" refer to it. The design language is the one leptoskit's website, docs, DevTools and admin share ([design-language.md](design-language.md)); §4 says how the console's tokens map onto it.

Everything here is buildable from leptoskit components compiled to Wasm and run as the same tree in the iOS and Android cloud apps. There is no hand-written JavaScript. Where the design needs something leptoskit can't do yet, §19 lists it as a gap with the feature it asks for; nothing below works around a gap silently.

## 1. Concept: you sign the sheet, the cloud stamps it

Every hosting console has a deploy button, a log, a cost page and an audit trail, each on its own screen. LeptosKit Cloud folds them into one object people can hold in their head: **the release sheet**.

A release sheet is a sheet of paper that says what will ship where, what it costs, and what it can't do, with a line at the bottom for your signature. You sign it to ship. Then each place it ships to **stamps** it as the release lands: `BUILT`, `MIGRATED`, `LIVE`, `IN REVIEW`. A failed release is stamped `FAILED` on the line that failed, with the reason and the fix written beside it. A release headed for the Solana dApp Store also needs a **seal**: your publisher wallet signs it, because the store asks for that and the cloud never holds your wallet.

The sheet is the deploy button, the cost estimate, the timeline, and the audit log at once:

- **Before you sign**, it's the plan: one line per target (server, each service, migrations, web assets, the over-the-air update for each platform, each store), with the monthly cost and the honest fine print ("A rollback won't undo migration 0007").
- **While it ships**, it's the timeline: the stage rail across the top moves through `queued → building → migrating → rolling out → live`, and each line gets its stamp as its target lands.
- **Afterwards**, it's the record: who signed, from where (the web, a terminal, a CI token), and every stamp with its time. Rolling back is signing a new sheet whose source is an old one.

This is the contract's "one release, many targets" made visible. Nobody else draws a server deploy, an over-the-air update and three store submissions as one thing with one signature; here it's the only thing you ever look at.

### Why a signature

- **It's the one human act in a release, so the console draws it as one.** Pressing "Deploy" feels like nothing; signing feels like you meant it. The signature is your name, written in the brand's hand face in pen-blue ink, with where it came from: "Signed off by Ana Lima, from the terminal on ana-mbp". A release from CI is signed by its token ("Signed off by token `ci-deploy`, GitHub Actions"), so the record is honest about who, or what, decided.
- **It's the same act as the wallet seal.** Most releases are signed off with your name. A dApp Store release is also sealed with your key. Teaching "sign here" on every ordinary release makes the one cryptographic signature in the product feel natural instead of alarming.
- **It's how people already think about shipping.** "Who signed off on this?" is a question every team asks after a bad release. The sheet answers it without a separate audit page.

The first screen of the product teaches it: the sign-up card is a sheet, and the place you sign up is its signature line (§7).

### Workings: every card about running machinery has a back

The admin's signature, **Workings**, carries over as the family resemblance: every card about running machinery (a project, an environment, what's running, its scale, its app users) has the same small mint tab (the logo's mint piece tilted −12° and the word `Workings`); a card that holds a form or a list of organisations has none, since nothing runs behind it, and `W` and `Shift+W` do what they do in the admin. What changes is the room behind the door. In the admin the tab opens a drawer beside the card. In the cloud **the card turns over**: its back is the ink underside, in the same place and at the same size, showing the machinery that card is made of.

| Card (front)       | Its back                                                                                      |
| ------------------ | --------------------------------------------------------------------------------------------- |
| Now running        | The Deployment, its ReplicaSet and pods: names, images by digest, ages, restarts              |
| A topology node    | That process's Deployment, Service, HTTPScaledObject (sleep), NetworkPolicy and ResourceQuota |
| This month's cost  | (Planned overview card; Billing's cards have none.) The arithmetic: size × hours × price      |
| A domain           | The custom hostname, its certificate, the route object, and the last DNS answer the cloud saw |
| The database       | The CloudNativePG cluster or shared database and role, the backup schedule object, WAL target |
| A release sheet    | Five stations (§9.6): Declare, Build, Spec, Apply, Cost                                       |
| A store connection | The credential names in the vault, their versions and who set them, and the last check's call |

Why turn the card over instead of opening a drawer:

1. **It works on a phone.** A drawer beside a card has nowhere to go at 400px; the admin falls back to a bottom sheet, which leptoskit can't present accessibly yet (no focus scope, §19). A card that turns over in place needs no overlay, no focus trap, and no second layout.
2. **The front and back are the same thing.** The pods are on the back of "Now running" because they _are_ what's serving. Spatial memory does the teaching: people learn that the cost card's back is arithmetic and the domain card's back is DNS without reading a label.
3. **It stays the family's idea.** Mint still means "this opens how it works", the underside is still ink in both themes, the stations still read top to bottom on a mint rail. Someone who uses the admin and the cloud learns one gesture.

A back is an index card, not a document: it's the size of the front and shows the three to six things that matter, with **All workings →** to the full view (§9.6). The release sheet is the exception: it's a page, so its back is a page.

**Turn everything over.** `Shift+W`, or **Show workings** in the account menu, turns every card on the screen over in a 40ms stagger, and the overview becomes the underside of your app: Deployments, Services, scalers, certificates and prices in the places their cards were. It's the X-ray the admin's Workings mode is, as one gesture. Press it again to turn everything back.

### Alternatives considered and rejected

1. **The topology as the whole console** ("the map is the menu": you navigate by pressing the drawing of your app). It's visual, but Railway's project canvas already owns it, it's a pan-and-zoom surface on a phone, and leptoskit has no pan gesture on the web or in the generated iOS and Android apps yet. The drawing stays as one card on the overview (§10), and pressing its nodes navigates; it isn't the navigation.
2. **Budget-first scaling** (you set what you'll pay; the cloud picks the size and replicas). Appealing for hobbyists, but price-to-shape is many-to-one ($10 buys an always-on `s` or a sleeping `m` that autoscales), so the cloud would have to choose behaviour for you, which is the opposite of showing your workings. What survives: every size option shows its price under it, the price total updates as you press, and the spend cap is set in money (§11).
3. **A split-flap departures board** for releases and targets. Familiar from status pages, low density, and its per-character animation wouldn't run in native apps (motion is web-only today). The sheet's stamps carry the same "landed / delayed / cancelled" information with more room for the reason.
4. **The leptoskit mark assembling as deploy progress** (build is the first coral box, migrate the second, rollout lands the mint piece). On-brand, but the admin reserves the assembling mark as the product's one celebration (finishing the Learn tracks); spending it on every deploy cheapens both. The cloud's one celebration is the first `LIVE` stamp on your first release.

### Where the cloud sits between the public site and the admin

The public site and docs are Skribble ink: drawn lettering for headings and body, rough frames, hatching. The console is the shared language's **Working register** (`design-language.md`): hairlines, ink and mono for data, coral for links and marks, mint for machinery, and motion only for a change of state. It keeps **the admin's layout and calm** but is **written in the site's hand**: Skribble Noto is the console's one reading face, for body, headings, buttons, fields and navigation, so the step from the landing page to the console never feels like a different company. Three things build on that:

1. **The first-run screens borrow the site's voice.** Sign-in, `/welcome`, an organisation with no projects and, planned, the first deploy set their headings at display size (`DISPLAY`); New project is a working page and uses the page title.
2. **The release sheet is paper** (planned). It's the one surface drawn as an object: warmer sheet colour, ruled lines, a coral margin rule, the hard offset block under it, a signature in pen, and stamps. Everything around it is calm.
3. **Machines write in mono.** Code, commands, logs, identifiers, prices and quantities, capitals group labels and stamps are Skribble Mono: still drawn, but every figure lines up. A person's mark (a signature) is the text face in pen-blue ink.

Status, prices and logs never borrow the site's playfulness. The fun is in the sheet, the stamps and the turn-over, not in the chrome.

## 2. Pushback on the brief

- **No command palette.** ⌘K is in every console, so it wouldn't set LeptosKit Cloud apart, and it needs an overlay with a focus trap that leptoskit can't present accessibly yet (§19). The cloud has few screens per project, every screen is a URL, the rail lists every project, and the CLI is the power user's palette: every action shows its `lk cloud …` command on its back. The rail's project filter, once there are more than three projects, covers "go to". There is no `/` shortcut for it, as the shared language rules out bare-key shortcuts (§3 Keys).
- **Five sign-in methods of equal weight is a wall of logos.** Developers deploying an app mostly have GitHub, and GitHub is also what makes "Import from GitHub" one press later. So: **Continue with GitHub** first, **Email me a code** second, and passkey, Google and Solana wallet as a quiet row. A passkey becomes the first choice for returning people who added one. The wallet button appears only where a wallet is installed (it can't work otherwise), and the wallet's real job, sealing dApp Store releases, is in Stores, where it matters (§13.6).
- **"Import from GitHub" is the biggest of the three new-project paths and has no operations in the contract** (no GitHub App installation, no repository list, no way to read a repository's `leptoskit.toml` before deploying). It's designed below so the page has a place for it, but it should ship after the starter and terminal paths, which the contract already supports (§20 lists the operations it needs).
- **A ticking "live" cost meter is alarming and dishonest.** Usage is sampled (contract §7, `sample_usage`), not streamed, so a counter ticking every second would invent precision the samples don't have. The meter shows "so far this month" and a forecast, says when it was last updated ("3 min ago"), and changes when a sample arrives. It's never red unless the forecast crosses your cap.
- **"Usage by meter" as a page of charts is generic.** Usage is shown as a **receipt**: one line per meter with quantity, unit price and amount, the included credit, and the total. One chart survives: spend so far against the cap, with the forecast dashed (§14.4).
- **Organisations are invisible to one person.** Sign-up creates a personal organisation silently. The organisation switcher, roles and members appear when there's a second organisation or a second member, not before.
- **Scale changes in the console fight "one file".** Contract §5 puts size, replicas and sleep in `leptoskit.toml`. If the console changes them, the next `lk deploy` from the file changes them back. The design doesn't hide that: a console change is shown as **differs from `leptoskit.toml`** with the TOML to paste, and the next release sheet has a line for any scale it will reset (§11). Whether the console should be allowed to change scale at all is open question 1 (§22).
- **Request metrics aren't in the API.** The contract has logs and usage but no operation for request rate, latency or errors, so the overview's health card shows what the runtime reports (ready replicas, restarts, sleeps, wake times, out-of-memory kills) and leaves request charts to the app's own admin. Adding a metrics operation is listed in §20, not designed around.
- **Operator views stay plain.** They're for a handful of people; they get tables and the same components, and no stamps beyond status words.

## 3. Information architecture

### Routes

The cloud runs at `https://cloud.leptoskit.dev` by default (contract §5's `url`; a self-hosted cloud has its own). Every screen is a typed route in the file router, so the web and both native apps share the paths, and a push notification or a link from the CLI opens the exact screen. Organisation and project slugs are path segments, like GitHub's.

| Route                                                          | Screen                                                                                      | Section |
| -------------------------------------------------------------- | ------------------------------------------------------------------------------------------- | ------- |
| `/sign-in`, `/sign-in?next=<path>`                             | Sign in or sign up (one screen)                                                             | §7.1    |
| `/sign-in/email?to=<address>`                                  | Enter the emailed code                                                                      | §7.2    |
| `/device`, `/device?user_code=WDJB-MJHT`                       | Approve a terminal (`lk cloud login`)                                                       | §7.4    |
| `/welcome`                                                     | The first thirty seconds, once                                                              | §7.3    |
| `/organizations/join?invitation=<token>`                       | Accept an invitation                                                                        | §14.2   |
| `/organizations/setup?setup=<token>`                           | An organisation's IT admin sets up single sign-on and directory sync                        | §14.2   |
| `/invitations`, `?code=lki_…`                                  | Redeem a cloud invite, or join the waitlist (invite-only clouds)                            | §7.5    |
| `/todo`                                                        | Everything waiting on you, across organisations                                             | §13.5   |
| `/account`                                                     | Your username, addresses, connected accounts, passkeys, two-step, devices, activity         | §14.5   |
| `/organizations`                                               | Your organisations; create one                                                              | §14.1   |
| `/<org>`                                                       | Projects                                                                                    | §10.1   |
| `/<org>/new`, `?path=terminal\|starter\|github`                | New project                                                                                 | §8      |
| `/<org>/new/github`                                            | Import: pick a repository                                                                   | §8.3    |
| `/<org>/<project>`, `?env=<env>`                               | Project overview                                                                            | §10.2   |
| `/<org>/<project>/<env>`                                       | An environment: what its cluster reports, its scale, and its sections                       | §10.2   |
| `/<org>/<project>/releases`, `?env=<env>&failed=true`          | Release history                                                                             | §9.8    |
| `/<org>/<project>/<env>/<n>`, `?log=events\|build\|runtime`    | Release sheet `n` in an environment                                                         | §9      |
| `/<org>/<project>/<env>/ship`, `?from=<n>` or `?again=<n>`     | A draft sheet: roll back to `n`, or ship the source of `n` again                            | §9.5    |
| `/<org>/<project>/<env>/logs`, `?process=&since=&q=`           | Runtime logs                                                                                | §9.7    |
| `/<org>/<project>/<env>/scale`                                 | Scale and cost                                                                              | §11     |
| `/<org>/<project>/<env>/variables`                             | Variables and secrets                                                                       | §12.1   |
| `/<org>/<project>/<env>/domains`, `…/domains/<hostname>`       | Domains, and one domain's DNS                                                               | §12.2   |
| `/<org>/<project>/<env>/database`                              | Database and backups                                                                        | §12.3   |
| `/<org>/<project>/stores`, `…/stores/<store>`                  | Stores; connect and check one                                                               | §13     |
| `/<org>/<project>/publish`                                     | A draft sheet for store releases                                                            | §13.3   |
| `/<org>/<project>/sign/<request>`                              | Seal a release with your wallet                                                             | §13.6   |
| `/<org>/<project>/settings`                                    | Who works on it, moving it to another organisation; name, environments, delete              | §12.4   |
| `/<org>/settings/organization`, `/tokens`, `/billing`          | Organisation                                                                                | §14     |
| `/operator`, `/operator/clusters/<id>`, `/workers`, `/pairing` | Operator (operator role only): invites, the waitlist and plan grants on `/operator`         | §15     |
| any route + `?workings=<card>`                                 | The same screen with that card's full workings open (the right column, or a page on phones) | §9.6    |

Turning a card over is local state and isn't in the URL; it's a glance. **All workings →** is a link (`?workings=<card>`), so "look at this" can be sent to a teammate.

The paths add reserved words the contract's slug rules don't have yet (§20): organisation slugs can't be `sign-in`, `device`, `welcome`, `invitations`, `todo`, `account`, `organizations`, `operator` or `review`; project slugs can't be `new` or `settings`; environment names can't be `releases`, `stores`, `publish`, `sign`, `settings`, `ship` or `logs`.

### Navigation

**As built (December 2026).** The sketches below are the design; the console builds less of it so far. From 768px (`md`) there is a top bar (`TOP_BAR`, 48px, 56px from `md`) and a rail (`RAIL`, `w-56`, `w-60` from `lg`) with the organisation, Your organisations, Projects and its projects, New project, then ORGANISATION (Billing, Settings) and THIS CLOUD (Operator, for operators). No width shows the rail as bare icons. Below 768px there is no rail. Under 640px the top bar keeps the one crumb above the page, up to three lines (on a phone it's the way up, never the page's own heading again). From 640 to 767px the bar is a phone's (the tab bar has Billing, Account's More has Docs, so the plan chip and Docs wait for the rail at 768px) with the trail in its room: on an organisation's and a project's pages the whole trail, each crumb up to two lines: the organisation's keeps whole, leaving the project at least 11rem, so the "/" follows its last word and the project's name wraps instead; on an environment's pages the project and the environment, as a phone's bar leaves the organisation out, so neither name is cut. The same holds to 1279px, beside the plan chip, Docs and the avatar (the rail names the organisation there, whole: the rail's names take up to three lines, never an ellipsis, `[data-testid=rail-words]`), and a wrapped crumb sets every crumb on its first line, 10px down, the bar growing to fit, with the mark, the chip and the switches level with that first line (the bar's items keep to its top, 2px down, 6px from 768px, so a one-line bar is still centred). From 1280px the trail is whole on one line, the organisation's giving way first. The environment's crumb keeps whole (up to 9rem, 16rem from 1280px). Operator and Your organisations lead up to Account until the rail's avatar shows at 768px. An environment's three tabs share one trail: on its overview the environment is the current crumb, on Users and Orgs a crumb that leads back. The content's gutters are 16px under 640px and 24px from 640px, and the bar's mark keeps to the same edge; and a tab bar (`TAB_BAR`, 56px tabs) holds **Projects**, **Billing**, **Settings** and **Account**; the top bar keeps the appearance switch at every width, and the account page carries the rest (Docs, Your organisations, Operator), as its first row, above the account's cards, so they're in reach without scrolling. A tab's label takes two lines rather than an ellipsis under larger text. A card's Workings tab sits beside a plain title while both fit and drops to its own row under it when they don't (the title takes the room its words need, `flex-auto`); beside a state title it stays, and the title wraps beside it at its colon ("Stopped:" over "Hobby is used up"), so the card's lead stays close under its title; under 360px a state title that doesn't fit beside it takes the card's width and the tab sits above it at the top right, so the lead still follows the title. A crumb that leads up shows a back arrow on a phone, where it's the only crumb: the organisation from a project, the project from an environment, and Account from Operator and Your organisations, which the account page lists. Billing and Settings are tab-bar pages of their own on a phone, so the organisation beside them is named there, not linked (from 640px it's a crumb that leads up, underlined). Every crumb that leads up is underlined with a faint line, an environment's included (from its Users and Orgs pages, on a tablet and up); pills are the environment switcher's alone. A page that belongs to no organisation (Account, Your organisations, Operator) has no trail: the bar carries the product's name beside its mark, as a sheet's masthead does, never the page's heading again; on a phone, Operator and Your organisations lead up to Account instead (a crumb that leads to a tab-bar page takes the tab's short name, "Account"). The trail starts where the product's name does, so moving between a page of no organisation and an organisation's doesn't shift the first word. Releases and To do wait for their screens. The layout grid below is likewise the design: content is one column to 1200px (`CONTENT`, `gap-6` between a page's parts at every width), and there is no right column yet.

**Desktop (≥ 1024px).** A top bar and a left rail, the admin's shell:

```text
┌───────────────────────────────────────────────────────────────────────────────────────────┐
│ ◰  acme / notes  [production]        ● notes v42 · Building 1:12    $4.12 of $20    To do 2   AL │  top bar, h-14
├──────────────┬────────────────────────────────────────────────────────────────────────────┤
│ acme         │                                                                            │
│ ⌕ Filter     │   content, max-w-[1200px], 12 columns                                      │
│ PROJECTS     │                                                                            │
│ ▸ blog       │                                                                            │
│ ▾ notes      │                                                                            │
│   Overview   │                                                                            │
│   Releases   │                                                                            │
│   Logs       │                                                                            │
│   Scale      │                                                                            │
│   Variables  │                                                                            │
│   Domains    │                                                                            │
│   Database   │                                                                            │
│   Stores     │                                                                            │
│   Settings   │                                                                            │
│ + New project│                                                                            │
│ ORGANISATION │                                                                            │
│   Members    │                                                                            │
│   Tokens     │                                                                            │
│   Billing    │                                                                            │
└──────────────┴────────────────────────────────────────────────────────────────────────────┘
```

- **Top bar**: the mark (to `/<org>`), the breadcrumb (`acme` to the projects, `notes` to the overview; each a link), the environment pill on project pages (to the overview's environment row), then, right-aligned: the **shipping chip** (any release in flight in this organisation, newest first; "3 shipping" when there are several; press for the sheet or a list), the **cost chip** ("$4.12 of $20", to billing; warn-coloured with `!` when the forecast crosses the cap), **To do** with a count, the **appearance switch**, and the avatar (to `/account`).
- **Appearance switch** (`components/theme_toggle.rs`): one 44px icon button that flips light and dark, on every width. Its icon is the appearance on screen, a hand-drawn sun on paper and a moon on ink, picked by `dark:` classes so it's right from the server's first page. Its name says what pressing does ("Switch to dark appearance"), which while the console follows the device needs the device's setting, read in the browser through `use_preferred_dark` from `leptoskit_use` once the page is live. The first press leaves "follow the device" for good; there's no way back to it in the console, as the brief asked for a toggle rather than a three-way choice. The browser keeps the choice in local storage (`leptoskit_use::LocalStorage`) and puts it back once the page is live; see §19, gap 14, for the flash before that.
- **Rail** (`w-60`): the organisation, a filter field, the projects (the current one expanded to its pages), **New project**, and the organisation's pages. Members, Tokens and Billing show only to roles that can open them. **Operator** appears for the operator role.
- The rail's **Your organisations** (to `/organizations`) is how to switch; a phone reaches it from the account page, or from an empty organisation's foot when there are several.

**Phone (< 640px).** No rail. A compact top bar and a bottom tab bar:

```text
┌──────────────────────────────┐
│ ◰  notes        [production] │  top bar, h-12; "‹ notes" on sub-pages
├──────────────────────────────┤
│                              │
│  content, one column, px-4   │
│                              │
├──────────────────────────────┤
│  Apps   Releases  To do²  You │  tab bar, h-16 + pb-safe
└──────────────────────────────┘
```

- **Apps** is the projects list. **Releases** is every release in the organisation, newest first, so the phone is where you watch things ship. **To do** is the inbox: wallet seals, store steps only you can take, invitations, a reached cap. **You** is the account, organisations, members, tokens and billing.
- A project's pages are the rows of an **In this project** list at the bottom of its overview (Releases, Logs, Scale, Variables and secrets, Domains, Database, Stores, Settings), the way phone settings screens work. Sub-pages show "‹ notes" in the top bar.

**Tablet (640–1023px).** The design: the rail collapses to icons (`w-16`, labels in `accessibility_label`), content uses 6 columns. As built, 640–767px has the tab bar and no rail, and from 768px the full rail.

### Switching organisation, project and environment

- **Organisation**: `/organizations` lists them; the rail's **Your organisations** goes there. The last organisation you opened is where `/` sends you.
- **Project**: the rail on desktop, the **Projects** tab on phones. No dropdown: leptoskit has no popover with focus handling yet, and a list you can see beats one you have to open.
- **Environment**: the overview's environment row, a wrapping row of pills (`production` first, then `staging`, then previews by recency). Environment-scoped pages (logs, scale, variables, domains, database) carry the environment in the path, so switching keeps you on the same page: from `/acme/notes/production/logs`, pressing `staging` goes to `/acme/notes/staging/logs`. On sub-pages the top bar's pill links back to the row.

### Keys

Desktop web and the macOS window, handled by one `on_key` on the root view: `W` turns the focused card over and `Shift+W` every card, both only while a card's own control has focus, so the letter is never taken from the page; `Esc` turns cards back. There's no bare `/` shortcut, as the shared language rules out (a keyboard or screen-reader user types `/` for other reasons). That's all; no chords to learn.

### Layout grid

| Width                   | Rail                                                     | Content                         | Right column (logs, full workings)                                                         |
| ----------------------- | -------------------------------------------------------- | ------------------------------- | ------------------------------------------------------------------------------------------ |
| ≥ 1280px (`xl`)         | `w-60`                                                   | 12 columns, `gap-4`, max 1200px | `w-[440px]` beside the content; while open the rail collapses to `w-16` and content uses 6 |
| 1024–1279px (`lg`)      | `w-60`                                                   | 12 columns                      | a section after the content, full width, with a "Back to the sheet" link                   |
| 640–1023px (`sm`, `md`) | `w-16` icons (design; built: none to 767px, then `w-56`) | 6 columns                       | a section after the content                                                                |
| < 640px                 | none; the tab bar                                        | 1 column, `px-4`                | a section after the content, or its own page from `?workings=`                             |

The right column is never an overlay: below 1280px it becomes part of the page. That's simpler to build, needs no focus trap, and reads the same to a screen reader as it looks.

The shell is the admin's: `h-screen flex-col`, the top bar, a `flex-row flex-1` of rail, content (`ScrollView`, `flex-1`) and the optional column, then the tab bar on phones. The compiler has no `fixed` or `sticky`; pinned chrome comes from the layout. Two exceptions are the browser's (`document_css`): on a short, wide screen, where the page scrolls as a whole, the rail is `position: sticky`, so its links stay in reach, its ends fading where it scrolls; and on a touch screen under 768px wide and 40rem tall, the tab bar folds away (height 0) while a field has focus, so the field and its words keep the room the keyboard leaves.

## 4. Tokens

The console's values are the shared leptoskit palette, type and shapes in [design-language.md](design-language.md), the same paper, ink, coral, sun and mint the website, the docs and DevTools draw with. `leptoskit_cloud_app::style::TOKENS` holds them under a `--cloud-` prefix; in the browser `tokens_css` defines each once for light and once for dark (the device's setting, unless the root carries `data-lk-appearance`), and off the web `install` puts one appearance in leptoskit's `Theme`. Screens spell no colour: they use the class constants below. The one exception is the drop-ins' restyle (`own_look` in `screens::account`, which maps their parts onto the same tokens); a press (`PRESS`), a round target (`ROUND`) and the empty-state tile (`EMPTY_TILE`) are constants too. Contrast is WCAG 2.2, computed for every tint a token sits on.

The December 2026 redesign (a five-reviewer council, rounds in `/mnt/project-files/design/cloud/council-scores.md`) gave the console its layouts and words; its values are Skribble's Notebook look, which every leptoskit surface moved to later that month. The sections below use the shared names throughout.

### Colour

| Token                  | Light         | Dark           | Use                                                                                                                                                                 |
| ---------------------- | ------------- | -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `paper`                | `#ffffff`     | `#181232`      | the page                                                                                                                                                            |
| `surface`              | `#fef0fc`     | `#211a41`      | cards, rail, top bar, tab bar                                                                                                                                       |
| `sunken`               | `#ffddef`     | `#342556`      | inputs, wells, command lines, skeletons, the chosen option                                                                                                          |
| `desk`                 | `#ffffff`     | `#181232`      | what a sign-in sheet lies on: the page's paper, with the dot grid                                                                                                   |
| `line`                 | `#dfcde3`     | `#474266`      | hairlines between rows, a tab row\'s dashed rule (decorative)                                                                                                       |
| `line-strong`          | `#958ea3`     | `#77768b`      | the surface pen, 1px: the edge of a card, a margin note, a tile or a step\'s ring                                                                                   |
| `control-line`         | `#635876`     | `#b1b0bd`      | the control pen, 1.5px: inputs, chips, choices, the Workings pill (6.0:1 / 7.6:1 on surface)                                                                        |
| `action-line`          | `#45385b`     | `#d7d7de`      | the action pen, 1.5px: a secondary button\'s edge, and Copy\'s                                                                                                      |
| `ink`                  | `#2a1a40`     | `#ffffff`      | text, titles, actions                                                                                                                                               |
| `ink-2`                | `#4f4264`     | `#cacad3`      | secondary text, capitals labels (80% ink on paper)                                                                                                                  |
| `ink-3`                | `#6c5984`     | `#bcb1d3`      | quiet text, hints, placeholders, a tab at rest (≥ 4.5:1 on sunken)                                                                                                  |
| `coral`                | `#fb6a50`     | `#ff8c70`      | the mark, link pen lines; never body text                                                                                                                           |
| `coral-text`           | `#c0321b`     | `#ff8c70`      | coral words at body size (see below)                                                                                                                                |
| `focus`                | `#c0321b`     | `#ff8c70`      | the dashed focus ring (≥ 3:1 on every tint); on a card's ink back it's `coral` (`UNDERSIDE_FOCUS`: 5.5:1 in light, 7.0:1 in dark)                                   |
| `link-hover`           | `#c0321b`     | `#fadb2c`      | a hovered link's 3px line: `coral-text` in light, `sun` in dark, where coral beside coral words would blur                                                          |
| `button`               | `#fadb2c`     | `#fadb2c`      | sun: the primary button's fill                                                                                                                                      |
| `wash`                 | `#fadb2c`     | `#fb39bb`      | see-through fills: a held face, at 35% (`TAP`): sun by day and magenta by night, since a faded sun is brown on indigo                                               |
| `button-text`          | `#2a1a40`     | `#181232`      | words on sun                                                                                                                                                        |
| `button-line`, `block` | `#2a1a40`     | `#ffffff`      | the primary button's frame and the hard offset block under raised paper                                                                                             |
| `lilac`                | `#a879fa`     | `#a879fa`      | a margin note's pencil line; never text                                                                                                                             |
| `mint`                 | `#2feda1`     | `#2feda1`      | machinery: the Workings piece, what ran                                                                                                                             |
| `mint-wash`            | `#e1fcec`     | `#152d52`      | a value that just changed; the Workings pill's hover: the shared mint tint                                                                                          |
| `underside`            | `#2a1a40`     | `#2a1a40`      | the back of every card: ink in both appearances                                                                                                                     |
| `underside-edge`       | `#2a1a40`     | `#77768b`      | the back's edge: `ink` in light, `line-strong` in dark, where the ink is near the page                                                                              |
| `underside-line`       | `#77768b`     | `#77768b`      | a well's edge on the back (the dark `line-strong`)                                                                                                                  |
| `underside-control`    | `#b1b0bd`     | `#b1b0bd`      | the edges of the back's buttons and tabs, 1.5px (the dark `control-line`)                                                                                           |
| `underside-well`       | `#181232`     | `#181232`      | a well on the back (the dark `paper`)                                                                                                                               |
| `underside-hover`      | `#342556`     | `#342556`      | a control's hover on the back (the dark `sunken`)                                                                                                                   |
| `on-underside`         | `#ffffff`     | `#ffffff`      | words on the back (the dark `ink`)                                                                                                                                  |
| `on-underside-2`       | `#bcb1d3`     | `#bcb1d3`      | quiet words on the back, and an edge under the pointer (the dark `ink-3`)                                                                                           |
| `scrim`                | `ink` at 55%  | `paper` at 85% | what dims the page behind a dialog (the drop-ins' confirm-it's-you): the palette's own values, never a grey or a black; the dialog's card is drawn in `ink` over it |
| `tap`                  | `wash` at 10% | `wash` at 10%  | a tap's wash on a touch screen, painted under the words while held (`TAP`), so every word keeps 4.5:1 (the least, `bad` on sunken in light, 4.55:1)                 |
| `sheet`                | `#ffffff`     | `#211a41`      | the sign-in sheets' paper (and, planned, the release sheet's)                                                                                                       |
| `rule`                 | `#dfcde3`     | `#474266`      | a sheet's ruled lines                                                                                                                                               |
| `pen`                  | `#27348b`     | `#a9b4ff`      | the signature's pen blue (planned)                                                                                                                                  |
| `dot`                  | ink at 13%    | ink at 8%      | the desk's dot grid under a sheet, every 24px, plain under `prefers-contrast: more`; the working pages are plain paper (the Working register's quiet)               |

A token named for its role that shares another's value (`button-line`, `block` and `ink`; `rule` and `line`; `desk` and `paper`) keeps it: `style::tests::role_tokens_keep_the_values_they_share` fails if one moves without the other. Every token has a reader but one: `pen` waits on the release sheet's signature (`SIGNATURE`, planned).

State is always an icon and a word, never colour alone:

| Token  | Light     | Dark      | Icon and word                            |
| ------ | --------- | --------- | ---------------------------------------- |
| `good` | `#007048` | `#4ad496` | ✓ Live, Running, Active                  |
| `warn` | `#86520c` | `#fadb2c` | ! Waiting, Needs you, Over cap soon      |
| `bad`  | `#ba3535` | `#f7857d` | ✕ Failed, Cap reached, "Can't be undone" |
| `info` | `#6c5984` | `#bcb1d3` | • Queued, Asleep, Cancelled              |

Two rules say where a state's colour goes, on every surface (console, drop-ins, command line and emails). A state's colour is on its icon and its words, and on nothing that only names a fact: a role, a plan, a count or a name is a plain word in ink, never a state colour. And a refusal is `bad` in whole, a field's problem and a form's alike, its ✕, its words and its figures ("deployment #7", the 7 in the mono in the problem's red, `FIGURE_BAD`), its code on a chip in ink on the sunken ground as everywhere; a warning to act on, such as an email's alert or a form at a limit, is `warn`, never `bad`, since nothing was refused yet.

**Where Cloud differs from the shared table, and why.** The QR code is black modules on a white tile in both appearances (`QR_TILE`, `components::qr`), as a camera reads a code best at full contrast: the only two colours outside the palette (the `scrim` and the `tap` wash are palette values thinned). The rail's current page is an outlined sunken well in ink (`RAIL_ITEM_CURRENT`) rather than the docs sidebar's sun hatching: in the Working register sun is kept for the one primary action on a screen. A chosen tab is ink words over a coral bar as wide as the tab, lying on the dashed rule under the row (the shared language's tab row) and starting on the page's edge, the words inset by the tab's padding, the others in the quiet ink, as the shared language marks one (the environment's sections and the drop-ins' tabs alike, one geometry); the phone's tab bar is the exception, an ink tick above the chosen tab's icon, as the docs sidebar marks its chapter, since a coral underline under an icon and its word would read as a link. The margin note's lilac pencil line is a mark of the note, not chrome a person acts on; the shared table keeps lilac for illustration, and this is the one place the console draws with it. The top bar is 48px (56px from `md`), not the shared 4.5rem header: the Working register gives the page the height. Its right side holds the console's own set, not the shared header's search, GitHub, "Aa" and theme: the plan chip, "Docs ↗", the theme switch and the avatar (to Account), since a signed-in console's way out is its docs and its way in is the account, and its search is the rail's filter. "Docs ↗" keeps its coral line at rest, as every link that leads somewhere does in the console (the crumbs that lead up are underlined, the current one isn't), where the shared header leaves an outbound link plain until hovered so its line isn't read as the current page; in the console's bar nothing marks the current page with a line, so the line reads only as a link. For the shared Header rule to take up as a Working-register clause. On an organisation's pages the lockup is the mark alone, the crumbs following it; on a page of no organisation, and on every sheet's masthead, it's one lockup: the 30px mark, then "LeptosKit Cloud" (`WORDMARK`) about 12px on. Signed in, a sheet's lockup is a link into the console, as the top bar's mark is. "You are here" has one look in the chrome: a 2px ink edge on the sunken fill, for the rail's current page (`RAIL_ITEM_CURRENT`; a rail entry at rest has a clear 2px edge, so nothing shifts), the avatar on the account page (`AVATAR_CURRENT`), the plan chip on Billing (`CHIP_FACE_CURRENT`) and the chosen environment pill (`SWITCH_CURRENT`, with its ✓), each with `aria-current="page"`. The margin note's label is the mono capitals label (`NOTE_LABEL`, 12px), not the shared callout's word a step larger than the body: in the Working register a note is a quiet aside beside the work, and its pencil and lilac line already mark it. A third button is the console's own: the framed secondary (`BUTTON_SECONDARY`, and the drop-ins' secondary through `own_look`: a 1.5px `action-line` edge on surface, ink words, 8px corners). The shared language has the primary (sun on its block) and the secondary link with an arrow; in the Working register a page's other actions ("Sign out", "Add an email address", "Add domain", "Make a token", "Grant plan") act on the page, where an underlined link would read as a way somewhere else, and only one per view may be sun. A drop-in page is a set of separate saves: with more than one of its forms open at once (the organisation's General tab, its profile beside a domain's or single sign-on's form) each open form keeps its own primary, one sun per form, each in its own section's card; the console's own pages open one form at a time. It's proposed for the shared Working-register clause. Which of the three an action takes is one rule: the one action a screen exists for is the primary; an action named for what it makes or changes (Add an email address, Set up single sign-on, Make a token, Grant plan, Sign out) is framed, even when it first opens its form; an action that only opens, closes or reloads what's in front of you (Edit, Cancel, Refresh, Show, a same-page jump) is quiet (`BUTTON_QUIET`, the drop-ins' `LinkButton`): its words underlined in coral like a link, with the 8px corners every control's ring and tap wash take. The drop-ins' own row actions (Make primary, Remove on an address) are quiet words in their row, as the drop-in sets its rows: a departure of the drop-in's, kept so a row of three addresses isn't a column of frames. The danger button (`BUTTON_DANGER`, the drop-ins' `DangerButton`) is the framed button in the `bad` ink, never a red fill: the shared language has no danger control, and a red block would outshout the one sun primary on the screen; the word and the confirming step say the rest. It's the console's own, for the shared Working register to rule on. Command wells are borderless sunken wells (`CODE_BLOCK_PAPER`, `COMMAND_LINE`) rather than the shared code block's framed surface: they sit on surface cards, where a second surface with a frame would read as a card inside a card. The one framed well is on a card's back (`UNDERSIDE_COMMAND_LINE`), whose fill is close to the well's: there the frame is what tells them apart. An empty page's 48px tile around a line icon (`empty_mark`, `EMPTY_TILE`) is the console's own, for the shared page to rule on. The shared language's short-screen rule (under 34rem tall, the page scrolls as a whole) is narrowed in the console to screens 5:4 or wider, or under 17rem tall beside a mouse, so a phone's keyboard never switches the layout as a field takes focus (§4 Space, `document_css`): proposed for the shared page. Two more are the console's own, proposed for the shared Links rule and Working-register clause: a same-page jump is a quiet button with a drawn ↓ or ↑ after its words ("Start with an empty project ↓", "How to make room ↑"), where the shared Links rule knows only → (stays on the site) and ↗ (leaves it); and at a limit a form's one action is the framed secondary, not the sun primary, since it would be refused (§8 "At a limit"). Where a jump or an opener sends focus to a block of words rather than a control (§8's warning at a limit, the empty project's form), the ring sits on that block's own edge (`outline-offset:0`, room set around its words instead) and shows only where focus was sent (`[data-testid=lands-here]:focus`), since a tap draws no `:focus-visible` and a click on the words later should draw none: proposed for the shared Focus rule. Such a block is focusable only while focus is being sent to it (`tabindex="-1"` set as the jump lands, taken away once focus leaves), so a click on its words never takes focus there. Inside a card its room is set out into the card's margin on both sides; on a page, where nothing frames it, the room is set out on the left only, so the ring hangs 8px left of the column, in the page's own margin, and its right edge never passes the cards under it (`AT_LIMIT_PAGE`). The drop-ins' form primary (Confirm, Add, Verify) is disabled until its field holds something (`.enabled(false)` across the drop-ins' forms: an address's code, a proof, a passkey, a password, a domain), where the console's own forms keep their primary pressable and say what's missing under the field: a departure of the drop-in's, kept as it ships. Disabled, it goes flat as every disabled button does (`style::DISABLED`): quiet words, a hairline on the paper, no offset block. The drop-ins' Security rows set their machine values (a device's IP address, the dates it signed in and was last used) in the row's detail, the text face at 13px in ink-2 (`RowDetail`), where the console sets a machine value in the mono: the drop-in themes a row by its parts, not by the kind of each value in it, so this is a departure of the drop-in's, kept as it ships for every app. A step's number (`STEP_NUMBER`: the get-started steps, the device page's, a stopped environment's) is the mono at 12px in ink-2 in a `line-strong` ring, not coral: in the Working register coral marks only what leads somewhere (a link's line, the chosen tab's bar) and the focus ring, so a coral numeral would read as a link; for the shared page to rule on. Cloud's emails (`leptoskit_cloud::server::emails`: the sign-in and confirmation codes, invitations, setup links, the waitlist's welcome, security and configuration notices) are a sheet as the console's sheets are, in the palette of `style::TOKENS`, light and dark, set phone-first: the base sizes are a phone's and `sm:` widens them, so a client that reads no `<style>` gets a phone's. The head is the lockup alone over a hairline. The sheet opens with its stamp, a mono capitals box with 4px corners on a 2px edge in its ink and no fill, as the console's stamps are (untilted: a client can't turn it): ink for most, `warn` for an alert. An alert's stamp is its word and its colour alone: the ! is drawn once, at the advice it warns about, where the reader is told what to do (on the stamp too, it would say the same thing twice before the reader knows what it's about). **A departure from the shared State rule** (a state always with an icon and a word): the stamp's word says the state without its colour, and the one icon is kept for the advice; proposed for the email clause. The sheet itself has a 1px ink edge, 6px corners and the 4px ink offset block under it, as the console's sheets have (Outlook drops the block and keeps the edge). There is no accent bar or rule anywhere: the mark carries the brand's colours. What an email is about (its code, its details, its link) sits in a borderless sunken well, as a command well lies on a card. A detail is its name (13px, ink-2) over its value (15px, ink) at every width, so no client needs a phone's rule to fit it; a configuration alert's variables are details too, in the well its facts are in ("What changed", a heading of its own), the kind of change (Added, Changed, Removed) the name over each variable's, in the order its count says them; it has no button, since nothing in the console shows the cloud's own setup. A role or a plan is a plain word in ink, never a state colour. An alert is a warning to act on, not a refusal: its stamp and its advice's label are `warn`, the label after a drawn ! ("Didn't recognise this?", the same words in every alert) with its second line under its words, and the advice itself in ink; a label over a note that isn't the warning (the configuration alert's key) is a plain label. A label that heads a well is an `h2` in the label's look, so a reader can move between them. The heading is 24px and reading text is 15px in ink-2 at a 1.625 leading (a step looser than the console's 1.5, since a mail client's system sans sets tighter than the text face), labels the mono capitals label (13px, 12px from 640px, where the console's steps down at 768px (`md`): a mail client reads one breakpoint at most, `sm`, so the email's steps down there and a phone keeps the 13px floor; tracked 0.08em, written in sentence case and set in capitals by `uppercase`), fine print 13px in ink-3. A date is words and only its time is mono, to the minute ("17 December 2026, 14:30 UTC"); its time and zone are held together, so a narrow well breaks it only after its comma (auth's lockout sentence keeps its ISO date and time, "2026-12-10 14:05 UTC", as the command line writes one: the date and time one figure in the mono, its zone a word held to it, the three in one box that moves to the next line whole and breaks inside only where a line can't hold it); the last two words of any sentence, a composed one too, are held together where they're short, and a name or an address that fits a phone's line (24 characters: "Acme Corp", "ana@example.com") moves to the next line whole, as an inline block no wider than its line; a longer one with spaces ("Acme Corporation International") breaks at them, each word kept whole that way. A longer address breaks only at its seams (before an `@`, a `.` or a `-`, so no line ends on what reads as a stop or a hyphen), a variable's name after a `_`, as code breaks (it's set in the mono, as a chip's code is), and a web address where print breaks one (after its `//`, its host kept whole, then before a `/`, `.`, `-`, `_`, `?`, `#` or `%`, after an `=` or `&`), offered with `<wbr>`, never inside a word: the runs between seams don't break (each is an inline block no wider than its line, so it moves down whole and breaks inside only where a line can't hold it, as under enlarged text), and no seam leaves a run of 5 characters or fewer alone on either side ("lkinv_…" keeps its token whole). **Where the emails differ from the shared Inline code rule**, which breaks code after a `-`, a `/` or a `_`: an email's addresses and links break before them, as print breaks a web address, since in a reader's sans and outside a chip a line ending on `-` or `.` reads as a hyphen or a full stop; proposed for the shared page as the rule for addresses outside a chip. Code in an email is a chip as the console sets it (`lk`, `leptoskit`, `lk cloud login`), never backticks in the HTML (a test reads every email for one); a chip of up to 20 characters is one box that moves to the next line whole, and a longer one with spaces wraps at them, each word a box of its own and the chip's sunken fill drawn whole on each of its lines (`box-decoration-break: clone`); a web address in a chip breaks after its `//`, then as the shared Inline code rule breaks code (after a `/`, the `-` of a hyphenated word, an `=` or an `&`, never at a `.`), so no line of a command starts with what reads as a flag or an extension; a box breaks inside only where a line can't hold it, so no chip runs past the sheet. A long address outside a chip is its name and its `@domain`, each kept whole as a short name is, so it breaks at its `@` first, and inside a part only where the part can't fit a line of its own. The plain-text copy of every email is made from the same sentences as its HTML, in the same order: heading, lead, details as "Name: value", the button's words with its link, then the fine print. Links are ink with the console's coral line under them. One sun button on a 2px ink edge with its own 4px offset block, 46px tall. No weight but the reading weight. The code stays on one line down to 320px (24px and tracked 0.12em on a phone, 34px and 0.22em from `sm:`), under a label that says only "Code", since the heading already names it. Every word is under `lang="en-GB"`, the body and the cell that mirrors it as well as the document. The preview line under the subject says what happened in whole sentences or whole words. The words are the console's: one name for the code ("sign-in code"), colons rather than dashes, "sign out other devices, which signs out whoever did this" where auth's notice says "sign out everywhere", a lockout notice adding that signing in waits for the lock to end, so the account is opened on a device still signed in, advice that can be followed by whoever reads it (two-step verification turned on by someone else is turned off from a passkey sign-in, since the app's codes are theirs, and with no passkey the way on is this cloud's operators; a passkey's removal already signs out every other device, so its advice doesn't ask for it again), and "Open your account" for the button, since the account page is where its Security lives. The waitlist's welcome gives the command that signs in from a terminal as it'll be typed, `lk cloud login`, with `--url` and the cloud's address when it isn't the hosted one, and says once what `lk` is, in fine print of its own before the line that says why the email came. Every security notice is an alert except one that says a protection was turned on ("Two-step verification is on"), which is quiet. What an email client can't do is the departure: no drawn faces (it reads in the reader's system faces, the code and addresses in the system mono), no drawn icons (the alert's ! is the mono's own glyph at 12px in a ring of its ink, since a client may block an image or an SVG) and no dot grid on the desk; the brand mark is the shared mark's colours and its ember and mint runs, drawn in tables so no client blocks it as an image. The shared language has no clause for email; this is proposed as one, for every LeptosKit email: a sheet on the desk in the system faces, phone-first, the Working register's well, label, stamp and button, links with the coral line, state words in their ink and facts in ink.

### Type

Two faces, as the shared language sets them: `--cloud-font-text` (Skribble Noto) for everything read, and `--cloud-font-mono` (Skribble Mono Playful) for code, identifiers, figures, capitals labels and stamps. The console serves Latin subsets with `unicode-range` and loads the full faces for anything outside them; ✓, ✕, ! and the arrows are drawn icons, not characters. Each face has one weight and the document sets `font-synthesis: none`: hierarchy is size, ink and face, never bold. Body text wraps `pretty` and h1/h2 wrap `balance`; prose keeps a 560px measure. **Where Cloud differs:** the measure is 560px, about 70 characters of the 15px text face, where the shared language sets 35.5em (about 66): the console's cards are wider than a docs column and its sentences carry inline code chips, which take more room than words, so a fixed measure keeps a chipped sentence from breaking at every chip; for the shared page to rule on. A row's label over its commands, and the fine print under them, are 13px (`LABEL`, `ROW_NOTE`), the shared floor for labels, not the 14px the shared page now sets for labels that carry information: in the Working register the command is what a row carries and its label is the command's caption, as a code block's title strip is. `LABEL` is that caption and nothing that carries a fact alone: a terminal row's label and a step's caption over its well (`screens::terminal_row`, `get_started::caption`, the device page's and a stopped environment's steps, a failed process's steps in `environment::failed_logs`), a well's "Terminal" strip (`command_block`), a fact's name beside its value (the Scale card's and Billing's pairs, whose value is the 15px fact), a list's small heading (Operator's "Let in"), the sign-in sheet's terms line, and in the drop-ins a row's detail under its title (`RowDetail`, the same 13px in ink-2); the fine print is the label's size in the quieter ink (`ink-3`) and 4px further off, so it reads after the command rather than as a second label. For the shared page to rule on. No code chip takes a suffix (no "`acme`'s"): a sentence says "the plan of `acme`", console, command line and server alike, and `prose` glues only punctuation to a chip. A row's label (a terminal row, a note) wraps `pretty`, not the shared `balance` for short labels: it's a sentence with chips in it, which `balance` breaks early, leaving a short first line beside its Copy; its last two words are held together instead, so no line ends with one word. Code inside a sentence is a sunken chip (`CODE_CHIP`: the mono at 14px, 0.94 of its sentence, on `--cloud-sunken`, 3px each side so a stop after it sits close, rounded), as the shared language sets inline code. A chip's leading is 1 (`leading-none`), so its sunken ground never pushes its line apart from the lines around it. leptoskit's text runs have no face of their own, so `components::prose` sets each word and each backticked chip as its own text; in a browser they are runs of one paragraph, a real space between them (`document_css`: the row is a block of size 0, so only the runs set its lines), so the sentence wraps, selects, translates and is read as running text, with no second copy for screen readers. A chip's sunken ground follows it onto each line it breaks across (`box-decoration-break: clone`), a long address breaks inside it (`overflow-wrap: anywhere`), and a stop or comma after a chip follows its last line. A sentence's last two words are joined by a no-break space, and a short last chip (16 characters or fewer) is held to the word before it, so no line holds one word alone; a long chip isn't, since it would push the word's line apart. The paragraph keeps the 560px measure. A figure with its words, such as "`$5.00` of usage included each month", is `components::amount_line`, and a fact with figures in it, such as "up to 1 instance", is `components::figured`: its figures in mono at its words' size and ink (`style::figure_for`: `FIGURE_BODY`, `FIGURE_INLINE`, `FIGURE_MUTED`), unchipped; a machine value that stands alone among facts, as the Scale card's "xs, 128 MiB", a facts row's path and region, a card back's values (`UNDERSIDE_DATA`) and a hostname link (`LINK_CODE`), is the same 15px mono (`FIGURE`, `FIGURE_QUIET`; `FIGURE_BODY` and `FIGURE_INLINE` are their names inside words), so a value keeps one size wherever it shows and as its card turns over. 13px mono is for code alone: commands and code blocks, and a chip in a sentence is 14px (0.94em, as the shared chip), 13px in a 13px label, never under the shared 13px least for code; money stays at the reading size (`AMOUNT`), and in a card's headline at the headline's size (`AMOUNT_HEADLINE`, 20px: "Pro, `$20.00` a month"). `figured` reads a word that starts with a digit or a currency sign as a figure, so every sum in a sentence is mono, and `prose` sets a sentence's figures the same way (one test, `is_figure`), so "an address needs `3` characters or more" and "`3` to `40` lower-case letters" match "restarted `4` times". Both are runs of one paragraph as `prose` is, so "of" follows "$5.00" on its line. A chip of 20 characters or fewer, such as `--kind preview`, never breaks across lines (`chip-whole`). A person's email address in a sentence ("A code is on its way to sam@example.com", not-found's "as ana@example.com") is set in the sentence's face, not as a figure: it names a person, as their name would, and is their own words rather than a machine value to copy; the drop-ins do the same. A web address in a sentence is a chip where the person is to use or type it (Welcome's "Your projects live at `127.0.0.1:8080/ana`", Account's username), as code is; where the sentence only names it, as a stopped environment's "storefront-acme.apps.example.test isn't answering while it's stopped", it's a figure, 15px mono in the sentence's ink (`FIGURE_INLINE`), since there's nothing to do with it. Dates stay words in the text face ("Created 8 December 2026"): they're read, not copied, so only machine words (paths, regions, sizes, counts) are mono in a facts row. The command line is the one exception: what `lk cloud` prints keeps ISO dates and times (`2026-12-10 00:18 UTC`) and a `·` between a line's facts (`#3 failed while rolling out · sent by token ci · 2026-12-03 09:30 UTC`), since terminal output is read down a column, grepped and pasted into issues; its sentences are otherwise the console's own words, and its sums are written as the console writes them (`leptoskit_cloud::billing::money`: `$5.00`). A command it suggests, in a refusal of the cloud's and in the command line's own failures alike (`named_again`), carries what the one typed was scoped with, as the console's commands do:`--org`,`--project`and`--environment`where it's about them, and`--url`with the cloud's address whenever one was typed, since without it the next command would go to the hosted cloud (`scope_flags`,`transport::url_commands`); signing in, joining the cloud and listing your organisations carry only the`--url`. Every`lk`command quoted in a string, the command line's, the cloud's and the console's, parses as printed (`every_quoted_command_parses`, which reads string literals only, never comments or characters), a placeholder (`<NAME>`,`<account>`,`<role>`) standing for a word of its kind; where the command line knows the word, it's written in (`lk cloud secret set STRIPE_KEY`,`lk cloud cancel 7`). A command that wraps inside one of its words (a long slug) carries the rest 2ch deeper than its flags, so the continuation doesn't read as another argument; what a command acts on (an environment's name) is a word of its own after the command's name, so it wraps at the flags' indent as`<value>`does; a long command name (`lk cloud operator invite issue`) carries on at the flags' indent too, since its words are the command's, not a broken word. Under`prefers-contrast: more` both faces give way to the system's.

| Role                              | Face | Size                        | Constant                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| --------------------------------- | ---- | --------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| First-run display                 | text | 36px                        | `DISPLAY` (32px under `sm`, still above `PAGE_TITLE`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Page title                        | text | 30px                        | `PAGE_TITLE`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| Card headline (a plan, a month)   | text | 20px                        | `CARD_HEADLINE`, under a capitals label                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Card title                        | text | 18px                        | `CARD_TITLE`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| Body, buttons, fields             | text | 15px                        | `BODY`, `SECONDARY` (ink-2, 560px), `MUTED` (ink-3), hints                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| Step title                        | text | 15px                        | `STEP_TITLE` in ink, after its number in a ring (`STEP_NUMBER`, mono 12px), one size wherever `GetStarted` is                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| Labels, fine print                | text | 13px                        | `LABEL` (ink-2); what can't be undone sits under `GROUP_LABEL_DANGER` and a ✕                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| Capitals label                    | mono | 12px (13px on phones)       | `GROUP_LABEL` and `NOTE_LABEL` (ink-2, 7:1 on a tint, past the shared 5.5:1 for small mono captions on tinted panels): 0.08em tracking, leading 1.3; an eyebrow may carry a section's heading, as the project page's "Environments" h2 does                                                                                                                                                                                                                                                                                                                      |
| Field label                       | text | 15px                        | `FIELD_LABEL` in ink, a step above the field's hint (`MUTED`, ink-3)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Code and commands                 | mono | 13px                        | `CODE`, a command's words in a well (`COMMAND_LINE`), its scope flags in ink-2 (`COMMAND_QUIET`, 6:1 on the well)                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Code in fine print                | mono | 13px                        | `CODE_CHIP_NOTE` in a row's fine print (`ROW_NOTE`, ink-3): ink-2, a step over its words and under the commands above it                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Code in a sentence                | mono | 14px (13px in a 13px label) | `CODE_CHIP`: 0.94 of the 15px words, where the mono's lower case stands as tall as the text face's, as the shared chip is; `CODE_CHIP_SMALL` in a 13px sentence (`style::chip_for`) keeps the shared 13px least for code, so there it's its words' size                                                                                                                                                                                                                                                                                                          |
| Fields that take a slug or a code | mono | 15px (16px on touch)        | `INPUT` + `MONO`, as every field is 15px; the drop-ins' code field (`Part::CodeInput`) and a shown secret (`Part::Secret`) too, through `own_look`                                                                                                                                                                                                                                                                                                                                                                                                               |
| Hero figures                      | mono | 30px                        | `HERO_NUMBER` (tabular figures, leading 1), `DEVICE_CODE` (a code to type into another device, 0.05em tracking)                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| Figures among words or facts      | mono | 15px                        | `FIGURE` (ink; `FIGURE_BODY` in a sentence, `CODE_READING`, `LINK_CODE`), `FIGURE_QUIET` (ink-2; `FIGURE_INLINE` in a sentence, `SLUG_PATH` for a path or slug under a name), `FIGURE_MUTED` (ink-3), `UNDERSIDE_DATA` on a card's back: a size, a path, a region, a hostname, a count, as `style::figure_for` picks for the words around it ("restarted `4` times", "`xs, 128 MiB` · up to `1` instance", the time in "Reported 10 December 2026, `00:18` UTC."); a process's name in its status line (`STATE_CODE`) is 15px too, so one line has one mono size |
| Money                             | mono | 15px                        | `AMOUNT` in a sentence or a receipt's column, `AMOUNT_TOTAL` (18px) for its total, `AMOUNT_HEADLINE` (20px) in a card's headline                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| Stamp text                        | mono | 13px (12px from `md`)       | `STAMP_TEXT`: 0.08em tracking, leading 1                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Small controls                    | text | 13px                        | Copy (`COPY_BUTTON`, `UNDERSIDE_COPY`), the mint tabs (`MINT_TAB_FACE`, `UNDERSIDE_TAB_FACE`), the environment pills (`SWITCH`, `SWITCH_CURRENT`), the top bar's chips (`CHIP`) and the phone's tabs (`TAB`): each word in a 44px target (56px for a tab)                                                                                                                                                                                                                                                                                                        |
| Margin note                       | text | 15px                        | `NOTE_TEXT`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |

13px is the text face's floor and 12px the mono's. Where faces or sizes meet on one line, they share a baseline, not a centre: a receipt's words and amounts, a fact row, a label beside its value ("Region `eu-central`"), and an organisation's name beside its slug (`[data-testid=receipt-row|facts|pair]{align-items:baseline}`; a mark beside a word, as in "✓ Current", is centred on the word, which gives the pair its baseline, `[data-testid=baseline]`). The Working register's larger sizes (`DISPLAY` 36px, `PAGE_TITLE` 30px, `CARD_HEADLINE` 20px) aren't in the shared type table yet: they're Cloud's, proposed for the shared Working-register clause with the 48/56px bar. A date is words in the text face, the month spelled out and held to its day by a no-break space ("10 December 2026", `account::date`; "1 January", `data::next_month`, with no year for a day this coming month); `figured` sets a number beside a month's name as words, and a time as a figure. Capitals labels are written in sentence case in the source and set in capitals by CSS (`text-transform: uppercase` on `tracking-widest`, inputs excepted), so a screen reader says "Plan", not letters, with no label to keep in step. Stamps are images with a sentence label, their words hidden.

**Not yet shared with the other surfaces** (each a known gap, to close with the shared language rather than apart from it): links and crumbs are straight lines where the language draws a squiggle and a wavy crumb line (the console's links stand alone, under a sentence or at a card's foot, so each keeps the full 2px coral line the language gives standalone links; under the pointer it grows to 3px in coral text in light and sun in dark, stronger and never weaker, as the language has it); code in blocks is 13px where the language sets 14.4px; the primary button's frame is a crisp 2px line where the language draws the rough `box-4` frame; there is no "Aa" plain-lettering switch, and the theme is kept under Cloud's own key rather than `lk-theme`; there are no metric-matched fallback faces; apostrophes are straight (quotes are typographer's where a sentence quotes something it can't chip, such as a search's words, "No projects match “shop”"; code in a field's problem or a form's refusal is a chip, as in any sentence, `components::problem_words`: "`ana` is taken; choose another.", "try `my-app`", "No organisation has the slug `acme`.", the server's own sentence for a form's refusal keeping its chips too (`console::rpc_refusal`, `chipped_sentence`; Operator's forms alike), and a count after its `#` is a figure in the problem's red, "deployment #7"; a slug's problem names a symbol by its name with the symbol on a chip after it, "an underscore (`_`)", since a screen reader may say nothing for a lone `_`; a load failure says the cloud's sentence with its code unchipped, `plain_sentence`, since the generic failure line takes any cloud's words), and the mono face's `zero` feature is off; the Latin subsets are the console's own ranges, and a character outside them, such as × or µ, loads the full face; sheets and empty states are framed in a crisp 1px ink line where the language gives the one object a screen is about a rough frame; and icons are smooth round-stroked drawings (`components::mark`), not generated `skribble_rough` glyphs.

### Space, radius, elevation, rules, focus

- Spacing is Tailwind's 4px scale: card padding `p-4 md:p-5`, `gap-4` between cards, `gap-6` between a page's parts at every width (`CONTENT`), `gap-3` inside a card, `gap-6` between the steps of `GetStarted`. A page title with an action beside it (New project, New organisation) sits where a page without one sets it: the row is `items-start` and the action reaches 4px past the title's line (`-my-1`). A quiet action, words with no frame (Operator's Refresh), sits on the title's baseline instead (`pair`), so its words read as the title's line.
- A row of facts (an address, a region, a date; a size and its instances) is a list, one fact per item, each led by a dot (`components::facts_row`, on project cards, the project page, environment cards and Your organisations). The row draws nothing past its own left edge and each item reaches a dot's width back past its start, so the dot before a line's first fact is never seen: at any width, no line starts or ends on a dot, and each fact is heard as its own item.
- Controls in a row (the sign-in sheet's other ways in) are set apart by space (`gap-x-6`), not dots, so a wrapped row never starts or ends on one.
- A pick-one choice (`CHOICE`) carries an empty ring (`CHOICE_RING`) where the chosen one's ✓ goes, so a row of choices reads as one radio group before anything is chosen, never as buttons, and choosing shifts nothing. The drop-ins' pick-one groups (App users' "Disable for", the merge choice) are the same: a named radio group (`parts::pick_one`), one Tab stop on the checked option and the arrow keys moving and checking, the ring drawn by `CHOSEN` on each unchecked radio.
- On a phone a crumb is set at 16px and takes up to three lines rather than an ellipsis, the top bar growing to hold them, so the page above is named whole; its back arrow keeps to the first line. From 640px to the rail at 768px, a crumb with no other after it (an organisation's own pages, Operator's and Your organisations' "Account") keeps its arrow, so it never reads as the page's name. In a browser a crumb that leads up is underlined line by line with text decoration (1px, `control-line`), as links are; the drawn `CRUMB_LINE` is for platforms without it. On a screen under 34rem tall and 5:4 or wider (a phone turned sideways, or a desktop zoomed far in), or any screen under 17rem tall beside a mouse (WCAG's 320×256, a 1280×1024 screen at 400%; a touch screen is left out so a small phone's keyboard never trips it), the page scrolls as a whole, its bars with it, so the frame doesn't take the screen; the page keeps the screen's width (`min-width:0`), so nothing scrolls sideways. The page resizes with a phone's on-screen keyboard (`interactive-widget=resizes-content`), so a focused field is never under it; a portrait phone with its keyboard up keeps its top bar, as what's left of it is about 1:1, and folds its tab bar while the field has focus on a screen under 40rem tall (Layout grid, above), so the field keeps the room; the tab bar is back as focus leaves. That depends on the height the keyboard leaves, so it is checked on devices, not in the screenshots. On a touch screen every field is 16px at any width (`pointer:coarse`), so iOS never zooms in on it.
- A card that says what it's for opens with its title and that sentence close together, 4px apart (`CARD_HEAD`): From your terminal (on a project, an environment and New project, where the steps' first line is the purpose), an empty state's card, and the drop-ins' sections (`SectionHeader` in `own_look`). A form card (Operator's cards, New project's empty project, New organisation) adds half again the space between its fields before the first (`FORM_HEAD`), so the purpose reads as the card's, not the first field's caption. A drop-in section holds rows and a form together: its body's rows and fields are 20px apart (`Section` in `own_look`), and its head sits 28px over its body, as a form card's does (8px more, from `SectionHeader`), so every card whose head leads a form has one rhythm. A count (Operator's uses and days) is one width, `NUMBER_INPUT` (8rem), its hint at the column's measure. On a phone, choices in a grid centre their names, and under 340px they stack in one column, each at the column's start so their rings line up. A card that turns over to its Workings sets its purpose the same way (`lead` of `TurnCard`: an environment's purpose on the project page, "Not running yet"'s sentence, and the "isn't answering" sentence under a stopped or failed environment's state, so every card's lead sits the same 4px under its title). Its tab keeps to the top right beside a plain title while both fit and drops under it when they don't (§3); beside a state title it stays from 360px (`TURN_HEADER_STATE`), the title wrapping beside it at its colon, and under 360px it sits above the title at the card's right, so the title has the card's whole measure, so the lead stays close under the title: the words after the colon are one run that moves whole to the next line and breaks between its own words only when a line can't hold it (`components::state_heading`). Its back has the same head, the title and its sentence 4px apart, so turning doesn't move the sentence, and the sentence keeps the front's 560px measure in the back's quieter ink (`UNDERSIDE_LEAD`); a card titled by a state ("Not running yet") names its back for the thing instead ("Workings: production", `about` of `TurnCard`). The purpose line is `SECONDARY` (ink-2, 560px measure) on every card's front. A loading card is a sunken block with the card's radius and edge (`SKELETON`). A link turns coral as one under the pointer, all its words and its arrow together, wherever the pointer is on it (`LINKS`: `a:hover` colours its `link-row`); card titles that are links, and crumbs that lead up, do the same (`LINK_HOVER`). A machine's words that link, such as an environment's hostname, are mono at the figure size (`link_code`), as the same words read unlinked. A sentence with figures (`figured`) or a state's lead (`status_lead`) holds to the 560px measure as a paragraph does. Stacked cards are 16px apart (`gap-4`: an environment's overview, Operator, Your organisations, the drop-ins); a page's parts are 24px apart (`gap-6`, the drop-in pages' too). A state's icon keeps to the first line of words that wrap (`status_word`).
- A page's head is its title and the sentence or facts under it, 4px apart on every page (`PAGE_HEAD`), so moving between pages the lede never jumps.
- In the drop-ins, as in the console's own forms, a refusal of what was typed (a wrong code, an address that isn't one or is taken, a password or a name the rules refuse) is said under its field after a drawn ✕ in `bad`, and the field takes the 2px `bad` edge and `aria-invalid` and names the refusal as its description (`auth_ui::parts::FieldRefusal`: the add-an-address form, the password, the authenticator app's code, confirm-it's-you, an organisation's name and short name). Any other refusal (a rate limit, a server that couldn't be reached) is the form's, said after its buttons, and leaves the field as it was typed, since nothing in it is wrong, as sign-in keeps a failed resend off the code field. A notice that isn't an error ("Saved.", "Username saved.", "Grace's role is Admin now.") is secondary words after the console's info ring (`ICON_DOT`, the small ring the console marks a quiet or waiting state with, and /device's list mark), just above the field it's about and 8px nearer it than what comes before, which names it as its description, so neither needs a box to be told apart; it's an always-there polite status, so its words are announced as they come. The add-an-address form's "A code is on its way to …" isn't one: it's the code field's lede, read as its description, so it takes no ring. A refusal is said whole in `bad` after its ✕, where a warning colours only its state word ("At the plan's limit:") and says its fact in ink: a refusal is one sentence about what just didn't happen, read once as it comes, where a warning is standing information read again, whose fact must hold body contrast. Each code field says a wrong code its own way: an emailed code is sent again, an authenticator's code is the one the app shows now (and a device's clock can be wrong), and confirm-it's-you takes a backup code too. A short name that isn't one is said under its field before it's sent, naming what's wrong and the nearest slug that keeps the rules ("A slug starts with a lower-case letter: try “acme”."). A refusal sits right under its field and above the field's hint, in the console's forms (`field_with`) and the drop-ins alike, and the field names the refusal then the hint as its description, in that order. One focus contract holds over every drop-in form and row action, the console's own too: when a form or a question opens, focus goes to what answers it (its first field, or the button that confirms); when it closes, back to the button that opened it; when what was typed is refused, back to that field; when a row's button goes with its row (an address removed, a device signed out, a member taken out, a domain removed, an invitation taken back), to the section's title, or to the section's own lasting button where it has one; when a whole card gives way to what happened (an invitation answered, a setup finished, a token shown once), to that. Every button stays pressable while its request runs (`aria-busy`, a second press doing nothing), so focus never lands on a control that goes away, and what each action did is said in its section's always-there notice ("Grace's role is Admin now.", "acme.com is removed: …"), so it's announced wherever focus is. In the drop-ins a code field is as wide as a code (16rem), its code from the left and untracked, as sign-in's is; sign-in's and /device's code fields take their card's width, since each is the one field on a narrow sheet, where a 16rem field would leave a ragged gap beside it.
- A sheet (`DESK`, `SHEET`) keeps 12px of desk and 16px of padding on a phone, 20px from 640px and 32px from 768px, so a 320px screen still has a 262px measure.
- Radius: cards `rounded-xl`, controls `rounded-lg`, pills `rounded-full`, sheets `rounded-[6px]`, stamps `rounded-[4px]`.
- Elevation, without blurred shadows: page, then card (`surface` with a `line-strong` edge), then **raised**: a hard offset block (`block`) behind the primary button and the sign-in sheet. A pressed raised button moves onto its block; every other pressable (links, crumbs, chips, secondary, quiet and danger buttons, the rail's entries, the section tabs and the current one, the phone's tab bar and its current tab, choices, icon buttons, Copy, the drop-ins' tabs) gives way a pixel while held (`PRESS`, `active:translate-y-px`), as the shared Pressing rule has it, and never dims or changes its fill while held. Under a mouse (`hover: hover` only), a framed control, a choice's words, a rail entry and an icon button take the sunken wash or the ink, console and drop-ins alike; a choice keeps its surface, since sunken is the chosen one's fill. A tap on a touch screen shows a thin wash, its own token (`tap`: `wash` at 10%), painted as the held control's background under its words rather than as the browser's tap highlight, which is painted over the words and would thin every one of them (`TAP`; `document_css` turns the highlight off), so every word it falls on, `good`, `bad` and `ink-3` included, keeps 4.5:1. The page listens for touches from its first paint (a one-line script in the head), since iOS draws `:active` only on a page that does, so the wash and the pressed pixel show before the client has loaded. The drop-ins' primary button moves onto its block over the same 75ms as the console's; under reduced motion it moves there at once, without the ease. A busy button (`aria-busy`, a request on its way) stays pressable so focus stays on it, and shows no press and a progress cursor while held, the drop-ins' primary keeping its block. **Where Cloud differs:** the shared language paints the tap's sun wash as the browser's tap highlight (`-webkit-tap-highlight-color`), which is drawn over the words and in dark thins coral and `bad` words under 4.5:1, so the console paints it under them instead, for the shared page to take up; and a control whose face is smaller than its 44px target (Copy, the environment pills, the plan chip, Workings) washes its face, not the target's box round it, and while held its words and edge go to ink, so they keep 4.5:1 on the wash in dark (`TAP`, under `any-pointer: coarse`; that face wash is sun at 35%, since its words go to ink; a card's back keeps its light words and takes the light edge). This refines the shared touch rule for faces inside larger targets, for the shared page to take up.
- Lines are three pens: a surface's edge is 1px (`line-strong`), a control's 1.5px (`control-line`, and `action-line` for a secondary button), and the primary button's frame and a selection are 2px in full ink. Under `prefers-contrast: more` all three are full ink.
- Rules are 1px lines drawn as a `View`, never per-edge borders, so they draw on every platform. The exceptions are tab rows: the drop-in pages' rule, one of their own parts as restyled (`screens::account`), and the environment's section tabs, whose row is a bottom edge the chosen tab's 3px coral bar lies on (`SECTION_TAB_CURRENT`, `-mb-px`), so the bar and the rule share a line. Both are drawn dashed, as the shared language draws a tab row (`border-bottom-style: dashed` in `WRAP` of `document_css`, the compiler having no `border-dashed`, §19 gap 8). Their link buttons and footer links are underlined line by line with text decoration (`style::DROP_IN`), as the console's own links are.
- Focus is the browser's `:focus-visible` outline from `style::document_css`: 3px dashed `focus`, 4px outside the control as on every surface (8px outside a raised button, to clear its block; a raised button keeps the block's 4px as room of its own, `mr-1` in `components::raised` and the drop-ins' primary through `own_look`, and buttons in a row are 12px apart, `gap-3`, so a control beside a raised button is 12px from its block and 16px from the button, about 5px clear of its ring), and `Highlight` in forced colours. A pill pressable (the plan chip, Workings, the environment switcher) is a 44px target around a smaller rounded face: its ring is drawn on the face, which the eye reads as the control, not as a loose oval around the target; Copy draws its ring on its framed face (`copy-face`), 4px out, as a pill does, rather than round its 44px target, so the ring sits where the eye reads the control and still within the well. A focused control drops the `clip-path` leptoskit gives anything `rounded-*`, which would otherwise cut the ring away, and so does a command well (`command-line`, `command-block`, `underside-command`) while keyboard focus is in it, since Copy's 44px target reaches past the well's edge. `components::focus_ring` is the wrapper the console uses to follow focus; it draws nothing itself. **Where Cloud differs:** on a card's back the ring is `coral` rather than `focus` (`UNDERSIDE_FOCUS`), since `coral-text` is too dark on the back's ink: 5.5:1 in light, 7.0:1 in dark. On a field marked invalid (`aria-invalid`) the ring is ink, not the shared `focus`: the field already carries the 2px `bad` edge, and a coral ring 4px outside a red edge reads as the field drawn twice in red, two warm lines that blur together, where ink sets the ring apart from the refusal; proposed for the shared Focus rule. A raised button's ring is 8px out, not the shared 4px, to clear the offset block under it. Every link's ring has 8px corners, as a button's has: the console's links, the quiet buttons, the top bar's (the mark and the crumbs) and the drop-ins' link buttons, at rest as well as focused, so a touch screen's tap wash is rounded too (set by CSS where a `::after` widens the target, which the clip of `rounded-*` would cut). A tab's ring has rounded top corners and a square foot, standing on its bar (`rounded-t-lg`; the drop-ins' tabs take `rounded-none rounded-t-lg`, since their default rounds all four corners and the class merge keeps a default that a narrower class doesn't wholly replace). From 768px a crumb's ring, and the mark's, sit on their own edge, so they clear the "/" and the crumb beside them; on a phone a crumb's ring is 2px inside its edge, clear of its back arrow. Below 768px the top bar and the tab bar hold their 44px targets edge to edge, so there the ring is inset (`outline-offset: -4px`) where the screen's edge can't cut it, and a crumb carries 6px of inner padding so the inset ring clears its words. The rail's entries keep the 4px ring, which the rail's 8px sides hold.

### Motion

`entering` presences and Tailwind transitions run on the web, iOS, macOS and Android; `Motion` (the pen-stroke clip reveals) runs on the web only and shows elements at rest elsewhere. Every row has a reduced-motion form; §19 gap 2 is the switch that makes transitions honour it.

| Name      | What moves                                                                          | Web                                                                                                                                                        | iOS, macOS, Android                                           | Reduced motion                                                               |
| --------- | ----------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------- | ---------------------------------------------------------------------------- |
| Press     | a raised button onto its block                                                      | `transition-transform duration-75 active:translate-x-1 active:translate-y-1`                                                                               | same classes                                                  | the move, without its 75ms ease (`prefers-reduced-motion` in `document_css`) |
| Turn over | a card to its back and back again                                                   | the face that shows draws in from its centre line: `Motion::enter(Pose::new().clip(Inset::new(0.0, 0.5, 0.0, 0.5)))`, a pen-stroke reveal (`turn_card.rs`) | at rest (no `Motion` off the web)                             | faces swap at once                                                           |
| Turn all  | every card on the screen                                                            | as "Turn over", each card delayed by 40ms × its index                                                                                                      | same                                                          | at once                                                                      |
| Write     | a sheet line appearing (planned)                                                    | `Motion::enter(Pose::new().clip(Inset::from_left(0.0)))`, 500ms `Easing::Out`, parent `stagger` 90ms                                                       | the same clip reveal, shorter (200ms); content never fades in | at rest                                                                      |
| Sign      | the signature being written (planned)                                               | the same clip reveal over 900ms `Easing::InOut`                                                                                                            | the same clip reveal; content never fades in                  | at rest                                                                      |
| Stamp     | a stamp landing                                                                     | `Motion::enter(Pose::new().scale(1.4).rotate(r - 6.0))`, 320ms `Spring::SNAPPY` (`components::Stamp`); no fade                                             | same                                                          | at rest                                                                      |
| Changed   | a number or line that just changed (planned: no screen shows a changing figure yet) | `bg-[var(--cloud-mint-wash)]` then transparent, `transition-colors duration-1000`                                                                          | same (backgrounds animate everywhere)                         | the wash shows for 1s, no fade                                               |
| Running   | the current stage (planned)                                                         | no motion: a static filled dot and the word "Running"; the Working register moves only on a change of state                                                | same                                                          | same                                                                         |
| Column    | the right column opening (planned)                                                  | the clip reveal, `Motion::enter(Pose::new().clip(Inset::from_left(0.0)))`, 200ms; never a slide                                                            | at rest                                                       | at once                                                                      |

Only Press, Turn over, Turn all and Stamp are built. Anything later in this note that pulses (a stage dot, a waking environment, `STATION_DOT`) is read as the static mark with its word, as the Running row says.

`r` is the stamp's resting rotation, picked from the release ID so it never jiggles between renders: one of `-rotate-6`, `-rotate-3`, `-rotate-2`, `rotate-2`, `rotate-3`.

### Class constants

Screens use the constants in `leptoskit_cloud_app::style`, each documented there, for anything with a colour or a type style; a screen spells only layout (flex, gaps, widths) itself, and the exceptions above. The ones that carry the language:

| Constant                                                       | What it is                                                                                                                                                                                                                                                      |
| -------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `SHELL`, `TOP_BAR`, `RAIL`, `CONTENT`, `PAGE_NARROW`           | the frame: a 48px top bar (56px from `md`), a 224–240px rail from `md`, content to 1200px, one-column pages to 720px                                                                                                                                            |
| `RAIL_ITEM`, `RAIL_ITEM_CURRENT`                               | rail entries; the current one is outlined in ink and filled `sunken`, with `aria-current`                                                                                                                                                                       |
| `TAB_BAR`, `TAB`, `TAB_CURRENT`, `TAB_BAR_MARK`                | the phone's tab bar under `md`: 56px tabs, the current one in ink under a 3px ink mark                                                                                                                                                                          |
| `CARD`, `CARD_HEADER`, `CARD_TITLE`, `CARD_HEADLINE`           | cards and their heads                                                                                                                                                                                                                                           |
| `BUTTON_PRIMARY` + `BUTTON_PRIMARY_BLOCK`                      | sun, framed in ink, on its offset block                                                                                                                                                                                                                         |
| `BUTTON_SECONDARY`, `BUTTON_QUIET`, `LINK`, `LINK_LINE`        | a `control-line` frame; quiet actions and links underlined in coral, 2px at 0.22em, line by line, so a label that wraps is underlined on each line and its arrow stays with its last word (`LINK_LINE` is the drawn line for platforms without text decoration) |
| `INPUT`, `INPUT_ERROR`                                         | `sunken` with a `control-line` edge; an error is a 2px `bad` edge and the message under it with ✕                                                                                                                                                               |
| `CHOICE`, `CHOICE_SELECTED`                                    | options; chosen is a 2px ink outline on sunken with a drawn ✓ (the drop-ins draw the second pixel inside their 1px line)                                                                                                                                        |
| `SWITCH`, `SWITCH_CURRENT`                                     | the environment switcher's chips: every environment alike, whatever its kind; the one looked at in a 2px ink frame with a ✓                                                                                                                                     |
| `MINT_TAB`, `MINT_TAB_FACE`, `MINT_PIECE`                      | the Workings pill: quiet, a `control-line` edge, the mint piece its one colour                                                                                                                                                                                  |
| `UNDERSIDE` and its family                                     | the back of a card                                                                                                                                                                                                                                              |
| `COMMAND_LINE`, `CODE_BLOCK_PAPER`, `COPY_BUTTON`, `COPY_FACE` | commands in borderless sunken wells, with Copy as the shared language draws it: an ink frame on paper in the body face, 5.2em wide whether it says Copy or Copied, in a 44px target                                                                             |
| `NOTE`, `NOTE_LINE`, `NOTE_LABEL`, `NOTE_TEXT`                 | the margin note: a surface card with a `line` edge, a lilac pencil line and NOTE over its words                                                                                                                                                                 |
| `GROUP_LABEL`, `GROUP_LABEL_DANGER`                            | capitals labels; the danger one over the "Can't be undone" group, beside a drawn ✕                                                                                                                                                                              |
| `SKELETON`                                                     | a fixed shape on `sunken` while something loads; it never shimmers                                                                                                                                                                                              |

`style::document_css` adds what classes can't say: the focus ring, forced-colour rules, the drop-in screens restyled as the console (`DROP_IN`, `CHOSEN`), statuses that take no room until they speak (`SKIP`), and text wrapping (`WRAP`). Its rules find elements by class tokens, `aria-*` or `data-testid`, because the browser client drops other `data-` attributes after hydration.

## 5. Components

### Built-in leptoskit builders the screens use

`View`, `Text`, `Heading`, `Pressable`, `Button`, `TextInput`, `PasswordInput`, `Switch`, `ActivityIndicator`, `LinearProgressIndicator`, `ScrollView`, `Image`, `Vector` and `VectorPath`, `Grid`, `Wrap`, `Stack` and `Positioned`, `Divider`, `For`, `Show`, the toasts in `leptoskit::components::toast`, and `VirtualList` from `leptoskit_virtual` for logs. Clipboard writes go through `leptoskit_plugin_clipboard`; native sign-in through `leptoskit_plugin_web_auth` and `leptoskit_plugin_passkeys`; push through `leptoskit_notifications`; QR codes from `leptoskit_auth::client::qr`, which already draws them as `Vector` paths.

The generated iOS, macOS and Android apps draw `Switch`, `Checkbox`, `Radio`, `Slider`, `LinearProgressIndicator` and `ActivityIndicator` (`MobileWidgetControls.swift`, `NativeWidgetRenderer.kt`), although the component reference's "Backend availability" paragraph still says they don't; that paragraph needs updating. The cloud uses the real `Switch` for every on/off choice, `ActivityIndicator` for busy buttons and `LinearProgressIndicator` for quota bars. Its size boxes, choice rows and steppers are built from `Pressable` and `View` with the right `role` and `aria_*` props, because they show a price under each option, which no radio widget does. Every control is a tap target; none needs a gesture, which also suits that pan gestures don't reach the web or the generated apps yet.

### From `leptoskit_admin`

The admin's look carries over; its behaviour doesn't, because the admin wires drawers, confirms, copying and live updates in `crates/leptoskit_admin/assets/admin.mjs`, which the cloud can't use. Recommendation for UI 1: move the admin's look-only builders into a small shared crate (`leptoskit_design`, unpublished at first), with behaviour as signals in Rust, so the two products can't drift and the admin can later drop its script.

| Piece                                       | File in `crates/leptoskit_admin/src`                                                                       | Use in the cloud                                              |
| ------------------------------------------- | ---------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------- |
| Tokens and class constants                  | `style.rs` (`tokens_css`, `CARD`, `BUTTON_*`, `MINT_TAB`, `UNDERSIDE`, `CODE_BLOCK_PAPER`, `NOTE`, `CHIP`) | the base of `leptoskit_cloud_app::style`, renamed `--cloud-*` |
| `status_word`, `Tone`                       | `components.rs`                                                                                            | every state word                                              |
| `card`, `Card`                              | `components.rs`                                                                                            | the front of `TurnCard`                                       |
| `mint_tab`                                  | `components.rs`                                                                                            | the Workings door on every card                               |
| `raised`                                    | `components.rs`                                                                                            | primary buttons, the sheet                                    |
| `margin_note`                               | `components.rs`                                                                                            | first-run notes                                               |
| `meter`, `bar`                              | `components.rs`                                                                                            | storage, quota, cost against cap                              |
| `code_block`, `paper_code`, `code`, `prose` | `components.rs`                                                                                            | commands, TOML, Kubernetes objects, logs' code                |
| `fact`, `tabs`, `empty_mark`                | `components.rs`, `screens/mod.rs`                                                                          | "Now running", log tabs, empty states                         |
| `line_chart`, `sparkline`, formatters       | `charts.rs`                                                                                                | spend against cap; `bytes`, `count`, `milliseconds`           |
| `Drawer`, `Station`, `Body`                 | `workings.rs`                                                                                              | the stations on a card's back and the full workings           |
| `mark`                                      | `shell.rs`                                                                                                 | the top bar                                                   |

### New components

Each lists its props and every state. "Focused" is the wrapper ring from §4 on every pressable and isn't repeated.

| Component            | Props                                                                                                                                                      | States                                                                                                                                                                                                                                                                                  |
| -------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ReleaseSheet`       | number, environment, source (upload digest, commit and message, starter, rollback of `n`), lines, totals, fine print, signature, overall stamp, stage rail | draft (unsigned), signing, queued, building, migrating, rolling out, live, superseded, failed { stage, blocker }, cancelled, unknown (§9.3)                                                                                                                                             |
| `SheetLine`          | target kind and icon, title, detail, where, cost, progress (done, total, label), stamp                                                                     | planned, in progress (with progress), stamped, failed (with the blocker's one-line reason), skipped (with why)                                                                                                                                                                          |
| `StageRail`          | the five stages, each pending, current { elapsed }, done { duration }, skipped { why }, failed                                                             | per station as listed; the rail itself `role(List)`, the current station `aria_current`                                                                                                                                                                                                 |
| `Stamp`              | kind, time, place, rotation, size (`line` 20px tall, `sheet` 44px tall)                                                                                    | entering (lands once), at rest, faded (`opacity-60` on superseded sheets)                                                                                                                                                                                                               |
| `Signature`          | signer, via (web, terminal and host, token and its client), time                                                                                           | unsigned (the **Sign and ship** button on a dotted line), signing (busy), signed                                                                                                                                                                                                        |
| `Seal`               | wallet short address, item count                                                                                                                           | waiting, preparing, signing { n of m }, sealed, declined, expired, wrong wallet, low balance, sent and unconfirmed                                                                                                                                                                      |
| `TurnCard`           | front, back, card ID, `turned` signal, full-workings link                                                                                                  | front, turning, back                                                                                                                                                                                                                                                                    |
| `BlockerPanel`       | blocker, stage, detail, who can act                                                                                                                        | one per blocker (§9.4); actions disabled with a reason for roles that can't act                                                                                                                                                                                                         |
| `Topology`           | processes, routes, database, devices (from the release's spec and the runtime's observation)                                                               | per node: running, asleep, waking, rolling out { from, to, ready of total }, crashing { restarts }, stopped at cap, unknown                                                                                                                                                             |
| `CostMeter`          | spent so far, forecast, cap, plan, updated at                                                                                                              | under cap, forecast over cap (warn), cap reached (bad), free plan (quota bars instead), stale (no sample for 30 min)                                                                                                                                                                    |
| `Receipt`            | lines (label, quantity, unit price, amount), included credit, total or range, cap                                                                          | estimating, estimated, changed (mint wash on changed lines), stale (estimate older than the last change), error                                                                                                                                                                         |
| `SizePicker`         | sizes with CPU, memory and hourly price, selected, plan                                                                                                    | per box: selected, available, locked by plan (with the plan that unlocks it)                                                                                                                                                                                                            |
| `Stepper`            | label, value, minimum, maximum                                                                                                                             | default, at minimum, at maximum, disabled { reason }                                                                                                                                                                                                                                    |
| `Toggle`             | label, on, description                                                                                                                                     | on, off, disabled { reason }; a labelled row around the real `Switch`, the whole row pressable                                                                                                                                                                                          |
| `ChoiceRow`          | options, selected                                                                                                                                          | per option selected or not; `role(Role::RadioGroup)` with `Role::Radio` children, arrow keys move                                                                                                                                                                                       |
| `ChangeSlip`         | pending changes, cost delta, effect sentence, TOML to paste                                                                                                | hidden (nothing pending), pending, applying, applied, failed                                                                                                                                                                                                                            |
| `LogView`            | source (events, build, runtime), process filter, time range, query, follow                                                                                 | loading, following, paused { new lines }, empty, ended, older lines expired (retention), disconnected                                                                                                                                                                                   |
| `CommandBlock`       | commands                                                                                                                                                   | idle, copied (for 2s, announced), refused (the button says "Copy" again, as it can be pressed again, and a visible line under the well says what happened, "Couldn't copy: the browser said no. Select the command to copy it by hand.", until the next Copy); a group named "Terminal" |
| `ListeningChecklist` | items                                                                                                                                                      | per item pending, active (pulsing dot), done, failed; the admin's listening empty state, generalised                                                                                                                                                                                    |
| `DnsRecords`         | records (type, name, value), last check                                                                                                                    | per record not found, found but different (shows what the cloud saw), matches                                                                                                                                                                                                           |
| `ConfirmPanel`       | sentence, what's lost, confirmation text, action                                                                                                           | ready, typed text doesn't match, busy, done, failed. Inline in the page, never an overlay                                                                                                                                                                                               |
| `StepList`           | steps from the store report (`publish::steps::Step`: store, by, what, url, fields, why, done when)                                                         | per step to do, done (detected), done (marked), not now; per list "n of m done"                                                                                                                                                                                                         |
| `StoreTile`          | store, connection, last release and its stamp, doctor summary                                                                                              | not connected, connected, needs attention, checking                                                                                                                                                                                                                                     |
| `DoctorList`         | checks                                                                                                                                                     | per check ready, warning, blocks, checking                                                                                                                                                                                                                                              |
| `OnceValue`          | value, what it is                                                                                                                                          | shown, copied, dismissed (gone for good)                                                                                                                                                                                                                                                |
| `PlanChoice`         | plans from the catalogue, chosen, what "none" is called when optional, days, days label                                                                    | none chosen, a plan chosen (its days appear), days wrong (✕), disabled while sent; a radio group, and Escape closes its form                                                                                                                                                            |
| `ShippingChip`       | releases in flight                                                                                                                                         | hidden, one, several                                                                                                                                                                                                                                                                    |
| `EnvRow`             | environments, selected                                                                                                                                     | every environment alike (`SWITCH`), whatever its kind, named by its name alone; selected: a 2px ink frame and a ✓ (`SWITCH_CURRENT`)                                                                                                                                                    |
| `OfflineChip`        | last update time                                                                                                                                           | hidden, offline, back online (2s, announced)                                                                                                                                                                                                                                            |
| `QrCode`             | URL                                                                                                                                                        | at rest; always paired with the URL as text and a copy button                                                                                                                                                                                                                           |

## 6. Voice

The admin's voice (admin-design §8) holds: plain, second person, present tense; the number or outcome first; things named as they are in the code; buttons are verbs with objects; destructive confirms say exactly what's lost; no apologies, no exclamation marks; success is quiet. The cloud adds:

- **Releases ship, and people sign off.** "Sign and ship v42", "Signed off by Ana Lima", "Ship v41 again" (a rollback), "Stop building v42" (cancel). Never "deploy succeeded", "execute", or "trigger". Until the release sheet is built, the console names what ships by the CLI's noun, a **deployment** (`lk cloud deploy`, `lk cloud deployments`): "Nothing has shipped yet", "the next deployment". The verb is **ship** in sentences and **deploy** only where it names the command.
- **Replicas are instances.** "Instances: up to 1", "1–3 instances": never "copies", since a preview is a copy of an app and every command has a Copy.
- **Stamps are one or two words**, the same everywhere: `QUEUED`, `BUILT`, `MIGRATED`, `ROLLED OUT`, `LIVE`, `UPLOADED`, `IN REVIEW`, `RELEASED`, `WAITING`, `SKIPPED`, `CANCELLED`, `SUPERSEDED`, `FAILED`, `UNKNOWN`, `SEALED`, and as built `APPROVED` (/device) and `TRIAL` (a granted trial plan).
- **Money is ranges and arithmetic, never adjectives.** "$4.00 – $12.00 a month", not "from just $4". "+$4.00 a month" for a change, in ink, never red; only crossing your cap is a warning. Free things say what they are: "Free on Hobby; sleeps when idle".
- **Limits are stated where they bite.** "The first request after sleeping waits while it starts: 1.2s last time." "A rollback doesn't touch the database." "Play review takes hours to days; nothing here can speed it up."
- **When the cloud doesn't know, it says so, and what it's doing about it.** "The cloud lost contact with the worker during rollout. It's checking what's actually running before it says more." Never guess a failure.
- **Who can act is named.** "Only owners and billing members can raise the cap: Ana Lima, Ben Ode."
- **Never an unnamed "we".** A sentence names who acts: the cloud, LeptosKit Cloud, this cloud's operators, a role, or the person; or it says what happens, with no actor at all: "A code is on its way to ana@example.com.", "An email goes to ana@example.com when you're let in.", "The cloud keeps only a hash." The drop-ins' own "We sent a code …" sentences are reworded in Cloud's `Messages`, and the command line and the server's refusals follow the same rule.

## 7. Sign-up and sign-in

People come from three places: the public site's **Start** link, a link the CLI printed, and an invitation. All three land on one screen; there's no separate sign-up page, because the only difference is whether an account exists, and the server knows that, not the person.

The operations here are the client functions of `leptoskit_auth` (`providers`, `sign_in_with_provider`, `send_code`, `verify_code`, `passkey_sign_in`, `wallet_apps`, `wallet_sign_in`, `merge_offer`), then the cloud's `account::whoami` and `account::organizations`.

### 7.1 `/sign-in`

**Purpose**: get a developer in with one press, or back to the terminal that sent them.

**As built (December 2026).** The sheet is "Sign in" in the first-run display size (`DISPLAY`), one sentence ("One account for your apps' servers, databases and domains. New here? Signing in makes your account."), three ✓ lines of what the cloud does, then an Email field and **Email me a code** (the sun primary), **Use a passkey** as a link, and the providers the cloud has configured; fine print about the Terms and the Privacy notice closes it. There is no signature line and GitHub isn't the primary: email works everywhere, and the sketches below stay the direction for when providers are the common path. Its SSO step ("Acme signs you in with Okta.") runs before a code is sent.

The card is a sheet (§9 primitives: sheet paper, ruled lines, the offset block). The place you sign up is its signature line, so the product's one gesture is the first thing anyone does.

```text
Desktop: centred on --cloud-paper, max-w-md          Phone: the same sheet, full width less px-4

┌──────────────────────────────────────────────────┐
│ ◰ LeptosKit Cloud                                 │
│                                                   │
│ Sign here.                         ← hand, 36px    │
│ One account for your apps' servers, databases,    │
│ over-the-air updates and store releases.          │
│ ───────────────────────────────────────────────── │  ← --cloud-rule, 1px View
│ ✓ A server and database for one app, free         │
│ ✓ Every release can be rolled back                │
│ ✓ A spend cap from the first minute               │
│ ───────────────────────────────────────────────── │
│ [ Continue with GitHub                        ]▌  │  ← primary, raised, h-11 (h-12 on phones)
│                                                   │
│ [ you@example.com             ] [ Email me a code ]│  ← secondary; wraps under the field on phones
│                                                   │
│ Passkey  ·  Google  ·  Solana wallet               │  ← quiet buttons, only those that can work here
│ ───────────────────────────────────────────────── │
│ By continuing you accept the Terms and the        │  ← fine print, `LABEL`
│ Privacy notice.                                   │
└──────────────────────────────────────────────────┘
```

- **Components**: the sheet classes (`SHEET`, `SHEET_BLOCK`, `SHEET_RULE` in §9.2), `raised(Button)`, `TextInput().autocomplete("email")`, quiet `Pressable` links with icons, `Text` for fine print.
- **Order and emphasis**: GitHub is the primary button. Email code is the full-width secondary path. Passkey, Google and Solana wallet are a quiet row: **Passkey** only when the platform has passkeys, **Solana wallet** only when `wallet_apps()` finds one (never on native apps until §19 gap 6 lands), **Google** always. For a returning person whose last method was a passkey (remembered on the device, not the identity), the heading becomes "Welcome back." and **Sign in with your passkey** is the primary button, with GitHub second.
- **From the terminal** (`?next=/device?user_code=…`): a margin note under the heading (`NOTE`: a surface card with a lilac pencil line, `screens::sign_in`): "Your terminal is waiting. Sign in, then approve it."
- **Single sign-on**: **Email me a code** first asks auth whether the address is at a domain an organisation proved whose single sign-on is on (`POST /auth/sso/lookup`), and shows "Checking…" while it asks. When one is, the sign-in ways give way to one group: "Acme signs you in with Okta.", **Continue with Okta** (primary, raised; "Opening Okta…" while it opens), then **Email me a code instead** and quiet **Use another address**. Without an answer, the code goes out as before. A provider that comes back without signing in is named "Single sign-on".
- **States and copy**:
  - GitHub busy: the button reads "Opening GitHub…" with a spinner.
  - Provider came back without signing in: "GitHub didn't sign you in: the request was cancelled. Try again, or use another way."
  - Invalid email: under the field, bad colour with ✕: "That doesn't look like an email address."
  - Rate limited (the auth layer's limits): "Too many tries from this network. Try again in 12 minutes."
  - An account with this email signs in another way (`merge_offer`): "ana@example.com already has an account that signs in with GitHub. Continue with GitHub to add this way to it."
  - Offline: the buttons are disabled and one line says "You're offline. Signing in needs a connection."
- **Motion**: none beyond the press. The sheet is already on the desk.

### 7.2 `/sign-in/email`

The same sheet. "Check your email" (hand). "A code is on its way to ana@example.com. It works for 10 minutes." One `TextInput().autocomplete("one-time-code")` labelled "Code from the email", **Continue** (primary), then quiet **Use a different email** and **Send a new code** (pressable during its 30-second wait, with nothing beside it, so the row never rewraps and the button keeps its place and focus; a press during the wait shows a muted line under the buttons, "You can send a new one in 0:24.", counting down, then "You can send a new one now.", and says it once through a status nobody sees that empties after 3 seconds; the end of the wait is said too, to whoever pressed. The lede stays the same sentence whichever code is newest, so nothing under it moves for any address; once a new code goes, the same muted line under the buttons says "A new code is on its way. Enter the newest code." until a press in the next wait, which puts "Enter the newest code." before the wait in the same words as before ("Enter the newest code. You can send a new one in 0:24."), and "A new code is on its way to ana@example.com. Enter the newest code." is said once the same way. From then on the code field is described by a hidden "Enter the newest code." that holds still (`sign-in-newest`, `aria-hidden`, as the line says it already), not by the line that counts down, so coming back to the field never reads out a time that has moved on. The words a press says are made as they're said, so they name the second the line shows, and say the time in words ("You can send a new one in 24 seconds.", `said_wait_words`), since a reader says "0:24" as a clock time; the line itself is read the same way, only its clock figure hidden from reading while it counts and the time in words beside it on the same line (`wait_line`), so a touch reader finds the line where it's seen. The drop-ins say it the same way (`Messages::resend_wait_said`). The hidden status keeps its words on one line (`style::SR_ONLY` and `document_css`), so a reader that reads wrapped hidden text runs no words together. The drop-ins do the same, under their buttons, though their figures are in the text face: `own_look` can't set a part's numbers apart). Cloud names who acts, never an unnamed "we": "A code is on its way", "An email goes to … when you're let in", "Couldn't load the project.", "LeptosKit Cloud can't be reached."

- Wrong or expired code: "That code didn't match, or it has expired. Check it and enter it again, or send a new one."
- Success: to `next`, or `/welcome` for a new account, or the last organisation.

### 7.3 The first thirty seconds: `/welcome`

Sign-up creates the person's account and a personal organisation whose slug comes from the GitHub login or the email's local part (`ana`, then `ana-2` if taken). `/welcome` shows once, as a short sheet, and asks one question:

**As built (December 2026).** The sheet is "Ship your first app" (`DISPLAY`), a greeting ("Hello, ana. Your projects live at `…/ana`.", or, when the name is too short, that an address needs 3 characters or more), **Your projects →** and **Change your username →** (so the way on is on the first screen at every width; when the username is a stand-in made from the email, changing it comes first, otherwise the projects do; on a phone **Start with an empty project →** sits between them), then the two terminal steps (`GetStarted`: make an app, launch it, each step's title over a 13px caption), then the plan on its own card under the Plan eyebrow, as Billing shows it (`plan_terms`), then from 768px the other way in, **Or start with an empty project →** (New project). The way on is said once, under the greeting. A link to the Projects page says "Projects in {org} →" where it names the organisation and "Your projects →" where it doesn't. An organisation with no projects has the same order (§10.1), so a first run reads alike wherever it starts. There are no answer buttons and no "Look around first": the steps are the answer for someone with an app and someone without, and the projects page offers the empty project.

```text
┌ sheet ───────────────────────────────────────────┐
│ Hello, Ana.                         ← hand, 36px   │
│ Your projects live at cloud.leptoskit.dev/ana.    │
│ You're on Hobby: free, one project, and nothing   │
│ here can charge you until you add a card.         │
│ ───────────────────────────────────────────────── │
│ Do you have a leptoskit app already?              │
│                                                   │
│ [ Yes, ship it from my terminal ]▌                 │ → /ana/new?path=terminal
│ [ Not yet, ship a starter       ]                 │ → /ana/new?path=starter
│                                                   │
│ Look around first                                 │ → /ana (quiet)
└──────────────────────────────────────────────────┘
```

Second by second: 0, the account and organisation exist; about 3, they've read two sentences and answered; by 30, they've either pressed **Ship** on a starter and are watching its sheet write itself, or they're looking at two commands and a page that's listening for their terminal. Nothing else is asked: no team name, no plan picker, no tour, no passkey prompt. "Add a passkey for one-touch sign-in" waits in **To do** until the first release is live.

People who arrived from `lk cloud login` skip `/welcome`: they go straight to `/device`, whose sheet starts with "Your account is ready." so the step isn't lost.

### 7.4 `/device`: approve a terminal

**Purpose**: let the person who ran `lk cloud login` approve it, and make approving someone else's code hard to do by accident.

```text
┌ sheet, max-w-md ──────────────────────────────────────┐
│ SIGN IN A TERMINAL                         ← group label│
│ Does your terminal show this code?                     │
│                                                        │
│            WDJB-MJHT              ← mono, text-3xl      │
│                                                        │
│ ────────────────────────────────────────────────────── │
│ The leptoskit CLI (lk cloud login) asks to act         │
│ as Ana Lima (ana@example.com):                         │
│   • see your organisations and projects                │
│   • ship releases and change settings                  │
│   • publish to the stores you've connected             │
│ Started 40 seconds ago, near Berlin, Germany.          │ ← §19 gap 7
│ ────────────────────────────────────────────────────── │
│ Only approve a code you started yourself, just now.    │
│ [ Approve this terminal ]▌        Not me, deny          │
└────────────────────────────────────────────────────────┘
```

- **Without a code** (`/device`): one field, "Enter the code your terminal shows", that accepts lower case and a missing dash, and **Continue**.
- **Components**: sheet, `Text` for the code with `accessibility_label("W D J B, M J H T")`, `raised(Button)`, quiet deny, `Stamp`. Signed out, it redirects to `/sign-in?next=…` and comes back.
- **Operations**: `leptoskit_idp::client::use_device_request` (the app, its scopes and the code) and `decide_device`; the scope list is the idp's scope descriptions (`ScopeDescription`), which the cloud registers in plain words.
- **After approving**, an Approved stamp (good) lands on the sheet, then "Your terminal is signed in" and "Back in your terminal, carry on with the next command. Ran only `lk cloud login`? In the app's folder:", then what to run by folder: an app not on this cloud yet launches (`lk cloud launch`, and where `--org` takes it); when the organisation has projects, a project made in the console is linked, then deployed (one `CommandBlock`, its slug in place of `<project>`, and its organisation's in place of `<organisation>` unless the account has only one), since launching would make a second project; a folder already linked deploys. **Go to your projects** ends the sheet (**Go to your organisations** with several). Signed in, the masthead's lockup leads into the console from every state of the page. The console calls `lk cloud login` "signing in" everywhere (Get started's "sign in once", the project and environment pages' "sign in and link … once"), never "connecting".
- **Denied**: "Denied. Your terminal will say so. If you didn't start this, someone may have sent you the link; you don't need to do anything else."
- **Expired or used**: "This code has expired. Run `lk cloud login` again for a new one." / "This code was already used."
- **On a phone**: the CLI can print `verification_uri_complete` as a QR code in the terminal; scanning it opens this page in the cloud app (a universal link), where approving is one press.

### 7.5 Invite-only: `/invitations`

On a cloud that runs invite-only, a signed-in person who isn't admitted yet (`whoami.admitted == false`) is sent here from every console page, and sees nothing else of the console. The sheet has two ways in, the stronger first:

```text
┌ sheet ─────────────────────────────────────────────────┐   ┌ sheet, once joined ──────────────────────────────────┐
│ ◰ LeptosKit Cloud                                      │   │ ◰ LeptosKit Cloud                                    │
│ Enter your invite code.                                │   │ You're on the waitlist.                              │
│ This cloud is invite-only. Signed in as ana@… — enter  │   │ You joined on 1 December 2026. An email goes to      │
│ your invite code to create your workspace.             │   │ ana@example.com when you're let in.                  │
│ Invite code  [ lki_…                              ]    │   │ ╱WAITING╱                                            │
│ [ Redeem invite                                   ]▌   │   │ ──────────────────────────────────────────────────── │
│ Or redeem from your terminal: $ lk cloud invite …      │   │ Have an invite code? It lets you in now.             │
│ ────────────────────────────────────────────────────── │   │ Invite code  [ lki_…                            ]    │
│ No code? Join the waitlist, and an email goes to       │   │ [ Redeem invite                                 ]▌   │
│ ana@example.com when you're let in.                    │   │ Sign out                                             │
│ [ Join the waitlist ]                                  │   └──────────────────────────────────────────────────────┘
│ Sign out                                               │
└────────────────────────────────────────────────────────┘
```

- **Redeem** (`redeem_cloud_invite`): Enter submits. An empty field says "Enter your invite code." under it. A code that's unknown, used, revoked or expired, or issued for another address, says so in plain words under the field (✕).
- **A plan that can't be applied** (`plan_not_applied`, when the organisation already has a plan of its own) isn't an error: a polite note under the field names both plans and says "The code wasn't used up."
- **Join the waitlist** (`join_waitlist`): a secondary button under a rule, with the address the "you're in" mail goes to in the sentence above it, so people know where to look. Joining again keeps the place. If the answer says they're in already, the console opens. `email_required` and `waitlist_closed` are said in plain words under the button.
- **Waiting** (`whoami.waitlisted`, or the join's answer): the heading says so, the sentence says since when (`joined_at`, in the console's `1 December 2026` form) and where the mail goes, and an info-toned `WAITING` stamp (label "Waiting since 1 December 2026") marks the sheet. The invite code stays, because an invite still lets them in; nothing else is offered. `whoami` says only that they wait, not since when, so the live page asks once by joining again, which changes nothing for someone on the list and answers the date; until then the sentence leaves the date out.

## 8. New project: `/<org>/new`

**Purpose**: get from nothing to a live URL by whichever path fits.

**As built (December 2026).** The page title is "New project", with "Two ways in. Both make a project in {org}, with a production environment." Two cards, side by side from `xl` and ending level: **From your terminal** (`GetStarted`: make an app, launch it) and **Start with an empty project** (Name, Slug with "Its address: `/{org}/…`", **Create project**). The starter and GitHub cards wait for their operations; below `xl`, where the cards stack, a quiet "Start with an empty project ↓" jumps to the form (the words Welcome and an empty organisation use on a phone, with a drawn arrow pointing down the page, after the underline like every link's arrow). The slug's hint states its rule up front: "3 to 40 lower-case letters, digits and hyphens. Its address: …" (before a slug, and while the one typed is refused, an example's: "such as `my-app`; its address is then `/{org}/my-app`", never an address that can't exist).

**At a limit** (New project at the plan's project limit, and New organisation at the limit of organisations one person may make; one pattern for both, and for any form a limit will refuse):

- **Said before anyone types, in the head.** Under the lede (New project's page head, before the "↓" jump; New organisation's form head), a warning in two parts, a group named for its state ("At the plan's limit"): the state in the warning's colour, then the plain fact in ink, "At the plan's limit: full has 3 of the 3 projects the Hobby plan allows, so a new one would be refused." (the same sentence the server's refusal uses, `billing::projects_at_limit`, `OrganizationRoom::at_limit`; "without a paid subscription" only where the cloud sells one); then, 12px under it in ink-2 at the sentence's inset (22px), what makes room, by role and by what the cloud sells or its operators grant (`billing::project_room`, which the server's refusal says too, naming commands where the console names pages), and links to where to act, in one row that wraps ("Projects in full →", "Plans in Billing →" where the cloud sells one, "Grant full another plan in Operator →" for an operator, or each organisation's "Organisation settings of Acme Inc →", where Delete is, at the end of General); while the warning links the projects, the page's own foot link to them is hidden. New organisation's form draws it with `style::AT_LIMIT` (8px of room on every side, set out into the card's margin so the words keep the form's edge), New project's page with `AT_LIMIT_PAGE` (the same room, set out on the left only, as it isn't in a card), both with `AT_LIMIT_WAY` and `AT_LIMIT_LINKS`: 8px clear of the lede, the links' tap height taken back below them. The group is named for the state and described by the fact (without its state word) and the way, so the name isn't said twice. On New project's page, where it isn't in a card, the warning is as wide as its words (the 560px measure and its room), so its ring doesn't run past the cards under it, and the ↓ jump sits a step clear of its links, as the page's own. Opening New organisation at the limit takes focus to the warning, not to Name, so it's heard first and no phone keyboard rises for a form that would be refused; the Name field is described by the first sentence. At the limit, New project's "Start with an empty project ↓" takes focus to that form (its card, named for it), ringed on its edge as the warning is, not into Name.
- **The form stays, quieter.** Create stays pressable (the console never disables a form's button) but is the framed secondary, not the sun primary, and is described by the first sentence only, so it's heard once and short. This departs from "the one action a screen exists for is the primary" (§4) on purpose: at a limit the screen's action would be refused, and a sun button would invite the press the warning says won't work. On Your organisations, "New organisation" is framed for the same reason, with a quiet line under the heading ("You've made 3 of the 3 organisations one person may make without a paid subscription, so a new one would be refused.", its figures in mono) that describes it; the line goes while the form is open, which says it in full. For the shared Working register to rule on.
- **A refused press.** The refusal is short, in the place kept for it over the buttons ("The project wasn't created: full has 3 of the 3 projects the Hobby plan allows."), and ends with a quiet "How to make room ↑", the same-page jump back up, the twin of "↓": it takes focus to the warning, which shows the dashed focus ring where focus was sent (`[data-testid=lands-here]:focus`, on the group's own edge with 8px corners, set only by the jump and the opener and cleared as focus leaves, so a later click on its words draws none), since a tap doesn't show `:focus-visible`, and stops 24px under the top bar, so the ring isn't cut. Focus goes to Create (from a field too, so a phone's keyboard goes), which then is described by nothing more, so the limit isn't heard twice, and the button row is scrolled back into view (`Reveal`, 16px clear of the tab bar), since the refusal pushed it down.

```text
Desktop (lg and up): three equal cards in a row, grid-cols-3 gap-4

Ship an app                                                   ← hand, 36px
Three ways in. Each ends the same way: a signed release sheet and a live URL.

┌ From your terminal ─────────┐ ┌ A starter, in one press ────┐ ┌ From GitHub ────────────────┐
│ For an app you already have. │ │ No code yet? Ship a starter  │ │ Ship a repository you        │
│                              │ │ and change it later.         │ │ already have on GitHub.      │
│ $ lk cloud login        Copy │ │ ◉ Postgres and sign-in       │ │                              │
│ $ lk cloud launch       Copy │ │   lk new --db postgres --auth │ │ [ Connect GitHub ]           │
│                              │ │ ○ SQLite                     │ │                              │
│ This page follows along:     │ │   lk new --db sqlite         │ │ GitHub asks which            │
│ ● Approve your terminal      │ │ ○ No database                │ │ repositories the cloud may   │
│ ○ Run lk cloud launch        │ │   lk new                     │ │ read: only those are read.   │
│                              │ │ Name  [ first-app      ]     │ │                              │
│                              │ │ Free on Hobby; sleeps when   │ │                              │
│                              │ │ idle.                        │ │                              │
│                              │ │ [ Ship first-app ]▌          │ │                              │
└──────────────────────────────┘ └──────────────────────────────┘ └──────────────────────────────┘

Phone: one column; the starter card first (the only path that works without a computer), then
GitHub, then the terminal card titled "On your computer". `?path=` puts that card first and
collapses the other two to one-line rows ("Or: from your terminal ›").
```

- **Components**: `TurnCard` fronts for the three cards (each has a back: the terminal card's back is the `[cloud]` table launch will write; the starter's back is the template's `leptoskit.toml`; GitHub's back is the permissions the GitHub App asks for), `CommandBlock`, `ListeningChecklist`, `ChoiceRow` for starters, `TextInput` for the name (validated against the slug rule as you type: "Starts with a letter; letters, digits and dashes; 3 to 40 characters"), `raised(Button)`.
- **Key classes**: cards `CARD` + `min-h-[360px]`; the starter's command line under each choice in `CODE` with `text-[var(--cloud-ink-3)]`.
- **Operations**: `account::organizations`; `projects::projects` (live, to notice a new project); `projects::create_project`; `deployments::deploy` with `template { name }`; `billing::estimate` for the starter's cost line; `deployments::deployments` and `deployment_events` (live) once a release exists.

### 8.1 The starter path

The starters are the `lk new` templates the cloud offers (contract `template { name }`), at most three, each shown with the command that makes it, so the person learns the CLI while skipping it. **Ship first-app** creates the project and its production environment, starts a release from the template, and moves to `/<org>/first-app/production/1`, where the sheet writes itself (§9) already signed: "Signed off by Ana Lima, from the web". From press to sheet is one round trip; there is no confirm step, because nothing it does costs money on Hobby or touches anything that exists.

When it's live, the sheet's **What to do next** starts with **Get the code**: `lk cloud project clone first-app`, which downloads the source the cloud generated and writes `[cloud] project = "first-app"`, so `lk deploy` works from there. (The contract has no clone yet: §20.)

### 8.2 The terminal path, and the page coming alive

The terminal card listens from the moment the page opens. It reacts only to what the API actually sees, so each step it shows is real:

| The terminal prints                                                                   | The page does                                                                                                                                                                                                                      |
| ------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `lk cloud login` opens the browser                                                    | `/device` (§7.4); after approval the card's first item ticks: "✓ Terminal signed in: ana-mbp, lk 0.9.0"                                                                                                                            |
| `lk cloud launch` lists what it found and the monthly estimate, then "Ship it? [Y/n]" | the second item is marked current with a filled dot ("Run `lk cloud launch` in your project"); the API hasn't seen anything yet, so the page says nothing it doesn't know                                                          |
| "Created project notes (production)"                                                  | **the card turns into the release sheet in place**: the header writes `notes · production · v1`; the lines write in one after another (Server, Database, each service, Web assets, Over the air), then the cost and the fine print |
| "Release v1 queued"                                                                   | the signature writes itself: "Signed off by Ana Lima, from the terminal on ana-mbp"; the stage rail lights `Queued`                                                                                                                |
| "Building…"                                                                           | the rail moves to `Building` with a running clock; the right column opens on the build log, streaming; the Server line shows "Building · step 3 of 6 · cargo build"                                                                |
| "Built in 4m 12s"                                                                     | `BUILT` lands on Server and Web assets                                                                                                                                                                                             |
| "Migrated 1 migration"                                                                | `MIGRATED` lands on Database                                                                                                                                                                                                       |
| "Live: https://notes-ana.leptoskit.app"                                               | `ROLLED OUT` on Server, then the sheet's big `LIVE` stamp lands across the signature; the URL appears under it in mono 20px with **Open ↗** and **Copy**                                                                           |
| "What to do next: …"                                                                  | the same list appears under the sheet (§9.9)                                                                                                                                                                                       |

The "turns into" is the card's `TurnCard` front being replaced by the `ReleaseSheet` with the write motion; no route change until the sheet exists, then the URL becomes `/<org>/notes/production/1` with `replace` so Back returns to `/new`.

For the first two rows to be richer (the lines written before the build, the `.env` names launch noticed), `create_project` has to carry what the CLI found. §20 asks for that; until then the lines appear when the release's plan arrives from `deploy`.

- **Waiting a long time** (10 minutes, nothing): the second item stops pulsing and a margin note says: "Still waiting. If `lk cloud launch` printed an error, it says what to fix. Check its first line too: it names the account it's signed in as."
- **First build**: a margin note beside the rail: "The first build has nothing cached, so it's the slowest one you'll see."

### 8.3 From GitHub

**Connect GitHub** goes to GitHub's app installation, where the person picks repositories, and comes back to `/<org>/new/github`: a filterable list (repository, private or public, last push), then the branch, then a **draft sheet** built from that branch's `leptoskit.toml` with its cost, fine print and a signature line. Signing ships `git { repository, commit }` at the branch head. Shipping on every push is a project setting for later, not part of the first release.

- No repositories granted: "GitHub gave the cloud no repositories. Choose some on GitHub ↗"
- No `leptoskit.toml` at the root of that branch: "`acme/site` has no `leptoskit.toml` at its root on `main`."
- The file doesn't validate: the validation error with its line, in a `paper_code` block, and "Fix it on GitHub, then press Check again."

None of this has operations in the contract yet (§20); build it after the other two paths.

## 9. The release sheet: `/<org>/<project>/<env>/<n>`

**Purpose**: one page that is the plan before a release, its timeline while it ships, and its record afterwards.

### 9.1 Layout

```text
Desktop, ≥ 1280px, with the right column open on the build log (content in 6 columns)

┌ content ──────────────────────────────────────────────────────┐ ┌ right column, w-[440px] ──────────┐
│ ‹ Releases                                                    │ │ Events   Build log   Runtime log   │
│ ┌ sheet ───────────────────────────────────────── [Workings] ┐│ │ ───────────────────────────────── │
│ │ RELEASE                               notes · [production] ││ │ 14:02:40 cargo build --release    │
│ │ v42                                                        ││ │   Compiling notes_server v0.4.0   │
│ │ 3f9c2e1  Add tags to notes                                 ││ │   Compiling notes_routes v0.4.0   │
│ │                                                            ││ │ …                                 │
│ │  ●────────●────────◐────────○────────○                     ││ │                                   │
│ │  Queued   Building Migrating Rolling out Live              ││ │                                   │
│ │  2s       4m 12s   0:03                                    ││ │ ● Following            Pause      │
│ │ ────────────────────────────────────────────────────────── ││ └───────────────────────────────────┘
│ │┃ WHAT SHIPS           WHERE                A MONTH         ││
│ │┃ Server               eu-central           $4.00–$12.00  BUILT
│ │┃  image 9a1f…c3 · 1–3 × s                                  ││
│ │┃ Service: search      eu-central           ≈ $0.24       BUILT
│ │┃  m · sleeps when idle                                     ││
│ │┃ Database             notes (shared)       included      ◐ Migrating
│ │┃  0007_add_tags                                            ││
│ │┃ Web assets           edge                 —             BUILT
│ │┃  412 kB · old assets kept for open tabs                   ││
│ │┃ Over the air: iOS    1,204 devices on store build 41      ○
│ │┃ Over the air: Android  873 devices on store build 43      ○
│ │ ────────────────────────────────────────────────────────── ││
│ │ After this release  $4.24 – $12.24 a month · cap $20 ✓ fits ││
│ │ This release's builds  6.1 Linux minutes · $0.03            ││
│ │ ────────────────────────────────────────────────────────── ││
│ │ WHAT THIS RELEASE WON'T DO                                  ││
│ │ • A rollback won't undo migration 0007_add_tags.            ││
│ │ • iOS devices on store build 38 need build 41 from the App  ││
│ │   Store before they get this.                               ││
│ │ • search sleeps when idle; its first request waits while it ││
│ │   starts (1.2s last time).                                  ││
│ │ ────────────────────────────────────────────────────────── ││
│ │ Signed off by  Ana Lima                    ← pen, hand 30px ││
│ │ from the terminal on ana-mbp · 14:02:11                     ││
│ │                                        Stop building v42    ││
│ └────────────────────────────────────────────────────────────┘│
└───────────────────────────────────────────────────────────────┘
  ┃ is the coral margin rule. The stamp column is the right edge of each line.
  When live, a large LIVE stamp lands at the bottom right, over the signature block,
  with "14:06:40 · eu-central" under the word and the URL beneath the sheet.
```

```text
Phone

┌──────────────────────────────┐
│ ‹ notes          [production] │
├──────────────────────────────┤
│ RELEASE             Workings  │
│ v42                           │
│ 3f9c2e1 Add tags to notes     │
│ Migrating · 0:03              │  ← the current stage in words
│ ● ● ◐ ○ ○                     │  ← dots only, labels in accessibility_label
│ ──────────────────────────── │
│ Server                 BUILT  │
│ eu-central · 1–3 × s          │
│ $4.00–$12.00 a month          │
│ ──────────────────────────── │
│ Database          ◐ Migrating │
│ notes (shared) · 0007_add_tags│
│ …                             │
│ ──────────────────────────── │
│ $4.24–$12.24 a month · cap ✓  │
│ ▸ What this release won't do (3)
│ ──────────────────────────── │
│ Signed off by Ana Lima        │
│ terminal on ana-mbp · 14:02   │
│ [ Stop building v42 ]         │
│ ──────────────────────────── │
│ Events   Build log   Runtime  │  ← the right column, as a section
│ …                             │
└──────────────────────────────┘
```

Lines appear in a fixed order: Server, each service, Database (with its migrations), Web assets, Over the air per platform, then each store. A line only exists when the release touches that target. On phones the fine print collapses to a disclosure (`aria_expanded`) after the first item.

### 9.2 Anatomy and classes

These go in `leptoskit_cloud_app::style`.

| Piece          | Classes                                                                                                                                                                                                                                                                                                         | Notes                                                                                                                                                                 |
| -------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `SHEET`        | `relative flex-col gap-5 rounded-[6px] border border-[var(--cloud-block)] bg-[var(--cloud-sheet)] px-4 py-6 sm:px-5 md:px-8 md:py-8`                                                                                                                                                                            | inside a `relative` wrapper whose first child is `SHEET_BLOCK`                                                                                                        |
| `SHEET_BLOCK`  | `absolute inset-0 translate-x-1 translate-y-1 rounded-[6px] bg-[var(--cloud-block)]`                                                                                                                                                                                                                            | `aria_hidden(true)`                                                                                                                                                   |
| `SHEET_RULE`   | `h-px w-full bg-[var(--cloud-rule)]`                                                                                                                                                                                                                                                                            | between sections, and under each line                                                                                                                                 |
| `SHEET_MARGIN` | `absolute top-0 bottom-0 left-3 md:left-5 w-px bg-[var(--cloud-coral)]` (planned)                                                                                                                                                                                                                               | the notebook margin; decorative, `aria_hidden(true)`                                                                                                                  |
| `SHEET_NUMBER` | `font-[var(--cloud-font-mono)] text-4xl leading-none text-[var(--cloud-ink)]`                                                                                                                                                                                                                                   | `v42` (planned)                                                                                                                                                       |
| `LINE`         | `flex-row flex-wrap items-start gap-x-3 gap-y-1 min-h-12 py-3`                                                                                                                                                                                                                                                  | phones: title and stamp on one row, the rest below (planned)                                                                                                          |
| `LINE_TITLE`   | `text-[15px] text-[var(--cloud-ink)]`                                                                                                                                                                                                                                                                           | (planned)                                                                                                                                                             |
| `LINE_DETAIL`  | `text-[13px] text-[var(--cloud-ink-3)]`                                                                                                                                                                                                                                                                         | digests shortened `9a1f…c3`, copyable from the back (planned)                                                                                                         |
| `LINE_COST`    | `w-[132px] text-end font-[var(--cloud-font-mono)] text-[15px] text-[var(--cloud-ink-2)]`                                                                                                                                                                                                                        | full width, start-aligned on phones (planned)                                                                                                                         |
| `STAMP`        | `flex-row items-center self-start rounded-[4px] border-2 px-1.5 py-0.5` + tone + rotation                                                                                                                                                                                                                       | tone: `border-[var(--cloud-good)] text-[var(--cloud-good)]` (`Tone::border`, `Tone::text`), and so on; words `STAMP_TEXT`, mono 13px (12px from `md`), `leading-none` |
| `STAMP_LARGE`  | `flex-row items-center self-start rounded-[4px] border-2 px-3 py-2` + tone + rotation                                                                                                                                                                                                                           | the word in mono at 20px, then time and place at 12px                                                                                                                 |
| `SIGNATURE`    | `text-[30px] leading-none text-[var(--cloud-pen)]`                                                                                                                                                                                                                                                              | the "via" line under it in the label style (`LABEL`)                                                                                                                  |
| `STATION_DOT`  | `h-3 w-3 rounded-full` + done `bg-[var(--cloud-ink)]`, current `border-2 border-[var(--cloud-coral)] bg-[var(--cloud-coral)]` (still: the label says "Running"), pending `border-2 border-[var(--cloud-control-line)]`, skipped `border-2 border-[var(--cloud-line)]`, failed `bg-[var(--cloud-bad)]` (planned) | each dot also has a glyph in its label: ✓, ●, ○, –, ✕                                                                                                                 |
| `STATION_LINK` | `mt-[5px] h-0.5 flex-1` + `bg-[var(--cloud-ink)]` behind done stations, `bg-[var(--cloud-control-line)]` ahead (planned)                                                                                                                                                                                        |                                                                                                                                                                       |

**The unsigned signature line** (draft sheets): "Sign here" in the label style (`LABEL`), then a dashed rule drawn as a `Vector` path (`Stroke::dashes(&[2.0, 4.0], 0.0)` in `--cloud-control-line`; §19 gap 8), then **Sign and ship v44** (primary, raised) and, under it, one sentence of consequence: "This ships to production now." Pressing it disables the button ("Shipping…"), sends the mutation with an idempotency key, and when the release exists the signature writes itself with the person's name. The draft sheet never ships offline: the button is disabled while `use_live_status()` isn't `Live`, with "Reconnect to ship" as its description, and these mutations don't use the offline queue.

**Who signed**: "from the web", "from the terminal on ana-mbp" (the CLI session's device name), or "by token `ci-deploy`, created by Ben Ode" for API tokens. The signer is recorded by the server from the caller's identity, never from an argument.

### 9.3 States

| State                     | Stage rail                         | Lines                                                                    | Bottom of the sheet                                                    | Actions                                | Announced (`aria_live`)                                   |
| ------------------------- | ---------------------------------- | ------------------------------------------------------------------------ | ---------------------------------------------------------------------- | -------------------------------------- | --------------------------------------------------------- |
| draft                     | all pending                        | planned, no stamps                                                       | the unsigned signature line                                            | **Sign and ship v44**, **Discard**     |                                                           |
| signing                   | all pending                        | planned                                                                  | button busy, "Shipping…"                                               |                                        | "Shipping v44" (polite)                                   |
| queued                    | `Queued` current, elapsed          | planned                                                                  | signature                                                              | **Stop v42** (quiet danger)            | "v42 queued"                                              |
| building                  | `Building` current                 | Server, services, web in progress ("step 3 of 6 · cargo build")          | signature                                                              | **Stop building v42**                  | "v42 building"                                            |
| migrating                 | `Migrating` current                | Database in progress, migration name                                     | signature; "Can't stop now: migrations are running."                   |                                        |                                                           |
| rolling out               | `Rolling out` current              | Server "2 of 3 ready"; others stamped                                    | signature                                                              |                                        |                                                           |
| live                      | all done, durations                | every line stamped                                                       | large `LIVE` stamp; the URL with **Open ↗** and **Copy**               | **Roll back to v41…**                  | "v42 is live" (polite)                                    |
| superseded                | all done                           | stamps at `opacity-60`                                                   | large `SUPERSEDED` stamp, "by v43 at 15:10" (a link)                   | **Ship v42 again** (a rollback to v42) |                                                           |
| failed { stage, blocker } | the failed station ✕, later ones – | the failing line `FAILED` with one line of reason; later lines `SKIPPED` | large `FAILED` stamp and the `BlockerPanel` (§9.4); "Serving now: v41" | the blocker's actions                  | "v42 failed while building: the build failed" (assertive) |
| cancelled                 | the station it stopped at, –       | lines not reached `SKIPPED`                                              | large `CANCELLED` stamp, "by Ana Lima at 14:03"                        | **Ship v42 again**                     | "v42 stopped"                                             |
| unknown                   | the station it was in, "?"         | the line in progress `UNKNOWN`                                           | the unknown panel (last row of §9.4)                                   | none but **Open events**               | polite                                                    |

A rollback's sheet differs in its lines, which is where honesty matters most:

- the header says "v44 · rollback of v41";
- **Server**: "image from v41 · nothing to build", and the `Building` station is skipped with "rollback";
- **Database**: "No change. A rollback doesn't touch the database: v42's migration `0007_add_tags` stays." The line is stamped `SKIPPED`;
- **Over the air**: "Devices go back to v41's interface.";
- **Stores**: "Store builds aren't recalled. Play keeps build 44 on the internal track." (stamped `SKIPPED`);
- the fine print adds: "If v41 can't read data v42 wrote, roll forward instead: fix it and ship v45."

### 9.4 Failure: blockers and what to do next

The failing line carries a `FAILED` stamp and one line of reason. The bottom of the sheet carries the `BlockerPanel`: a `bg-[var(--cloud-bad)]/10` panel with ✕ and a headline, the reason with real detail, a "Serving now: v41" fact, and the actions. Actions a role can't take are shown disabled, with who can take them named in the description. The reason sentence comes from the API's error detail; the copy below is the template.

| Blocker               | Stage       | Headline                                            | Why (example detail)                                                                                                                              | Next action                                                                                                                  |
| --------------------- | ----------- | --------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| `build_failed`        | building    | The build failed.                                   | `cargo build` stopped at `src/routes/notes.rs:42:17`: expected `String`, found `&str`. (The first error in the build log.)                        | **Open the build log at the error** · **Copy the error for an agent** · "Fix it and run `lk deploy`."                        |
| `builder_unavailable` | queued      | No build machine could take this release.           | Every builder in eu-central was busy or offline for 15 minutes. Nothing changed in production.                                                    | **Ship v42 again**                                                                                                           |
| `schema_incompatible` | migrating   | v41 can't run on the database this release wants.   | Migration `0007` drops `notes.body`, which v41 still reads. During a rollout both versions run, so v41 would break. Nothing was changed.          | "Ship it in two releases: first stop reading `body`, then drop it." **Read: changing a schema without downtime ↗**           |
| `migration_failed`    | migrating   | Migration `0007_add_tags` failed.                   | Postgres said: `column "tags" of relation "notes" already exists`. v41 is still serving. The migration log shows each statement that ran.         | **Open the migration log** · "Fix the migration, then ship again."                                                           |
| `not_ready`           | rolling out | The new version never became ready.                 | `/healthz` answered 503 for 5 minutes on 2 of 2 new processes. v41 served the whole time.                                                         | **Open the new processes' logs** (runtime logs filtered to v42) · **Ship v42 again**                                         |
| `quota_exceeded`      | queued      | This release needs more than Hobby allows.          | It asks for size `s`; Hobby runs size `xs` only.                                                                                                  | **Move to Pro** · "Or set `size = "xs"` under `[cloud.environments.production]` and ship again."                             |
| `spend_cap_reached`   | queued      | You've reached this month's $20 spend cap.          | New releases wait until the cap goes up or the month ends on 1 December. v41 keeps serving.                                                       | **Raise the cap** · for other roles: "Only owners and billing members can raise it: Ana Lima, Ben Ode."                      |
| `payment_required`    | queued      | The last payment didn't go through.                 | Stripe couldn't charge the card ending 4242 on 1 November.                                                                                        | **Update the payment method ↗** (the Stripe portal)                                                                          |
| `cluster_unavailable` | any         | The eu-central cluster isn't reachable.             | Its worker stopped checking in at 14:01. The cluster keeps running what it had (v41) on its own, but that can't be confirmed until it's back.     | **Ship v42 again** (enabled when the cluster reconnects) · **Status ↗**                                                      |
| `interrupted`         | any         | The release was interrupted. What runs was checked. | The worker stopped during the rollout. The cluster shows v41 serving and none of v42.                                                             | **Ship v42 again**                                                                                                           |
| `secret_unavailable`  | rolling out | A secret this release needs couldn't be read.       | `STRIPE_KEY` was removed after the build. v41 is still serving.                                                                                   | "Set `STRIPE_KEY` again, then ship again"                                                                                    |
| none yet: unknown     | any         | Whether v42 shipped isn't known yet.                | The worker went quiet during the rollout at 14:05. Before calling it failed, the cloud checks what the cluster runs. This can take a few minutes. | none; **Open events**. The contract's rule: an expired lease isn't proof the old process stopped, so the page never guesses. |

**Copy the error for an agent** copies a short Markdown block: the release, the blocker code, the first error with file and line, and the command to reproduce (`cargo build --release -p notes_server`). It's the agent-first idea at the moment it's most useful.

### 9.5 Cancel, roll back, ship again

- **Cancel** exists while a release is queued or building (the contract's rule). **Stop building v42** is a quiet danger button; pressing it expands a `ConfirmPanel` in place: "Stop v42? The build stops and nothing changes in production." **Stop v42** / **Keep building**. Then `cancel_deployment`, and the `CANCELLED` stamp.
- **Roll back** is signing a new sheet. **Roll back to v41…** (overview, live sheets) and **Ship v41 again** (superseded sheets) open `/<org>/<project>/<env>/ship?from=41`, a draft rollback sheet with the lines in §9.3, then `rollback`.
- **Ship again** (after a failure or cancel) opens `/<org>/<project>/<env>/ship?again=42`, a draft with the same source, then `deploy`. An upload source can be shipped again while the archive is kept; when it isn't, the draft says "This release's upload has expired; run `lk deploy` again."

Draft sheets need the plan (lines, costs, fine print) without shipping anything; §20 asks for a `preview_release` operation.

### 9.6 Workings: the back of the sheet

The mint tab in the sheet's corner (or `W`) turns the sheet over. Its back is a page on the ink underside with the admin's five-station rail:

| Station     | First sentence                                                             | What it shows                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     | Copy as                     |
| ----------- | -------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------- |
| **Declare** | "The parts of `leptoskit.toml` that shaped this release."                  | `[cloud]`, `[cloud.environments.production]`, `[db]`, `[services.*]`, `[app] platforms` and `[publish]`, with lines changed since v41 washed mint and marked `~`; then "Not from the file": scale set in the console, marked as differing                                                                                                                                                                                                                                                         | TOML                        |
| **Build**   | "What the build machine did, in order."                                    | each step with time and cache: fetch source `sha256:…` (2.1 MB), toolchain, `cargo build --release -p notes_server` (4m 02s, 78% cached), `leptoskit build --platform web` (38s), image `sha256:9a1f…` (64 MB), migrations found, and the **native fingerprint** with its decision: "Native inputs (Info.plist, AndroidManifest.xml, native plugins, host features) match store build 41, so this ships over the air. If they'd changed, the over-the-air lines would say 'needs a store build'." | `lk cloud logs --build 42`  |
| **Spec**    | "Everything production should be, as data. The cluster gets exactly this." | the `ReleaseSpec` as JSON: processes, images by digest, routes, database bindings, policy; secrets as names and versions (`SMTP_PASSWORD@v3`), never values                                                                                                                                                                                                                                                                                                                                       | JSON                        |
| **Apply**   | "What changed in the cluster, and how the rollout went."                   | Kubernetes objects with action words: `~ update Deployment notes-app (image v41 → v42)`, `= unchanged Service notes-app`, `+ create Job notes-migrate-42`, `~ update HTTPScaledObject notes-search`; then rollout events ("3 new processes ready; old ones stopped at 14:06:38")                                                                                                                                                                                                                  | YAML                        |
| **Cost**    | "How the monthly number on the front was worked out."                      | `size s: 0.25–1 CPU, 256 MiB · $4.00 for a month always on, billed by the second`, `× 1 always on = $4.00`, `+ up to 2 more under load: up to $8.00`, `search: size m ($8.00 a month), asleep 97% of last month: ≈ $0.24`, `builds: 6.1 Linux minutes × $0.005 = $0.03`; "Prices as of 18 November 2026."                                                                                                                                                                                         | `lk cloud usage --estimate` |

Action words use symbols and words as the admin's plan diffs do (`+ create`, `~ update`, `− delete`, `= unchanged`), never colour alone. Each code block is the admin's `code_block` with Copy.

**Full workings** for a card (`?workings=<card>`) open in the right column at `xl`, below the content elsewhere, and as a page on phones. They show all stations, where a card's back shows three to six lines.

### 9.7 Logs

Three sources, one `LogView`:

- **Events** (`deployment_events`, live): one line per state change and step, the clearest record of what happened, with time and duration.
- **Build log** (`build_logs`): the build's output, ANSI codes stripped, with line numbers. Lines that start an error (`error`, `error[E…]`) get a `--cloud-bad` wash and ✕ in the gutter, and **Jump to the first error** sits above the log.
- **Runtime log** (`runtime_logs`; also its own page `/<org>/<project>/<env>/logs`): time, process and a short pod name (`app·7f9c`), then the message. Filters: process (all, `app`, each service), a time range (15 minutes, an hour, a day, the retention the API reports), and a text filter.

```text
┌ LogView ──────────────────────────────────────────────┐
│ [all processes ▾] [last hour ▾] [ filter text      ]  │  ← ChoiceRow, ChoiceRow, TextInput
│ 14:05:02  app·7f9c    GET /notes 200 12ms             │  ← mono 13px; time ink-3; process ink-2
│ 14:05:03  search·2a1  woke in 1.2s                    │
│ 14:05:09  app·7f9c    ✕ panicked at src/db.rs:88 …    │  ← bad wash on error lines
│ ● Following                                    Pause  │
└───────────────────────────────────────────────────────┘
```

- **Following**: new lines arrive at the bottom and the view stays at the end (`scroll_offset`). Scrolling up pauses it: "Paused · 212 new lines" becomes a button that jumps to the end and follows again.
- Lines wrap; nothing scrolls sideways. A word longer than the row (a digest, a URL) overflows on native, where labels break only between words (§19 gap 5).
- Log text is untrusted: rendered as plain `Text`, never parsed as markup.
- `VirtualList` renders only the visible lines.
- Empty: "The build log starts when a builder picks this release up." / "No lines in the last 15 minutes. `search` is asleep, so it isn't writing any." Retention: "Runtime logs are kept for 7 days." with the number the API returns.

### 9.8 Release history: `/<org>/<project>/releases`

A list of sheet strips, newest first:

```text
┌──────────────────────────────────────────────────────────────────────────────────────┐
│▌v42  [production]  3f9c2e1 Add tags to notes          Ana Lima   ✓ ✓ ✓ ✓ • •   2h · 4m 30s │ ← serving: 2px coral bar, "Serving"
│ v41  [production]  rollback of v39                    token ci   ✓ – ✓ ✓        1d · 41s    │
│ v40  [production]  8d21aa0 Upgrade sqlx               Ben Ode    ✕ – – –        1d · 2m    │
│ v12  [staging]     8d21aa0 Upgrade sqlx               Ben Ode    ✓ ✓ ✓ ✓        1d · 4m    │
└──────────────────────────────────────────────────────────────────────────────────────┘
```

- The mini stamps are one per line of the sheet (16px rounded squares with ✓, !, ✕, •, – and the target's icon in their label: "Server built, Database migrated…").
- Filters: the environment row, and **Failed only** (`Toggle`). **Show older** loads the next page.
- Phones: two lines per release (number, environment and source; then signer, stamps and age).
- Empty: "No releases yet. Run `lk deploy` in your project, or ship a starter." with both actions.

### 9.9 What to do next, after the first release

Under the first live sheet, a `StepList`: **Get the code** (starters), **Add a domain**, **Set the secrets `lk cloud launch` noticed** (names from `.env`, never values; "the file itself isn't uploaded"), **Connect a store** (when `[publish]` names one), **Add a passkey**. Each step has one action and disappears when done; **Hide this** dismisses the list.

### 9.10 Operations, motion, accessibility

- **Operations**: `deployments::deployment`; `deployments::deployments` and `deployment_events` (live); `build_logs`; `runtime_logs`; `deploy`, `rollback` and `cancel_deployment` with idempotency keys; `billing::estimate` for draft totals; `projects::environments` for the header.
- **Motion**: lines write in (90ms stagger) the first time a sheet is seen in a state with new lines; stamps land once, when their event arrives, never on reload (a stamp already in the data renders at rest); the signature writes once when the release is created; reduced motion shows everything at rest. Pulsing stops when a station isn't current.
- **Accessibility**: the sheet is a labelled region ("Release v42 of notes in production"); lines are a list; each stamp's label is a sentence ("Server: built at 14:06"); the stage rail is a list with `aria_current` on the current station; one visually hidden live region announces stage changes politely and failures assertively; the signature's label is "Signed off by Ana Lima, from the terminal on ana-mbp, at 14:02". Focus order: back link, Workings tab, lines (each focusable when it has a Workings back), totals, fine print, signature area actions, then the log tabs.

## 10. Projects and the project overview

### 10.1 Projects: `/<org>`

**Purpose**: see every app in the organisation and whether each is fine, in one glance.

**As built (December 2026).** Each project is a card: its name (a link), `/{org}/{project}`, and its region and creation date as facts, with a Workings back. An organisation with no projects shows "No projects yet" on a 720px sheet in Welcome's order: one sentence, the two terminal steps (the terminal is where an app ships from), the plan in its well, then **Or start with an empty project →** and the ways on: "Invite people in Organisation settings →" for a team when you may invite, and on a phone "Your organisations →". On a phone, which has no rail with New project, **Start with an empty project →** sits under the sentence instead, so it's on the first screen.

```text
Desktop                                                                     Phone
Projects                                         [ + New project ]          ┌──────────────────────────────┐
┌ notes ─────────────────────────────────────────────────────────────┐      │ Apps               + New      │
│ notes-ana.leptoskit.app                                    $1.84    │      ├──────────────────────────────┤
│ [production] ✓ v42 Live 2h    [staging] • Asleep    [pr-81] ✓ v3    │      │ notes                 $1.84  │
└─────────────────────────────────────────────────────────────────────┘      │ ✓ production v42 · 2h        │
┌ blog ──────────────────────────────────────────────────────────────┐      │ • staging asleep              │
│ blog.acme.dev                                              $0.12    │      ├──────────────────────────────┤
│ [production] ● v7 Building 1:12                                     │      │ blog                  $0.12  │
└─────────────────────────────────────────────────────────────────────┘      │ ● production v7 building     │
                                                                            └──────────────────────────────┘
```

- One card per project, `CARD` with `gap-2`: the name (link to the overview), the production URL in mono, this month's cost so far at the end (`tabular-nums`), and a wrapping row with one entry per environment: its pill, then the status word for what's serving (`✓ v42 Live 2h`, `• Asleep`, `● v7 Building 1:12`, `✕ v40 Failed`, `✕ Stopped`).
- Each card's back: the namespaces, one per environment, with their quota and the node pool.
- **Operations**: `projects::projects` (live); the state per environment needs the org-wide in-flight releases and environment status queries in §20.
- **Empty**: a sheet with "Ship your first app" (hand) and the three paths of §8 as three rows; Hobby's line: "Hobby runs one project for free."
- **Hobby with one project**: **New project** is disabled with "Hobby runs one project. Pro runs as many as you like." and **See Pro** beside it.

### 10.2 Overview: `/<org>/<project>?env=<env>`

**Purpose**: answer "is it up, what's serving, what's it costing" without scrolling, and show the shape of the app.

**As built (December 2026).** The project page is its name, its facts (`/{org}/{project}`, region, created), "Environments" (an eyebrow h2) over one card per environment, then a **From your terminal** card: "Link and deploy run in the app's folder; the rest work from any folder.", the first ship pinned first ("Ship to production: sign in and link the app's folder once, then deploy from it"; "Start here" is the list's accessible name) as one `CommandBlock` with one Copy (`lk cloud login`, `lk cloud link …`, `lk cloud deploy`, since they run once and in order, as everywhere a first ship is shown), and the other commands, each its own line and Copy, folded under "The other N commands", or "All N commands" when nothing is pinned above them (the fold's name never changes as it opens). An environment's page has the same card. Before anything has shipped it lists the settings the first ship starts with (variables, secrets, domains), then scale, and says they take effect at the first deployment: no logs or deployments to go back to yet. Once something has shipped, "Ship a new version from the app's folder, once it's linked" (`lk cloud deploy` alone) is pinned first, then logs, the settings, going back, and scale, and the card says "Deploy runs in the app's folder; the rest work from any folder." A command's label is running text that fills its line before it wraps, so a long one never sits in a narrow column beside empty card.

```text
Desktop (xl), 12 columns
notes                                                                    notes-ana.leptoskit.app  Open ↗  Copy
[production]  [staging]  [pr-81]                                         + Environment
┌ Now running ─────────────────────────────────── 8 cols ┐ ┌ This month ──────────── 4 cols ┐
│ v42 · 3f9c2e1 Add tags to notes          ✓ Live 2h      │ │ $1.84 so far                    │
│ BUILT MIGRATED ROLLED OUT LIVE   (mini stamps)          │ │ about $4.10 by 30 November      │
│ Signed off by Ana Lima · terminal on ana-mbp            │ │ ▓▓▓▓░░░░░░░░░░░░░░░░ cap $20     │
│ Open the sheet   Roll back to v41…                      │ │ updated 3 min ago   Details →   │
└─────────────────────────────────────────────────────────┘ └─────────────────────────────────┘
┌ How it fits together ────────────────────────── 8 cols ┐ ┌ Health, last 24 hours ─ 4 cols ┐
│  Web ──┐                                                │ │ ✓ app  2 of 2 ready             │
│         ├─▶ [ app  1–3 × s  ✓ 2 running ] ──▶ [ Database │ │ • search asleep · woke 41 times │
│  iOS ───┤        │                              shared   │ │   median wake 1.2s              │
│  1,204  │        └─▶ [ search  m  • asleep ]    212 MB ] │ │ ✓ 0 restarts · 0 out of memory  │
│  Android┘                                               │ │ Request rates live in your     │
│  873                                                    │ │ app's own admin.               │
└─────────────────────────────────────────────────────────┘ └─────────────────────────────────┘
┌ Recent releases ──────────────────────────────────────────────────────────── 12 cols ┐
│ v42 … (strips, §9.8, the last five)                                    All releases → │
└──────────────────────────────────────────────────────────────────────────────────────┘
```

```text
Phone
┌──────────────────────────────┐
│ ◰ notes         [production] │
├──────────────────────────────┤
│ notes-ana.leptoskit.app      │
│ [ Open ↗ ]  [ Copy ]         │
│ [production] [staging] [pr-81]│
│ ┌ Now running ─────────────┐ │
│ │ v42 ✓ Live 2h            │ │
│ │ ✓ ✓ ✓ ✓  Ana Lima        │ │
│ └──────────────────────────┘ │
│ ┌ This month ──────────────┐ │
│ │ $1.84 so far · ~$4.10    │ │
│ │ ▓▓▓░░░░░░░░░ cap $20      │ │
│ └──────────────────────────┘ │
│ ┌ How it fits together ────┐ │
│ │ Web, iOS 1,204, Android  │ │
│ │   │                      │ │
│ │ app 1–3 × s ✓ 2 running  │ │
│ │   ├── search m • asleep  │ │
│ │   │                      │ │
│ │ Database shared 212 MB   │ │
│ └──────────────────────────┘ │
│ Health ✓ 2 of 2 · 0 restarts │
│ IN THIS PROJECT              │
│ Releases                   › │
│ Logs                       › │
│ Scale                      › │
│ Variables and secrets      › │
│ Domains                    › │
│ Database                   › │
│ Stores                     › │
│ Settings                   › │
└──────────────────────────────┘
```

**Cards**:

- **Now running**: `TurnCard`. The front is the serving sheet as a strip: number, source, status word with age, its mini stamps, the signature line in the label style, and **Open the sheet** and **Roll back to v41…**. While a release is in flight, a second row appears above it, "Shipping v43 · Building 1:12", linking to its sheet. The back: the Deployment, its ReplicaSet and pods (names, image digest, age, restarts).
- **This month**: `CostMeter` (§11.4). The back: the arithmetic so far.
- **How it fits together**: `Topology`. A fixed layout, never pan and zoom: clients in the first column (web, then each platform with its device count for over-the-air updates), processes in the middle (the app, then services), data on the right (the database, object storage when used). Connectors are 1px lines drawn as a `View`, with a `Vector` arrowhead. Each node is a `Pressable` to its page (a process to its logs, the database to `/database`, a platform to Stores) and turns over to its Kubernetes objects. On phones the columns become rows, top to bottom, with the connectors vertical.
- **Health**: one row per process with what the runtime reports: ready of desired, restarts, sleeps and wake times, out-of-memory kills, each with an icon and a word. It never shows request charts, because the API has no metrics (§2, §20).
- **Recent releases**: the last five strips.
- **Environments** (phones: the pill row; desktop: the same row under the title): **+ Environment** expands an inline form: name, "Start from: production's settings", **Create staging**. `projects::create_environment`.

**Node and card states** (each with icon, word and sentence):

| State          | On the node                                      | Sentence (in the node's label and the Health row)                                                                                                                                                                                    |
| -------------- | ------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| running        | ✓ `2 running` (good)                             | "app: 2 of 2 ready."                                                                                                                                                                                                                 |
| asleep         | • `asleep` (info), node border dashed (`Vector`) | "search is asleep. The next request wakes it; that took 1.2s last time."                                                                                                                                                             |
| waking         | ● `waking` (a still dot and the word)            | "search is starting for a request."                                                                                                                                                                                                  |
| rolling out    | ● `v41 → v42 · 2 of 3`                           | "Rolling out v42: 2 of 3 new processes ready."                                                                                                                                                                                       |
| crashing       | ✕ `restarting` (bad)                             | "app restarted 6 times in 10 minutes. The last exit was out of memory at 256 MiB." + **Open logs**                                                                                                                                   |
| stopped at cap | ✕ `Stopped: spend cap reached` (bad)             | "Acme reached its spend cap for this month. Nothing new ships, and its environments stay stopped until 1 December or until the cap is raised. Their data, domains and secrets are kept." + **Raise Acme's cap in Billing →** (§11.5) |
| unknown        | ? `not heard from` (warn)                        | "eu-central hasn't reported since 14:01. This is what it said then."                                                                                                                                                                 |

**Page states**:

- **Loading**: skeleton cards (`--cloud-sunken`, no shimmer) in the final layout, so nothing jumps.
- **A stopped or failed environment** (as built): each process is a line of its own, `app` (mono) and its state in the state's colour, what that means in ink-2 ("✕ `app` failed: the process exited with code 1 as it started (restarted 4 times)."); a failed one has its next steps under it, "Its logs say why" and `lk cloud logs --follow` (with `--process` when there are several, its Copy named for the process), and under the first that failed "Or go back to an earlier deployment that ran" with `lk cloud deployments` and `lk cloud rollback <number>`; From your terminal then leaves out its own logs and rollback rows, and while the cloud has an environment stopped its deploy isn't the one line a phone shows. From your terminal offers only what the cloud accepts while it's stopped, and nothing that waits on it: "Read the last lines it logged before it stopped" (`lk cloud logs --since-minutes 10080`: `lk cloud logs` shows the last lines of its window, and the default window is the last hour, which a stopped environment has nothing in) rather than a stream that waits for lines (`--follow`); at the cap (`spend_cap_reached`) no deploy, rollback or scale change (`refuse_over_cap`, `refuse_suspended_scale`), over the plan's limits the scale change sits on its card, not in the list. The Scale card says what sleeping costs ("Asleep, it uses no compute, and the first visit after waits a moment while it wakes.") only while the environment runs: not before a first ship, not while it's stopped, and not while its `app` is down. The card's title carries its state's icon in the state's colour, the words in ink (`TurnCard::state`): ✓ Now running, ! Partly running, ✕ Down or Stopped, • Hibernating, and Not running yet (info) before a first ship. The card is titled "Down: the app failed" whenever the process serving its address failed, whatever else did (the words its address line and its App users and App orgs tabs use), "Down: it failed" when there is no `app` and every process failed (so failure always reads "Down"; "Not running" is only "Not running yet", before a first ship), and "Partly running" when only another did. One the cloud stopped says why instead of listing processes that read as asleep, naming the organisation and the day it starts again, as one sentence in ink-2 under the title that says the state: "Stopped: Hobby is used up" ("Ana used all that Hobby includes this month. Nothing new ships, and its environments stay stopped until 1 January or until Ana moves to another plan.", with "Change Ana's plan in Billing →"), "Stopped: spend cap reached" on a paid plan ("Raise Ana's cap in Billing →"), "Stopped: over the plan's limits" naming what the plan allows ("Hobby allows Acme size `xs` or `s` and one instance for each process; this environment asks for more, so the cloud stopped it.", `screens::scale_limits`) with a scale change the plan allows under it ("Change its scale to one Hobby allows and it starts again.", `lk cloud env update <name> --size xs --min 0 --max 1`, from `screens::fitting_scale`): the cloud releases a scale that fits at once and lifts the stop (`apply_live_scale`), and a deployment whose own scale fits lifts it too as its build finishes (`suspended_build_blocker`); on a cloud that takes no payment the way on is "or until this cloud's operators grant Ana another plan" (to an operator, "or until you or another operator grants Ana another plan"), and an operator's link is "Grant Ana another plan in Operator →", which opens Operator's grant form filled in, without the plan Ana is on, and whose notice names Ana, says "Environments the plan allows start again." and leads back ("Back to production's overview →"); anyone else there gets only "Plan and usage in Billing →" if they see Billing, since the sentence already says who. On a cloud that sells plans, someone who sees Billing but can't change it gets "Owners and billing members change the plan." (or "the cap.") and "Plan and usage in Billing →", and someone who can't open it, the same sentence and where they're listed. A plan nothing pays for (free, or granted on a cloud that sells none) is "used up", never at a cap. "Hibernating" has `lk cloud env wake` (a visit won't wake it). A date is words in the text face, its day held to its month ("1 January", `data::next_month`); `figured` sets a number beside a month's name as words. Its address is named, not linked, while it isn't answering, as one sentence in ink-2 with the hostname in the code chip a sentence's code takes: "`storefront-acme.apps.example.test` isn't answering while it's stopped." ("while it's hibernating", "while its app is down"). What the cloud keeps is said once, at the end of the why: "Their data, domains and secrets are kept." ("Its data, …" when only this environment is stopped). The status carries `suspended`. Neither a stopped environment nor one whose `app` failed is asked for its users: App users and App orgs say why, under one state word with the overview and its reason ("production is down: the app failed"; "production is stopped: Hobby is used up", `environment::stop_reason`; "production is hibernating"), their titles marked as the overview's is (✕, or • for hibernating; `components::state_title`), a card under its heading rather than a landmark or a named group, so the title is heard once, and link to the overview, which "says what starts it again". Running out of usage is "stop" everywhere (Welcome, Billing, the environment); "sleep" is only idle sleep, which a visit wakes.
- **A state that needs words** is a short lead in the state's colour with its icon, then what it means in ink-2 (`status_lead`, `status_said`: "Scale changed: it takes effect at the next deployment.", "Spend cap reached: …"): state colour is for the state, not a paragraph, and the sentence holds to the 560px measure.
- **A new environment with nothing shipped**: the card is titled "Not running yet" (its title says what's true) and reads "Nothing has shipped to staging yet." with `lk cloud deploy --environment staging` in a `CommandBlock`, and **Ship production's v42 here**.
- **Cap reached**: a line above the cards, bad, the state the stopped environment's card shows: "✕ Spend cap reached: nothing new ships, and Acme's environments stay stopped until 1 December. Their data, domains and secrets are kept." **Raise Acme's cap in Billing →** (owners and billing members) or "Ask Ana Lima or Ben Ode to raise it."
- **Offline**: the `OfflineChip` in the top bar ("Offline · showing 14:02"); numbers keep their last values and their "updated" times keep counting.

- **Operations**: `projects::project`, `projects::environments`, `deployments::deployments` (live), `billing::usage`; runtime status and health need `environment_status` (§20).
- **Motion**: changed numbers wash mint; the shipping row enters with a short clip reveal from the top (content never fades in); a waking node is a still dot with its word. Reduced motion: no reveal; the word carries it.
- **Accessibility**: the topology is also a list ("How it fits together: Web and 2 platforms send requests to app, 2 of 2 running, which calls search, asleep, and uses the database, shared, 212 MB") as its `accessibility_label`, and each node is a link in reading order: clients, processes, data.

## 11. Scale and cost: `/<org>/<project>/<env>/scale`

**Purpose**: decide how big each process is, how many copies run, and whether it sleeps, with the price under your finger as you choose.

### 11.1 The price list the design uses

Prices are the catalogue's (contract §11); these are illustrative and the screens print whatever the catalogue holds:

| Size | CPU (request–limit) | Memory  | A month always on | Billed        |
| ---- | ------------------- | ------- | ----------------- | ------------- |
| `xs` | 0.1–0.5             | 128 MiB | $2.00             | by the second |
| `s`  | 0.25–1              | 256 MiB | $4.00             | by the second |
| `m`  | 0.5–2               | 512 MiB | $8.00             | by the second |
| `l`  | 1–2                 | 1 GiB   | $16.00            | by the second |
| `xl` | 2–4                 | 2 GiB   | $32.00            | by the second |

Databases: `shared` included (Hobby up to 500 MB); `s` $5.00, `m` $10.00, `l` $20.00 a month, storage $0.20 a GB-month. Linux builds $0.005 a minute, macOS $0.04. An always-on `m` with an `s` database is $13.00 a month, inside the contract's research figure.

### 11.2 Layout

```text
Desktop: controls in 7 columns, the receipt in 5
Scale · production
┌ app ───────────────────────────────────────────────┐   ┌ Receipt ─────────────────── sheet ┐
│ Size                                               │   │ PRODUCTION, A MONTH                │
│ ┌────┐┌════┐┌────┐┌────┐┌────┐                     │   │ app      1–3 × s    $4.00–$12.00   │
│ │ xs ││ s  ││ m  ││ l  ││ xl │   ← SizePicker      │   │ search   m, sleeps  ≈ $0.24        │
│ │0.5 ││ 1  ││ 2  ││ 2  ││ 4  │     CPU limit       │   │ Database shared     included       │
│ │128M││256M││512M││1G  ││2G  │                     │   │ ───────────────────────────────── │
│ │ $2 ││ $4 ││ $8 ││$16 ││$32 │     a month each    │   │ Now      $4.24 – $12.24            │
│ └────┘└════┘└────┘└────┘└────┘                     │   │ After    $8.24 – $24.24            │
│ Always running  [ − ]  1  [ + ]                    │   │          +$4.00 – +$12.00          │
│ At most         [ − ]  3  [ + ]                    │   │ ───────────────────────────────── │
│ Sleep when idle [  off ]                           │   │ Cap $20: fits at the bottom of the │
│ Sleeping needs "Always running" at 0.              │   │ range. Near the top it would reach │
└────────────────────────────────────────────────────┘   │ the cap; then new releases wait    │
┌ search ────────────────────────────────────────────┐   │ and running environments stop.     │
│ … the same controls                                │   └────────────────────────────────────┘
└────────────────────────────────────────────────────┘
┌ ChangeSlip ─────────────────────────────────────────────────────────────────────────────────┐
│ 2 changes: app size s → m, at most 3 → 3.  +$4.00–$12.00 a month.   [ Apply to production ]▌│
│ This will differ from leptoskit.toml. Paste this so the next lk deploy keeps it:  Copy TOML │
└─────────────────────────────────────────────────────────────────────────────────────────────┘

Phone: one column. Each process is a section; the SizePicker is a 5-column grid of 56px-tall boxes
(price and size only, CPU and memory in a line under the grid for the selected size). The receipt
follows the controls; the ChangeSlip is the last block on the page, above the tab bar, and only
exists while something is pending.
```

- **SizePicker**: five `Pressable` boxes in a `ChoiceRow` (`role(Role::RadioGroup)`, arrow keys move). Each is `rounded-lg border border-[var(--cloud-control-line)] p-2 min-h-14`, the selected one `border-2 border-[var(--cloud-ink)] bg-[var(--cloud-surface)]` with a ✓ in its corner, so selection never relies on colour. Locked sizes show a lock glyph and "Pro" and stay focusable, with "Hobby runs size xs. Pro runs every size." as their description.
- **Stepper**: `[ − ] value [ + ]`, 44px targets, the value in `text-lg tabular-nums`, `role(Role::SpinButton)` with `aria_value_now`, `aria_value_min` and `aria_value_max`; the arrow keys change it. At a limit the button disables and says why ("20 is the most for one process.").
- **Toggle** "Sleep when idle": the real `Switch` in a labelled row. On sets "Always running" to 0 and disables its stepper ("Sleeping means none run while idle"). Its description is the cold start in numbers: "The first request after sleeping waits while it starts: about a second; 1.2s last time."
- **Constraints shown where they bite** (contract §5):
  - live queries: the toggle is disabled with "Sleeping closes live connections, and notes uses live queries. To allow it anyway, set `allow_sleep_with_live = true` under `[cloud.environments.production]`.";
  - SQLite: "At most" is fixed at 1: "SQLite apps run exactly one copy. Postgres runs more.";
  - Hobby: `xs` only, at most 1, sleeping on: each locked control says so once, and the page has one **See Pro** link, not one per control.

### 11.3 The price as you move

Every press updates the receipt in the same frame: the receipt is computed in the client from the catalogue the page loaded (`billing::plans` returns the unit prices; §20 asks for that), then confirmed by `billing::estimate` 300ms after the last press. If the server's number differs, the server wins and the line washes mint. While the confirmation is in flight the receipt shows nothing different: the client number is already right for every catalogue price; the estimate catches what the client can't know (a discount, a plan change).

- **Ranges, not single numbers**: autoscaling makes the cost a range from "always running" to "at most", and a sleeping process is estimated from last month's awake share ("asleep 97% of last month"), or "≈ $0.10–$8.00, depending on traffic" for a new one.
- **Deltas in ink**: "+$4.00 – +$12.00" is ink, never red. Going down is "−$4.00", also ink.
- **The cap is the only alarm**: the cap line is good ✓ when the top of the range fits, warn ! when only the bottom fits ("Near the top it would reach the cap"), and bad ✕ when even the bottom doesn't ("This costs more than your $20 cap even at its smallest. Raise the cap or choose less.").

### 11.4 Applying, and "one file"

**Apply to production** sends `projects::update_environment` with the new scale; the worker runs a `scale` job. The slip stamps `APPLIED 14:20` and records who applied it ("Applied by Ana Lima"). It doesn't create a release: nothing was built.

Because `leptoskit.toml` is the source of truth (contract §5), the page is honest about the drift:

- after applying, the process card shows **differs from `leptoskit.toml`** (warn word) with the TOML to paste;
- the next release sheet from the file has a line "Scale: back to 1–3 × s from `leptoskit.toml`" so nobody is surprised;
- open question 1 (§22) is whether the console should change scale at all.

### 11.5 Spend cap

The cap is on a month's **usage**, in money, so it reads the same way as the receipt. It's shown on this page as one line ("Spend cap: $20 of usage a month · Change") and set on billing (§14.4). The control is a `ChoiceRow` of amounts (`$20: only what Pro includes`,` $50`, `$100`, and`Other…`with a money`TextInput`), then one sentence of what it does: "When this month's usage reaches the cap, new releases and builds wait and running environments stop. Nothing is deleted, and it resets on the 1st." Pro starts with the cap at $20, what the plan includes, so moving to Pro can't cost more than $20 a month until someone with billing rights raises it.`billing::set_spend_cap`. Hobby has hard caps instead and shows quota bars ("Build minutes 38 of 100", "Database 212 MB of 500 MB").

### 11.6 States, operations, motion

- **States**: loading (skeleton boxes); the estimate failed ("This price couldn't be checked. The numbers shown come from the price list loaded at 14:02."); applying (button busy, controls disabled); applied (stamp); failed ("The cluster refused the change: the namespace quota allows 8 CPUs and this needs 12." + **Open events**); a release is rolling out ("Wait for v43 to finish rolling out; scaling during a rollout is refused."); permission denied (developers and viewers see the page read-only: "Scale is changed by owners, admins and developers." for viewers).
- **Operations**: `projects::environments`, `projects::update_environment`, `billing::plans`, `billing::estimate`, `billing::subscription`.
- **Motion**: the selected box's ✓ appears; receipt lines that changed wash mint (`transition-colors duration-1000`); the slip enters with a short clip reveal (content never fades in). Reduced motion: the wash shows for a second without fading; the slip appears.
- **Accessibility**: the receipt's total is a `Status` region (`aria_live` polite) that announces "After: $8.24 to $24.24 a month, up $4.00 to $12.00" after the last press, not on every press.

## 12. Environment settings

### 12.1 Variables and secrets: `/<org>/<project>/<env>/variables`

**Purpose**: set what the app reads from its environment; make secrets easy to set and impossible to read back.

```text
Desktop                                                                    Phone: one column, the same rows
Variables and secrets · production                                         stacked: name, then value or
                                                                           version, then the actions
VARIABLES                                               [ + Variable ]
RUST_LOG            info                                Edit   Remove
PUBLIC_SITE_NAME    Notes                               Edit   Remove

SECRETS                                                 [ + Secret ]
SMTP_PASSWORD       ●●●●●●●●  v3 · Ana Lima · 2 Nov     Replace   Remove
STRIPE_SECRET_KEY   ! not set · noticed in .env         Set
DATABASE_URL        set by the cloud · v1               (the cloud manages it)

[ Import a .env file ]   lk cloud secret set NAME          ← CommandBlock
```

- Rows are `fact` rows: the name in mono, the value (variables) or version, setter and date (secrets) in `--cloud-ink-3`, actions as quiet buttons.
- **Secrets are write-only.** **Replace** expands the row into a `PasswordInput` with "New value for SMTP_PASSWORD" and **Save v4**; there is no reveal, because there is nothing to reveal: `config::secrets` returns names and versions only. The section says so once: "Secret values can't be read back through the console, the CLI or the API. To change one, replace it."
- **Names `lk cloud launch` noticed** in `.env` show as `! not set` rows with **Set**; the values never left the computer.
- **Import a .env file** uses `leptoskit_plugin_document_picker` (4 MiB limit, on the web and in the apps). The file is parsed in the client; the page lists each name with "Variable / Secret / Skip" (`ChoiceRow`, defaulting to Secret for names containing `KEY`, `SECRET`, `TOKEN` or `PASSWORD`), then **Set 6 values**. Pasting a whole `.env` would need a multi-line field (§19 gap 4).
- **Taking effect**: a release carries the secret versions it was given (contract §8), so a change applies at the next release. After saving, a mint-wash slip says: "Saved as v4. Production runs with v3 until the next release." with **Ship v42 again with this** (a draft sheet whose fine print lists the changed names). Open question 3 (§22) asks whether a config change should make its own release.
- **Validation**: names are `[A-Z_][A-Z0-9_]*` ("Names use capitals, digits and underscores, and don't start with a digit."); names the cloud manages (`DATABASE_URL`, `PORT`, `LEPTOSKIT_*`) are refused with "The cloud sets DATABASE_URL for this environment."
- **Remove** a secret: `ConfirmPanel`: "Remove STRIPE_SECRET_KEY? Releases after this one won't have it. v42 keeps running with it until the next release." **Remove** / **Keep it**.
- **States**: empty ("No variables yet. Your app reads them with `std::env::var`."), saving, saved (mint wash on the row), failed with the error, offline (actions disabled: "Reconnect to change settings"), read-only for viewers ("Variables are changed by owners, admins and developers. Secret names are shown; values never are.").
- **Operations**: `config::variables`, `set_variable`, `unset_variable`, `secrets`, `set_secret`, `unset_secret`.
- **Back of the card**: the Kubernetes Secret's name, which keys it holds and their versions, and the vault entries; never a value.

### 12.2 Domains: `/<org>/<project>/<env>/domains` and `…/domains/<hostname>`

**Purpose**: put the app on your own name, and know exactly what DNS to set and whether it's right yet.

```text
Desktop list                                                        Detail, desktop and phone (one column)
Domains · production                          [ + Add a domain ]    ┌ notes.example.com ───────────────────┐
notes-ana.leptoskit.app   ✓ Active · always on, can't be removed    │ ! Waiting for DNS                     │
notes.example.com         ! Waiting for DNS · checked 2 min ago  ›  │ Add this record where you manage      │
www.example.com           ✓ Active · certificate renews 2 Feb    ›  │ example.com's DNS:                    │
                                                                    │ ┌ DnsRecords ──────────────────────┐ │
                                                                    │ │ Type   CNAME                     │ │
                                                                    │ │ Name   notes                Copy │ │
                                                                    │ │ Value  edge.leptoskit.app   Copy │ │
                                                                    │ │ ✕ Not found yet                  │ │
                                                                    │ └──────────────────────────────────┘ │
                                                                    │ Last checked 14:20. The cloud checks │
                                                                    │ every few minutes; DNS can take      │
                                                                    │ up to a day to reach everyone.       │
                                                                    │ [ Check now ]      Remove this domain │
                                                                    └──────────────────────────────────────┘
```

- **Add a domain**: one `TextInput` ("notes.example.com"), lower-cased as you type, then **Add**. `domains::attach_domain`, then straight to its detail page.
- **The record table is the page.** `DnsRecords` shows each record the cloud needs (from the API, §20: the contract doesn't return records yet), with Copy on name and value, and per record what the cloud last saw:
  - ✕ "Not found yet";
  - ! "Found, but different: it points to `old-host.example.net`" (it shows what the cloud saw, so the person can find the wrong record);
  - ✓ "Matches".
- **Apex domains** (`example.com`) get the A and AAAA records or "If your DNS provider supports ALIAS or ANAME records, point one at `edge.leptoskit.app` instead."
- **States and their words**: `! Waiting for DNS`, `● Checking`, `● Issuing a certificate` ("Usually under a minute"), `✓ Active` ("certificate renews 2 Feb"), `✕ Certificate failed` ("Let's Encrypt couldn't issue one: a CAA record on example.com allows only `digicert.com`. Add `0 issue \"letsencrypt.org\"` to it.") and `• Removed`.
- **Check now**: `domains::verify_domain`; busy for the call, then the table updates, with the changed record washed mint. Disabled for 30 seconds after a check ("Check again in 0:24").
- **Remove this domain**: `ConfirmPanel`: "Remove notes.example.com? It stops serving the app straight away. Your DNS records stay where they are; delete them at your provider." `domains::detach_domain`.
- **Hobby**: **Add a domain** is disabled with "Custom domains are on Pro. Hobby apps use `notes-ana.leptoskit.app`."
- **Back of a domain card**: the hostname object, certificate (issuer, expiry), the route to the app process, and the raw DNS answer last seen.
- **Operations**: `domains::domains` (live, so a domain going active updates on its own), `attach_domain`, `verify_domain`, `detach_domain`.

### 12.3 Database: `/<org>/<project>/<env>/database`

**Purpose**: know what you have, that it's backed up, and be able to go back safely.

```text
Desktop                                                          Phone: the same cards, one column
Database · production
┌ notes ────────────────────────────── 8 cols ┐ ┌ Storage ── 4 cols ┐
│ Postgres 17 · shared · eu-central             │ │ 212 MB of 500 MB  │
│ Migrations: 7 applied, the last 0007_add_tags │ │ ▓▓▓▓▓▓▓▓░░░░░░░░  │
│ by v42 at 14:05                               │ │ Hobby's limit     │
│ Change the size in leptoskit.toml, [cloud.database] │ └─────────────────┘
└───────────────────────────────────────────────┘
┌ Backups · daily, kept 7 days ───────────────────────────────────── 12 cols ┐
│ 18 Nov 03:00   daily           41 MB   Restore…                            │
│ 18 Nov 14:04   before v42      41 MB   Restore…                            │
│ 17 Nov 03:00   daily           40 MB   Restore…                            │
│ [ Back up now ]                                                            │
└────────────────────────────────────────────────────────────────────────────┘
```

- **The size isn't changed here.** `[cloud.database]` in `leptoskit.toml` decides it (contract §5); the card says where, with the TOML for the next size up on its back.
- **Backups**: a list from `databases::database_backups`, newest first, each with its kind ("daily", "manual by Ana Lima", "before v42" when the cloud takes one before a migration; §20 asks whether it does). **Back up now**: `create_backup`, then a `● Backing up` row that becomes the newest entry.
- **Restore** is the most destructive thing in the product, so it gets the most careful panel. **Restore…** expands a `ConfirmPanel` under that row:

  ```text
  ┌ ConfirmPanel, bad wash ─────────────────────────────────────────────┐
  │ Restore production's database to 18 November, 03:00?                │
  │ Everything written since then is replaced: about 11 hours of data.  │
  │ The cloud backs up the database as it is now first, so you can      │
  │ come back. notes keeps running; requests that write may fail for    │
  │ the minute the switch takes.                                         │
  │ Type notes/production to confirm  [                         ]       │
  │ [ Restore to 18 Nov 03:00 ]          Cancel                         │
  └─────────────────────────────────────────────────────────────────────┘
  ```

  The button enables only when the text matches. `restore_backup` with its confirm argument. Then `● Restoring` with the elapsed time, then "Restored to 18 November, 03:00. The backup from before the restore is at the top of the list." The "requests may fail" sentence is the API's to state (§20); until it reports one, the panel says "notes may be unavailable while the switch happens."
- **Continuous backups** (Pro, `backups = "continuous"`): the header reads "Continuous: you can restore to any minute in the last 7 days", but the contract restores named backups only; restoring to a minute is in §20.
- **SQLite apps**: "SQLite on a 1 GiB volume, one copy of notes" with the same backups list (volume snapshots).
- **States**: no database ("notes has no `[db]`, so there's no database."), loading, backing up, restoring, restore failed (what the API said, and "Your data is as it was before you pressed Restore."), permission (restore is owners and admins: "Restoring is for owners and admins. Ask Ana Lima.").
- **Operations**: `databases::database`, `database_backups`, `create_backup`, `restore_backup`.
- **Back of the card**: the CloudNativePG cluster or the shared database and role, the `ScheduledBackup` object, and the WAL archive target.

### 12.4 Project settings: `/<org>/<project>/settings`

- **Environments**: one row each with its pill, what's serving and **Delete…** (not production while it's the only one). Delete is a `ConfirmPanel` typed as `notes/staging`: "Delete staging? Its processes, database, backups, secrets and domains go. Releases stay in the history." `projects::delete_environment`.
- **Delete the project**: at the bottom, separated by a rule: "Delete notes? Every environment, database, backup, secret and domain goes, and its store connections are removed. Releases already in stores stay there." Type `acme/notes`. `projects::delete_project`.
- The project's slug is its URL and the CLI's `[cloud] project`; there's no rename (the contract has none), and the page says "To use another name, create a project with it and ship there."
- **As built**: the page is for the project's admins, and holds who works on it and where it can go. Anyone else who opens it reads what they are on the project and who can help (**Admins only**), and never sees the tab. Deleting it and its environments is on the overview, as commands.
  - **People**: a row for each role given on the project (**Change role**, and the bin takes it back after a `RowQuestion` that says what they're left with), a row for each invitation that comes with one, then the form: an address, a role (`Choice`) and **Give role**. An address nobody in the organisation has becomes a question under the field, "Nobody in Acme has the address fay@example.com. Invite them?", which sends a contributor's invitation with that role to who may invite. `project_access::set_project_access`, `remove_project_access`, `account::invite_member`.
  - **Through the organisation**: who sees it because of their role there. That changes in the organisation's settings, which the card links for who may open them.
  - **Move to another organisation**: only for who may move it. A `Choice` of the organisations they may create projects in, the slug it gets there, and its slug now typed out. The person lands on the project in its new place, with a card that says what was taken back. `projects::transfer_project`.
  - An answer is written into the cached lists at once and checked with the server behind it (`console::project::people_changed`, `project_moved`), so nothing flashes a loading state.

## 13. Stores

Every other host stops at the server. This is where the cloud is most itself: one sheet that ships a server, an over-the-air update and several store submissions, and an honest split between what the cloud (or your agent) can do and what only a person can.

### 13.1 Stores: `/<org>/<project>/stores`

**Purpose**: see which stores this app reaches, which are ready, and what each is waiting on.

```text
Desktop: a wrapping grid of StoreTiles, 3 per row at xl, 2 at md, 1 on phones
Stores · notes                                                 [ Publish to stores ]▌
┌ App Store ──────────────────┐ ┌ Google Play ────────────────┐ ┌ Solana dApp Store ──────────┐
│ ✓ Connected                 │ │ ✓ Connected                 │ │ ! Needs you                 │
│ 1.4.0 (41)   IN REVIEW 1d   │ │ 1.4.0 (44)   RELEASED       │ │ 1.4.0 (12)   WAITING         │
│ Doctor: 9 ready, 1 warning  │ │ Doctor: 8 ready             │ │ Your wallet's seal          │
│ Check   Details ›           │ │ Check   Details ›           │ │ [ Seal 1.4.0 ]▌             │
└─────────────────────────────┘ └─────────────────────────────┘ └─────────────────────────────┘
┌ Huawei AppGallery ──────────┐
│ • Not connected             │   More stores: Microsoft Store, Samsung Galaxy Store, Meta Horizon,
│ Reaches HarmonyOS and       │   itch.io, Steam, Amazon Appstore, Snap Store ›
│ Android in China.           │
│ [ Connect ]                 │
└─────────────────────────────┘
```

- Tiles are shown for the stores `[publish]` names and the platforms `[app] platforms` builds; the rest are one line of links. Each `StoreTile` is a `TurnCard`: its back lists the credential names in the vault, their versions, who set them and when, and the call the last check made ("`GET /v1/apps?filter[bundleId]=com.acme.notes` → 200").
- The tile's stamp is the latest store release's (`IN REVIEW`, `RELEASED`, `WAITING`, `FAILED`), with its age.
- **Operations**: `stores::store_connections`, `store_releases` (live).
- **Empty** (no `[publish]` and no store platforms): "notes builds for the web only, so there's nothing to send to a store. Add `ios` or `android` to `[app] platforms` to build apps." with a link to the docs' store guide.

### 13.2 Connect and check a store: `/<org>/<project>/stores/<store>`

**Purpose**: give the cloud the credentials a store needs, once, and find out before a release what would stop it.

```text
Desktop: credentials (7 columns) beside the doctor (5); phones: credentials, then the doctor
App Store
┌ Credentials ─────────────────────────────────────┐ ┌ Doctor ─────────────────────────────┐
│ App Store Connect API key                        │ │ ✓ The key signs in                  │
│ Issuer ID  [ 69a6de70-…               ]          │ │ ✓ com.acme.notes exists             │
│ Key ID     [ 2X9R4HXF34               ]          │ │ ✓ The version 1.4.0 is new          │
│ Key file   AuthKey_2X9R4HXF34.p8 · v2 · Ana Lima │ │ ! No privacy policy URL             │
│            [ Choose a .p8 file ]                 │ │   Needed before review. Only you    │
│ Where to get these: App Store Connect → Users    │ │   can add it in App Store Connect.  │
│ and Access → Integrations ↗                      │ │ ✓ Build number 41 is higher than 40 │
│ [ Save and check ]▌          Disconnect          │ │ Checked 14:20 · [ Check again ]     │
└──────────────────────────────────────────────────┘ └─────────────────────────────────────┘
```

- **Fields come from the store client's `NEEDED` list**, the same one `lk publish` uses, so the cloud and the CLI ask for the same things in the same words. Text values use `TextInput`; key files (`.p8`, a Play service-account `.json`, a keystore) use `leptoskit_plugin_document_picker`, read in the client and sent once. Like secrets, they're write-only: the page shows the file name, version, who set it and when, and offers **Replace**, never the contents.
- **The Solana dApp Store asks for no private key.** Its credentials are the publisher wallet's address and the app's collection address, with this under them: "The cloud never holds your wallet. Each release is sealed by your wallet when it's ready (§13.6)." The doctor checks the publisher's balance, that the APK's signing key differs from Google Play's, and that `versionCode` is one higher than the last release.
- **Doctor**: `DoctorList`, one row per check with ✓ ready, ! warning (ships, but fix it), ✕ blocks (a release would fail here), or ● checking. Each row's sentence says what was checked and, when it isn't ready, who fixes it: "Only you can add it in App Store Connect" (a person step) or "Run `lk icons` and ship again" (an agent can). The contract has no doctor operation; §20 asks for `check_store`, which runs the store client's dry-run checks on a worker.
- **States**: not connected (the form, empty), saving, checking, connected and ready, connected with warnings, connected but blocking, credential rejected ("Apple refused this key: it was revoked or the Key ID doesn't match the file."), disconnected.
- **Disconnect**: `ConfirmPanel`: "Disconnect the App Store? These credentials are deleted from the vault. Builds already in App Store Connect stay there."
- **Operations**: `stores::connect_store`, `disconnect_store`, `store_connections`; `check_store` (§20).

### 13.3 One release to several stores: `/<org>/<project>/publish`

Publishing is a release sheet (§9) whose lines are stores. It has the same anatomy, signature and stamps, so there's nothing new to learn:

```text
┌ sheet ───────────────────────────────────────────────────────────── [Workings] ┐
│ STORE RELEASE                                                                  │
│ 1.4.0                                                     notes · from v42     │
│ ────────────────────────────────────────────────────────────────────────────── │
│ [✓] App Store       iOS build 41 · TestFlight, then review     ≈ 18 macOS min  │
│ [✓] Google Play     Android build 44 · internal track          ≈ 9 Linux min   │
│ [✓] Solana dApp Store  Android build 12 · needs your wallet's seal             │
│ [ ] Huawei AppGallery  not connected · Connect ›                               │
│ ────────────────────────────────────────────────────────────────────────────── │
│ Submit for review when uploaded   [ on ]                                       │
│ Builds: about $0.77 (18 macOS minutes, 9 Linux minutes)                        │
│ ────────────────────────────────────────────────────────────────────────────── │
│ WHAT THIS RELEASE WON'T DO                                                     │
│ • Reviews take as long as each store takes: usually a day for Apple and Play,  │
│   1–2 days for a dApp Store update. Nothing here can speed them up.            │
│ • Store builds can't be recalled from here once a store has released them.     │
│ ────────────────────────────────────────────────────────────────────────────── │
│ Sign here ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄                 [ Sign and publish 1.4.0 ]▌   │
└────────────────────────────────────────────────────────────────────────────────┘
```

- Each store line has a `Toggle` while the sheet is a draft (a `Switch` labelled "Include the App Store"); a store whose doctor blocks shows ✕ and its blocking check instead, and can't be included.
- After signing (`stores::publish` with the chosen stores and `submit`), the stamps per store line are `BUILT` → `UPLOADED` → `IN REVIEW` → `RELEASED`, or `WAITING` when a person step or the seal is outstanding, or `FAILED` with the store's reason ("Apple rejected the build: ITMS-90683, `NSCameraUsageDescription` missing from Info.plist").
- A server release with `[publish]` set has the same store lines under its server lines, so a single `lk deploy --publish` makes one sheet with everything.
- **Operations**: `stores::publish`, `store_releases` (live), `store_release`; `billing::estimate` for build minutes.

### 13.4 What to do next: agent steps and person steps

Every store release ends with the store client's report (`publish::steps::Report`). The cloud draws it as two lists, under the sheet, because the difference between them is the point:

```text
Desktop: two columns; phones: "Only you" first, then "Your agent can"
┌ Only you can do these (2) ─────────────────────────┐ ┌ Your agent can do these (3) ──────────────┐
│ ○ Add a privacy policy URL                         │ │ ○ Add NSCameraUsageDescription            │
│   App Store · Apple asks the account holder.       │ │   to the iOS Info.plist                   │
│   Open App Store Connect → notes → App Privacy ↗   │ │   Why: the build uses the camera plugin.  │
│   Enter  Privacy Policy URL                        │ │   Done when: the next build uploads.      │
│          https://notes.example.com/privacy   Copy  │ │ ○ Bump versionCode to 13 for the dApp     │
│   Why: review can't start without it.              │ │   Store                                   │
│   Done when: App Store Connect shows it saved.     │ │ ○ Run lk icons for the Play feature       │
│   [ Mark done ]   Not now                          │ │   graphic                                 │
│ ○ Seal 1.4.0 with your wallet       [ Seal ]▌      │ │ [ Copy all for your agent ]               │
└────────────────────────────────────────────────────┘ └───────────────────────────────────────────┘
2 of 7 done
```

- **Person steps** (`Who::Person`) show the store, what, why, the URL as a link that opens the store's console, each field to enter with **Copy**, and "Done when". They also go to **To do** (§13.5) and, when the person allows notifications, as a push: "notes 1.4.0 needs you: add a privacy policy URL in App Store Connect."
- **Agent steps** (`Who::Agent`) show the same fields, plus **Copy all for your agent**, which copies one Markdown block: the release, each step with its file, command and "done when", and the command that checks them (`lk publish --check`). The agent fixes the repository; the next release clears them.
- **Done**: detected steps tick themselves when the next check passes ("✓ Detected at 14:32"); person steps the cloud can't see can be marked done ("✓ Marked done by Ana Lima"), and are re-checked by the next release. The contract's report has no done state per step; §20 asks for it.
- **Empty**: "Nothing to do. Each store has what it needs."
- Components: `StepList`, `CommandBlock`, `OnceValue` isn't used here (nothing is secret).

### 13.5 To do: `/todo`

**Purpose**: one inbox for everything waiting on a person, across organisations, in the order it blocks things.

- Order: seals (they expire), person steps for releases in flight, a reached cap, a failed payment, invitations, then suggestions ("Add a passkey for one-touch sign-in").
- Each item is one row: what, where ("acme / notes · 1.4.0"), how long it's waited, one action. A seal's row has **Seal** as its primary button.
- The tab bar's **To do** and the top bar's count are the same number. Push notifications use `leptoskit_notifications` with a topic per person.
- **Empty**: "Nothing needs you." at display size, the one time an empty state is that large, because it's the product telling you you're done.
- **Operations**: an aggregate query (§20: `todo`), built from `store_releases`, `signing_request`, `subscription` and invitations.

### 13.6 The seal: `/<org>/<project>/sign/<request>`

**Purpose**: have the publisher's wallet sign a Solana dApp Store release, which the store requires, without the cloud ever holding the wallet.

This is the product's one cryptographic signature, and the design treats it as the moment the sheet metaphor was built for. The sheet already has a signature line; this adds a **seal**: a round coral stamp, the size of a coin, that only your wallet can press.

```text
Desktop: the sheet centred, max-w-xl; phones: full width
┌ sheet ───────────────────────────────────────────────────────────┐
│ SEAL A RELEASE                                                   │
│ notes 1.4.0 for the Solana dApp Store                            │
│ The dApp Store asks your publisher wallet to sign each release.  │
│ The cloud prepared what it needs. Your wallet signs; the cloud   │
│ never sees your key.                                             │
│ ──────────────────────────────────────────────────────────────── │
│ 1  Mint the release NFT          a transaction · ≈ 0.015 SOL rent │
│ 2  Add it to notes' collection   a transaction · network fee      │
│ 3  Attest the release            a message · free                 │
│ ──────────────────────────────────────────────────────────────── │
│ Publisher wallet  7xKX…9fQ2                       Copy            │
│ Balance           0.42 SOL ✓ enough                               │
│ ──────────────────────────────────────────────────────────────── │
│                         ╭──────╮                                  │
│                         │ SEAL │   ← Seal, unpressed: coral outline│
│                         ╰──────╯                                  │
│ [ Sign with Phantom ]▌   [ Sign with Solflare ]                   │
│ Sign on your phone instead  ▦ QR                                  │
└──────────────────────────────────────────────────────────────────┘
```

**Where it can be signed**:

- **In a browser**: the wallets `wallet_apps()` finds, one button each, named for the wallet. Signing the two transactions needs Wallet Standard's `signTransaction`, which leptoskit's wallet support doesn't have (it signs sign-in messages only): §19 gap 6.
- **In the cloud app on a Solana phone**: Mobile Wallet Adapter to the Seed Vault, so the seal is pressed with the phone's fingerprint or PIN. Native wallets answer `unsupported` today; the same gap 6.
- **From another device**: **Sign on your phone instead** shows a `QrCode` (with the URL as text and Copy) that opens this page in the cloud app.
- Without a wallet anywhere: "No wallet found here. Install a Solana wallet with Wallet Standard support, or sign on your phone." Never a private-key field.

**Signing**: pressing **Sign with Phantom** asks the API to prepare the first transaction now (`stores::signing_request` with fresh blockhashes, §20: prepared lazily, because a blockhash expires in about a minute), hands it to the wallet, and sends the result with `submit_signature`. The `Seal` shows "Signing 1 of 3"; each item ticks as its signature is accepted. When the third is in, the seal **presses**: the coral fills, `SEALED` with the time appears in `--cloud-paper`, and on phones a light haptic tap (`leptoskit_plugin_haptics`). The same seal then appears, small, on the release sheet's dApp Store line, and the store release moves to `IN REVIEW`: "Reviews take 1–2 days for an update and 3–4 for a new app."

**States and copy**:

| State               | Seal               | Copy                                                                                                                                                 |
| ------------------- | ------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| waiting             | coral outline      | (as above)                                                                                                                                           |
| preparing           | outline, busy      | "Preparing the transaction…"                                                                                                                         |
| signing { n of m }  | outline, `n` ticks | "Approve it in Phantom. Signing 1 of 3."                                                                                                             |
| sent, unconfirmed   | outline, `UNKNOWN` | "Sent. Waiting for the network to confirm it (0:12). If it isn't confirmed in a minute, the cloud checks it landed before asking you to sign again." |
| declined            | outline            | "Phantom declined. Nothing was sent. Sign again when you're ready."                                                                                  |
| expired (blockhash) | outline            | "That took longer than the network allows, so it's prepared again. Approve the new one."                                                             |
| wrong wallet        | outline, ✕         | "Phantom is signed in as 4mPq…a81c. This release needs the publisher wallet 7xKX…9fQ2. Switch accounts in Phantom."                                  |
| low balance         | outline, !         | "Minting needs about 0.016 SOL and 7xKX…9fQ2 has 0.004 SOL. Add SOL to it, then press Check again."                                                  |
| request expired     | outline, `EXPIRED` | "This request expired after 24 hours. [ Prepare it again ]"                                                                                          |
| sealed              | filled, `SEALED`   | "Sealed at 14:41. The dApp Store has the release; review usually takes 1–2 days."                                                                    |

- **Operations**: `stores::signing_request`, `submit_signature`, `store_release`; `leptoskit_auth::client::wallet_apps`.
- **Motion**: the press is `Motion::enter(Pose::new().scale(1.25))` with `Spring::SNAPPY` on the filled layer over the outline, as a stamp lands, with no fade; the ticks appear. Reduced motion: the seal fills at once.
- **Accessibility**: the seal is a `Status` region: "Seal: 2 of 3 signed", then "Sealed at 14:41". Each item is a list item with its state in words. The wallet address is read in groups ("7 x K X, ending 9 f Q 2").
- **Back of the sheet**: each prepared transaction decoded (program, accounts, the rent in lamports), the attestation message as text, and the signatures once made, so a careful publisher can check exactly what they're signing.

## 14. Organisation and account

Hidden until it matters (§2): one person in a personal organisation sees **Billing** and **Tokens** under **You**, and no members page until they invite someone.

### 14.1 Organisations: `/organizations`

A list of organisations with your role in each and their plan; with several, the one the phone tab bar's Projects, Billing and Settings open is marked "✓ Current" (the one last on screen, else the personal one). **New organisation** expands an inline form (name; the slug follows it, editable, checked as you type; its hint is New project's). At the limit of organisations one person may make, the page and the form follow §8's "At a limit". `account::organizations`, `create_organization`. Empty never happens: everyone has their personal organisation.

### 14.2 Members and invitations: `/<org>/settings/organization`, `/organizations/join`

```text
Members · acme                                                   [ + Invite ]
Ana Lima      ana@example.com   owner       last active today      (you)
Ben Ode       ben@acme.dev      billing     last active 3 days     Change role   Remove
cara@acme.dev                   developer   invited · expires in 6 days        Revoke

What each role can do                                              (a TurnCard's back)
owner      everything, including deleting the organisation
admin      everything except billing and deleting the organisation
developer  ship, roll back, change settings, connect stores
billing    plan, invoices, the spend cap
viewer     see everything except secret values
```

- **Invite**: email and a role (`ChoiceRow` with the line above under each role), **Send invitation**. `account::invite_member`. Pro only; Hobby says "Teams are on Pro."
- **Change role**: the row expands into the role `ChoiceRow` and **Save**. `set_member_role`. The last owner can't be demoted or removed: "acme needs at least one owner."
- **Remove**: `ConfirmPanel`: "Remove Ben Ode from acme? Their tokens for acme stop working now." `remove_member`.
- **The invitation page** is a sheet with a signature line, like sign-up: "Ben Ode invited you to acme as a developer." **Join acme** (`accept_invitation`). Signed out, it goes through `/sign-in?next=…`. Signed in as someone else: "This invitation is for cara@acme.dev, and you're signed in as ana@example.com. Sign out and use that address, or ask Ben for a new invitation." Expired: "This invitation expired on 12 November. Ask Ben Ode for a new one."
- **As built**: one page, `/<org>/settings/organization`, is leptoskit's drop-in `OrganizationProfile` in the console's look, after the session moves to the organisation in the address: General (name and slug, verified domains, single sign-on, directory sync, the IT admin's setup link, leaving, deleting) and Members (members and roles, requests to join, invitations). The rail's **Settings** item (and the phone's Settings tab) opens it. A rename there moves the page and the console's links to the new slug. The invitation sheet is `JoinOrganization` at `/organizations/join?invitation=…`, and an IT admin's setup link opens `OrganizationSetup` at `/organizations/setup?setup=…`; both go through `/sign-in?next=…` when signed out. The control plane keeps the cloud's rules on auth's routes (`docs/agents/cloud.md`, Identity). Someone's own organisation (`personal`) isn't called one: the page is **Personal account settings** (heading, tab title), its profile card is **Personal account** ("Your username, name and logo. People you invite see them."), the slug field is **Username** (its hint and problems say username, and so does the server's refusal of a taken one), the rail's group is **Personal account**, and leaving and deleting say why neither is possible without the word. Real organisations keep "Organisation settings", "Organisation profile" and "Slug". `Words` reads which it is from the console's `whoami` and the route, so before `whoami` loads the page says what it always did.
- **Projects** (as built): a third page of the drop-in, for who sees the members. One block per project with the roles given on it alone, and a link to that project's People. `project_access::organization_access`, one request however many projects there are.
- **Contributors** see the projects they were given and nothing about the rest: no Billing, no members, and an empty Projects page that says who can give them one.

### 14.3 API tokens: `/<org>/settings/tokens`

- **List**: name, scopes as words, the project it's limited to, who created it, last used, expiry. **Revoke** (`ConfirmPanel`: "Revoke ci-deploy? Anything using it stops working now.").
- **Create**: name; scopes as toggles (`Toggle`: `read`, `deploy`, `manage`, `publish`, `billing`, `admin`, each with its one-line meaning); the project (`ChoiceRow`: all projects or one); expiry (`30 days`, `90 days`, `a year`; there's no "never", because the contract expires tokens by default). **Create token**.
- **Shown once**: an `OnceValue` card on the underside (ink, mono, so it reads as machinery): the token, **Copy**, and "Copy it now. You won't see it again; the cloud keeps only a hash." with how to use it: `LEPTOSKIT_CLOUD_TOKEN` in a `CommandBlock`. **I've saved it** removes it for good; leaving the page does too, after one line of warning that the token stays valid.
- `tokens::tokens`, `create_token`, `revoke_token`.

### 14.4 Billing: `/<org>/settings/billing`

**Purpose**: what you're paying, what it's for, and the cap, with nothing alarming unless it should be.

**As built (December 2026).** "Billing", with "Plan and usage for {org}.", then two cards: **Plan** (its name and price, "`$5.00` of usage included each month", what the plan allows, what happens when it's used up, in the first-run plan card's order (`components::plan_terms`), and how to change plan: Stripe's checkout where the cloud takes payment; otherwise "This cloud doesn't take payment" and, for an operator, "Grant {org} another plan in Operator →", for anyone else "Its operators can grant {org} another plan") and **Usage** ("December 2026 so far", each meter with its price as it's used, named in words with its unit, never the catalogue's code: "Compute `xs`" and its hours, "Data sent out · 12 MB, within 100 MB free" or "120 MB, the first 100 MB free", "Build minutes (Linux) · 240 min"; the count's figures in mono, `figured`; "All usage" (a subtotal, under a 1px ink rule, `RULE_SUBTOTAL`, so the meters end above it), then what the plan includes, then what was used past what's charged ("Beyond what Hobby includes, not charged" on a plan nothing pays for, "Beyond the cap, not charged" past a cap, both taken off), so the column adds up to the total; then under the total "$1.20 of the $5.00 included is used; $3.80 is left this month.", or once it's all used on a plan nothing pays for (free, or a grant no subscription pays) "✕ Hobby is used up: nothing new ships, and Acme Inc's environments stay stopped until 1 January. Their data, domains and secrets are kept." under the card's headline, before the lines it explains, the stopped environment's state, tone and date, once: the plan card then drops its "When it's used up…" line). There's no Spend cap card where nothing pays for more than the plan includes (its cap stays at zero, and `set_spend_cap` refuses any other: `payment_required`), so a Hobby owner never meets a form the server refuses. Someone who can't open Billing reads who can see it, and who changes the plan: owners and billing members, or on a cloud that takes no payment, its operators. The amount taken off is "–$5.00" to the eye and "minus $5.00" to a screen reader, which doesn't voice a dash. All money is in the mono face, in sentences too ("Pro, `$20.00`a month", the cap's line):`figured`reads a word that starts with a currency sign as a figure. On a phone the amount column is narrower (`min-w-16`,`min-w-24`from 640px) so the words keep their measure. A Solana subscription's accounts are facts, "Subscriber" and "Delegation" in the text face beside each address in mono, which breaks anywhere rather than run off a phone. The receipt and the cap chart wait for spend data (`data::Spend`). Billing's two cards are the console's one summary pair: each opens with a capitals label ("Plan", "Usage") over a`CARD_HEADLINE`(20px: "Hobby, free", "December 2026 so far"), since each card is one figure-like answer under a name; every other card has a`CARD_TITLE` alone. Their lines keep one gap, so the two cards' lines sit level.

```text
Desktop: the plan and cap (5 columns) beside the receipt (7)
┌ Plan ─────────────────────────────────┐ ┌ November so far ── sheet ───────────────────────┐
│ Pro · $20 a month                     │ │ USAGE              QTY            RATE    AMOUNT │
│ $20 of usage included                 │ │ Compute, s         1,140 h        $4.00/mo $6.25 │
│ Change plan   Payment and invoices ↗  │ │ Compute, m         21 h           $8.00/mo $0.23 │
└───────────────────────────────────────┘ │ Database, shared   212 MB         included $0.00 │
┌ Spend cap ────────────────────────────┐ │ Builds, Linux      240 min        $0.005   $1.20 │
│ $50 of usage a month         Change   │ │ Builds, macOS      36 min         $0.04    $1.44 │
│ ┌ chart ────────────────────────────┐ │ │ Egress             12 of 100 GB   included $0.00 │
│ │ cap ────────────────────────  $50 │ │ │ ──────────────────────────────────────────────── │
│ │ included ···················  $20 │ │ │ Usage                                      $9.12 │
│ │              ___---- - - - -  $14 │ │ │ Included in Pro                           −$9.12 │
│ │  ____-----‾‾‾                     │ │ │ Plan                                      $20.00 │
│ └───────────────────────────────────┘ │ │ So far                                    $20.00 │
│ Usage forecast $14 by 30 Nov · fits ✓ │ │ Updated 3 min ago. Usage forecast $14, inside   │
└───────────────────────────────────────┘ │ the $20 included, so you'll pay $20.00.         │
                                          └──────────────────────────────────────────────────┘
INVOICES
Oct 2026   $20.00   Paid    PDF ↗
Sep 2026   $23.40   Paid    PDF ↗
```

- **The receipt** is the "usage by meter" view (§2): `Receipt` on sheet paper, one line per meter with quantity, rate and amount, then the included credit, plan and total. The total says when it was last updated (usage is sampled). Each line's back is its arithmetic and the samples behind it.
- **One chart**: spend so far this month as a line, the forecast as a dashed continuation, the included $20 and the cap as horizontal rules with their amounts, the admin's `line_chart` (`Vector` paths). Its `accessibility_label` is the sentence under it: "Forecast $14 by 30 November; that fits your $50 cap."
- **Plan**: Hobby, Pro or Scale with its price and what's included. **Change plan** goes to `billing::checkout` (Stripe Checkout) on the web; **Payment and invoices ↗** goes to `billing::portal`. In the iOS and Android apps, the page shows the plan, usage and cap and sends plan changes to the web ("Change your plan at cloud.leptoskit.dev"), which keeps the apps clear of store purchase rules.
- **Invoices**: the contract has none; until §20's `invoices` lands, the list is replaced by **Payment and invoices ↗**.
- **A granted plan** (`subscription.grant`: an operator's grant, an invite's plan, or the trial): the top of the plan card is a sunken well labelled `GRANTED` with the plan's name, a `TRIAL` stamp (info) when it's the trial, and "Until 3 January 2027" or "Until it's revoked". The plan's price line is left out, since a granted plan isn't charged. With `unbilled`: "Usage stops at what Pro includes, and nothing is charged." Beside a running subscription: "The subscription is still charged its price each month. No usage beyond the plan is billed for a month with a grant in it." On a grant nothing pays for, with an end, the card says what happens then ("When the trial ends on 3 January 2027, the organisation goes back to the plan everyone starts on. To stay on Pro, subscribe now; the subscription is charged from today."), and checkout offers the granted plan first as **Subscribe to Pro**, primary on a trial, beside **Move to …** for the others. The summary doesn't name the plan a running subscription pays for, so the card says "the subscription" rather than its plan.
- **States**:
  - Hobby: quota bars instead of the receipt ("Build minutes 38 of 100 · resets 1 December", "Database 212 MB of 500 MB"), and **Move to Pro** with Pro's three most useful differences;
  - forecast over cap: the forecast line and the cap word are warn: "! At this rate you'll reach your $50 cap around 26 November. Then new releases wait and running environments stop.";
  - cap reached: bad, with what stopped and what didn't;
  - payment failed: bad panel at the top: "The payment on 1 November didn't go through. Releases keep working until 15 November. Update the payment method ↗";
  - stale: "Usage last updated 2 hours ago; samples are delayed." (warn word, not a number in red);
  - permission: developers and viewers see the plan's name as the headline, not invoices or the receipt ("Billing is for owners and billing members."), and "See the members and their roles in Organisation settings →", so the page is never a dead end. App users and App orgs say the same to a billing member.
- **Operations**: `billing::plans`, `subscription`, `usage`, `checkout`, `portal`, `set_spend_cap`; `invoices` and a usage forecast with `updated_at` in §20.

### 14.5 Account: `/account`

The page is leptoskit's drop-in `Account` (`leptoskit::auth_ui`), the same panel apps get from `lk generate auth`, drawn in the console's look by `screens::account::appearance()`: its colour roles are the console's tokens (`style::AUTH_ROLES`, declared once as `--lk-auth-<role>: var(--cloud-<token>)` so they follow the appearance switch), it sits at the left edge, the text face is set at 15px and fine print at 13px, codes take the mono face, and every control is a 44px target. Its queries are the browser's own: the server's page shows their loading state, and they're not among the answers the page hands over.

- **Profile**: the **Username** first (the console's own section, below), then the email addresses (add, confirm, make primary, remove), the connected accounts (GitHub and Google, **Connect**, which comes back to `/account` and says how it went), and Solana wallets.
- **Username**: the slug of the person's own organisation, in the mono face like every identifier, with **Edit** for its owner. **Edit** opens the field in place, also in the mono face, with **Save** and **Cancel**; it checks the slug rules as it's typed (`leptoskit_cloud::slug`, and the console's route words), and says a username in use (`slug_taken`) under the field. A refusal that isn't about the name (a deployment under way, whose build carries the slug, or a server that couldn't be reached) is the form's, said after its buttons in a place that's always there (`problem_kept`), the field left as typed and focus put on Save, which tries again (after Enter in the field too, so a phone's keyboard goes down rather than hide it) and is described by the refusal, so it's read as focus arrives, or through the page's alert when focus was on Save already (`focus::again`; the place isn't an alert of its own, which the move of focus would talk over), as New project's and New organisation's Create are, the refusal brought into view with 12px of room under it so it stops short of the tab bar (`username::refuses_the_name`, `UsernameState::reveal`). It names the deployment as every surface does: "deployment #7 of `blog/production` is building", the path on a chip as a sentence sets code. Under the field one sentence says what moves and what doesn't: "Your console address becomes cloud.leptoskit.dev/ana-lima, and commands take --org ana-lima; update [cloud].organization in any project that names ana. Environments you've shipped keep their addresses. Anyone may take ana once it's free."; while what's typed breaks a rule or is taken, it's the short "Your console address stays cloud.leptoskit.dev/ana until another username is saved.", so the field is described by its problem and no address that can't be. Saving calls `rename_organization` with the new slug as the name too, since a personal organisation is called by its username, then puts the renamed organisation in place of the old one in the console's `whoami` and `organizations` at once, and asks again for those and `projects` without waiting, so nothing on screen, and no address the console builds, still names the old slug. Before asking again it stops and drops every query keyed by the old slug (`projects`, `subscription`, `usage`), so no request names it either: one still watched would be asked for, and retried, against a 404 before the rail moved to the new slug. `/account` itself has no slug in it.
- **Security**: passkeys (named after their provider, such as "iCloud Keychain", with created and last used, renamed and removed in place), the authenticator app and backup codes, where the account is signed in (sessions and CLI devices: browser and version, the city and country when the edge in front of the control plane says them (`LEPTOSKIT_CLOUD_LOCATION_HEADERS`), "This device", and **Sign out** for each, so a lost laptop's CLI can be cut off here), and recent activity. Changes that need fresh proof ask "Confirm it's you" first.
- **Delete account** at the end of Security, once the person types "delete my account". The control plane (`server/leaving.rs`) deletes the organisations only they are in, once those have no projects and no subscription that will charge again, takes them out of the ones others stay in (their tokens and the invitations they sent there stop), and takes away their operator role. When one of those can't happen yet (they're the only owner of a team others are in, an organisation of theirs still has projects or a renewing subscription, or they're the cloud's only operator), nothing is deleted and one sentence names all of it: "Before your account can go, delete the projects shop and web in ana, cancel the subscription of ana in the console's Billing and make someone else an owner of acme." Once it's gone, the browser loads a fresh `/sign-in`, as after signing out.
- **Sign out** under the panel.
- While focus is in the panel its keys are its own: `W` typed into one of its fields stays there.

## 15. Operator views: `/operator…`

For the few people who run a cloud. Plain tables, the same components, status words, no stamps, no sheet. Only the operator role sees **Operator** in the rail.

- **Clusters** (`/operator`, `/operator/clusters/<id>`): name, region, provider, nodes ready of total, the WireGuard overlay (peers connected of expected, per node, from the contract's node network), the cluster worker's last heartbeat, environments running, and **Reconcile** (`operator::reconcile`). A cluster detail lists its nodes with their provider, overlay address and last handshake. **Register a cluster** (`register_cluster`) is a short form that ends in a pairing code.
- **Workers** (`/operator/workers`): role (build or cluster), pool (shared or an organisation), region, capabilities, version, last claim, the current job and its lease's expiry. **Revoke** (`revoke_worker`, `ConfirmPanel`: "Revoke builder-eu-3? Its key stops working now; its current job is reconciled, not repeated.").
- **Pairing** (`/operator/pairing`): **Issue a pairing code** for a role and pool → `OnceValue` with a ten-minute countdown ("Expires in 9:41") and the command `leptoskit-cloud-worker pair --code …` in a `CommandBlock`.
- **Unknown outcomes**: jobs whose worker died mid-effect, each with what the cluster reports now and **Reconcile**. This is where a release sheet's `UNKNOWN` (§9.4) gets resolved, and the sheet updates when it is.
- `operator::clusters`, `register_cluster`, `workers`, `issue_pairing`, `revoke_worker`, `reconcile`.

### 15.1 Invites, the waitlist, plan grants, limits and prices: `/operator`

While a cloud is invite-only, `/operator` is where its operators decide who gets in and on which plan. The rail shows **Operator** (its own icon: three sliders) only when `whoami.operator`; on a phone the account page lists it, under More, and its top bar leads back to Account. Anyone else at `/operator` gets the ordinary not-found page, and their browser asks for none of what it lists: the reads (`cloud_invites`, `waitlist`, `plan_grants`, the catalogue's `plans` and `operator_catalogue`, and `organization_limits` once a slug is looked up) are keyed on `whoami.operator` and made only once the page is live, so the server's page draws their loading placeholders.

```text
Operator                                                          Refresh
Who gets into this cloud while it's invite-only, and on which plan.
┌ Invites ───────────────────────────────────────────────────────────────┐
│ ┌ Invite code for Beta group (ink underside) ────────────────────────┐ │
│ │ lki_4e8d2b1f_6c1b0f9e…                                             │ │
│ │ Copy it now. It won't be shown again; the cloud keeps only a hash. │ │
│ │ [ Copy ]  [ I've saved it ]                                        │ │
│ └────────────────────────────────────────────────────────────────────┘ │
│ What it's for [ Beta group                    ]                        │
│ Only for this email (optional) [ Anyone with the code ]                │
│ Uses [ 1 ]   Days until it expires (optional) [ Never ]                │
│ Plan it grants  (✓ Usual plan) ( Hobby ) ( Pro ) ( Staff )               │
│ [ Issue invite ]▌                                                      │
│ ────────────────────────────────────────────────────────────────────── │
│ lki_9f2c41d0…                                                    🗑     │
│ Beta group · 3 of 25 used · grants Pro for 30 days · expires 31 Jan    │
│ lki_0d44e9aa… ╱USED UP╱                                                │
└────────────────────────────────────────────────────────────────────────┘
┌ Waitlist ──────────────────────────────────────────────────────────────┐
│ early@example.com · Joined 28 November 2026                [ Let in ]  │
│ ────────────────────────────────────────────────────────────────────── │
│ LET IN  lee@example.com · Let in 29 November 2026                      │
└────────────────────────────────────────────────────────────────────────┘
┌ Plan grants ───────────────────────────────────────────────────────────┐
│ Organisation [ acme ]  Plan ( Hobby ) ( Pro ) ( Staff )  Note [ … ]    │
│ [ Grant plan ]▌                                                        │
│ ────────────────────────────────────────────────────────────────────── │
│ fjord  Pro ╱TRIAL╱ · Until 3 January 2099 · from an invite       🗑     │
└────────────────────────────────────────────────────────────────────────┘
```

- **Refresh**: a quiet button beside the title, named "Refresh the lists, limits and prices", asks again for every read; while it does it says "Refreshing…", then a polite status says it's done, or that a list didn't load and its card says why. The cards aren't marked busy, which would hold their forms back from a screen reader. The lists are asked for again on their own when the tab comes back into view (`leptoskit_query` refetches on `visibilitychange`), but nothing tells the page when someone joins the waitlist or redeems an invite elsewhere while it stays in view, as beside another window, and the page doesn't poll.
- **Invites**: the form first. Who it's for is required (the listing and every sentence name the invite by it); an address, uses (default 1), days until it expires, and a plan from the catalogue (`PlanChoice`, "Usual plan" first, with "The usual plan is the one anyone signing up gets: this cloud's trial, if it has one, then its free plan." under the choices, describing the group) with its days, which appear only once a plan is chosen. Each field's problem shows under it, checked by the server's limits before anything is sent; Enter in any field issues. The new code shows once in an `OnceValue` on the ink underside, set in the mono face and broken after its underscores (§19 gap 5), with **Copy** (`leptoskit_plugin_clipboard` in the browser) taking focus and **I've saved it** putting it away for good. The list is newest first: the code's start (`lki_9f2c41d0…`, mono), the note, the address, then "3 of 25 used · grants Pro for 30 days · expires 31 January 2099". An invite that can't be used any more is stamped `REVOKED`, `EXPIRED` or `USED UP` (line size, info) and has no bin. A live one has a bin, "Revoke the invite for Beta group", which asks in its row (`RowQuestion`): "Revoke the invite for Beta group?" / "Its code stops working now." across the row, then **Revoke** (danger) and **Cancel**, which takes focus, together on one line under it at every width. Escape or Cancel closes the question and focus goes back to the bin; "Revoked the invite for Beta group." is said politely at the top of the list.
- **Waitlist**: the longest waiting first, each with the address, "Joined 28 November 2026" and **Let in** (named "Let early@example.com in"). Let in opens in the row: `PlanChoice` ("Usual plan" first, focused) with its days and, the same usual-plan note under the choices, then **Let in** and **Cancel** on one line under it (`field_with_buttons`). Escape cancels, and focus returns to the row's Let in. The answer is said in a sentence at the top of the card, including what the server left undone: "Let early@example.com in on Pro for 14 days, and mailed them.", "early@example.com was already in, so nothing changed." (`skipped: already_in`), "Let … in and mailed them. They kept their Staff plan." (`skipped: plan_kept`). Who was let in sits in a quieter group under a rule and a `Let in` label, the most recent first, with "Let in 29 November 2026".
- **Plan grants**: the form first: the organisation's slug (mono), the plan (required, no "Usual plan"), its days, and a note. Refusals are plain words under **Grant plan**: "No organisation has the slug acme." (under the field), "This cloud has no gold plan.", and `subscribed`: "They pay for the Pro plan; a grant is not given to an organisation that pays." Then the live grants, a hairline between each as in every list here, the soonest to end first and those without an end last: the organisation (mono), the plan, a `TRIAL` stamp on a trial, "Until 3 January 2099 · from an invite" (a `facts_row`, as an invite's "`1` of `5` used · grants Pro for `30` days · expires 3 January 2027" is, each fact's figures in mono at its size), the note, and a bin, "Revoke the Pro plan granted to fjord", which asks in its row the same way ("Revoke the Pro plan granted to fjord?", then "They go back to the plan a subscription pays for, or to Hobby.", naming the catalogue's free plan, **Revoke**, **Cancel**; "revoke" as the command line's `plan revoke` says it, and as an invite is revoked). Opened from a stopped environment's "Grant Acme Inc another plan in Operator →", the form is filled in, focus on the plan, and leaves out the plan the organisation is on, saying so under the plans ("Hobby isn't offered: Acme Inc is on it now."). A grant's notice names the organisation as the link that sent the operator here did ("Granted Acme Inc the Pro plan until it's revoked. Environments the plan allows start again."), with the way back to that page. Granting, revoking, and letting someone in on a plan also ask again for `whoami`, `organizations`, `subscription` and `usage`, since the organisation may be the operator's own: its plan chip in the top bar and the rail change without a reload.
- **Organisation limits** (`screens::operator::pricing`): an organisation's slug and **Look up limits**, then one field for each limit, blank to follow the plan, "unlimited" to lift a ceiling, the limit in force as its hint. **Save limits** keeps the values it started from, so a change made elsewhere meanwhile is refused rather than overwritten; **Clear overrides** empties every field.
- **Plans and prices**: the catalogue the cloud runs on, from its deployment file or saved here. **Edit catalogue** opens a plan at a time as fields, or the whole as JSON, over one draft; **Restore defaults** asks before it goes back to the file.
- **States**: each list holds its place with skeletons while it loads ("Loading the invites", busy), says what failed with **Try again**, and says when it's empty ("No invites yet. Issue one above, or from the CLI:" with `lk cloud operator invite issue --note "Beta group"`; "Nobody has joined the waitlist yet."; "Nobody's waiting." when everyone is let in; "No organisation has a granted plan."). The plan choosers wait on the catalogue the same way, and without one say "This cloud has no price catalogue, …". A row's action that fails says why in that row; a form's, under its button.
- These cards come before the cluster views below, which aren't built yet; the clusters move to `/operator/clusters` when they are.
- `operator::issue_cloud_invite`, `cloud_invites`, `revoke_cloud_invite`, `waitlist`, `admit_from_waitlist`, `plan_grants`, `grant_plan`, `revoke_plan_grant`, `organization_limits`, `set_organization_limits`, `operator_catalogue`, `set_price_catalogue`, `billing::plans`.

## 16. States across the product

Every screen above lists its own states. These are the rules they share, with the copy pattern and the component.

| State                   | What it looks like                                                                                                             | Copy (pattern, then an example)                                                                                                         |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------- |
| Loading                 | skeletons in the final layout (`SKELETON`: sunken, `rounded-xl`, a line edge), no shimmer; a busy region has `aria_busy(true)` | none on screen; the region's label is "Loading releases"                                                                                |
| Empty                   | a card with `empty_mark`: one sentence of what goes here, one action, the CLI command as a `CommandBlock` when there is one    | "No domains yet. Add one, or run `lk cloud domain add notes.example.com`."                                                              |
| Error loading           | the region keeps its frame; ✕, what failed, the error's code, **Try again**                                                    | "Couldn't load the releases: `rpc: unavailable`. Try again."                                                                            |
| Error acting            | inline under the control that acted, ✕ and the API's sentence; the control is enabled again                                    | "The domain wasn't added: notes.example.com is already attached to acme/blog."                                                          |
| Offline                 | `OfflineChip` in the top bar; values keep their last state with "as of" times; every mutation is disabled with a reason        | "Offline · showing 14:02" / button description "Reconnect to ship"                                                                      |
| Reconnecting            | the chip, warn                                                                                                                 | "Reconnecting · trying again in 8s" (from `next_in` of `use_live_status()`)                                                             |
| Signed out              | the page stays; a sheet-styled panel replaces the content                                                                      | "You've been signed out. Sign in, and you'll come back here."                                                                           |
| Permission denied       | the page renders read-only where viewing is allowed; actions are disabled with who can act                                     | "Restoring is for owners and admins. Ask Ana Lima or Ben Ode."                                                                          |
| Not found, or no access | one response for both, so a URL doesn't reveal what exists                                                                     | "There's no project at acme/notes, or you can't see it. Your organisations →"                                                           |
| Sleeping app            | info word, never a problem colour; the wake time from the last wake                                                            | "Asleep. The next request wakes it; that took 1.2s last time."                                                                          |
| Cold start              | the topology node's `waking` state; the URL row adds nothing alarming                                                          | "Starting for a request."                                                                                                               |
| Cap reached             | one bad line per page that it affects, with what stopped and what didn't                                                       | "Spend cap reached: nothing new ships, and Acme's environments stay stopped until 1 January. Their data, domains and secrets are kept." |
| Person-only step        | a ○ row in "Only you can do these", also in To do                                                                              | "Only you can do this: Apple asks the account holder."                                                                                  |
| Unknown outcome         | the `UNKNOWN` stamp; no failure colour; no actions that assume either outcome                                                  | "Whether v42 shipped isn't known yet. The cloud is checking what the cluster runs."                                                     |
| Stale data              | the "updated" time turns warn after 30 minutes                                                                                 | "Usage last updated 2 hours ago; samples are delayed."                                                                                  |
| A newer console         | the cloud apps update themselves over the air like any leptoskit app; the web reloads on navigation                            | "A newer version of the console is ready. It loads the next time you open the app."                                                     |

The rules: an error names what failed and what still works; a state that isn't a problem never uses a problem colour; nothing is ever shown as failed until the API says so.

An empty state takes one of three shapes, by where it is: a first run (an organisation with no projects, Welcome) is a raised sheet with the `DISPLAY` heading, since it is the whole page and the start of everything; an empty part of a page that has other parts (App users and App orgs before the app has any) is a card with its icon tile and a card title, the size of the part it stands in for; a page that isn't there (not found) is the bare tile with the page title, and the way back. Forms say what a field needs in a hint under it that stays as it's typed in, never in a placeholder, and a field that must be filled is marked required for assistive technology (`aria-required`), the optional ones saying "(optional)" in their labels. The rail's Filter is the one exception to the placeholder rule: a search box whose placeholder is its visible name, labelled for assistive technology too. A field whose answer you need to go and get (the terminal page's code) is also described by the sentence that says how.

The drop-ins' sections (Account's Profile and Security, an organisation's General and Members) are tabs (`leptoskit_auth_ui::parts::section_tabs`): a tab list, each section a tab that says whether it's chosen and which panel it shows, the chosen one alone in the Tab order, the arrow keys, Home and End moving between them, and the section a tab panel; in forced colours the chosen tab is outlined, as a current page is.

## 17. The public site: how it works, and pricing

The landing page's cloud section (`crates/leptoskit_app/src/landing.rs`, `fn cloud`) describes the hosted pilot today. It becomes the product's front door. It stays in the site's register, Skribble ink (`--sk-*` tokens, drawn lettering, rough frames), because it's the public site, and it uses the site's `intro` and `rise`/`arrive` motion. The cloud's ideas show up in that register: the sheet, the signature and the stamps.

### 17.1 How it works

```text
Desktop: intro, then the sheet (7 columns) beside three steps (5)        Phone: intro, steps, then the sheet

LEPTOSKIT CLOUD                                    ← eyebrow
Sign it. The cloud ships it everywhere.            ← display size
Your server, database, web app, over-the-air updates and store releases, from one file and one command.

┌ a sheet in the site's rough frame ───────────────┐   1  $ lk cloud login
│ RELEASE v1                notes · production     │      Sign in once, from the terminal.
│ Server            1 × xs        $2.00   BUILT    │
│ Database          shared        free    MIGRATED │   2  $ lk cloud launch
│ Web               edge          free    LIVE     │      It reads leptoskit.toml, shows what it
│ iOS, Android      over the air  free    LIVE     │      will ship and what it costs, and asks.
│ App Store, Play   1.0.0         —       IN REVIEW│
│ ──────────────────────────────────────────────── │   3  Every release is a signed sheet
│ Signed off by  you                       ╱LIVE╱  │      Each place it ships stamps it. Roll back
└──────────────────────────────────────────────────┘      by signing an old one again.
```

- The sheet is static data, rendered with the cloud's own `ReleaseSheet` in the site's colours. As it scrolls into view (`in_view`), its lines write in, the signature writes, and the stamps land one by one, the same motions as §4. Reduced motion: everything at rest.
- Under it, one line in the site's hand: "Show your workings: turn any card over to see the Kubernetes underneath." with a small sheet that turns over when pressed (the one interactive piece; a `TurnCard` with the site's colours).
- Copy names nothing that hasn't been done (contract §12): no uptime numbers, no customer logos, no "production-ready" until a cluster is running and someone has been billed. Until then the eyebrow reads **LEPTOSKIT CLOUD · EARLY ACCESS** (open question 5).

### 17.2 Pricing

Pricing is a receipt, because that's how the console shows money, and because a feature grid with ticks is the generic thing to avoid:

```text
Desktop: three narrow receipts side by side; phones: stacked, Pro first

┌ HOBBY ─────────────────┐ ┌ PRO ───────────────────────┐ ┌ SCALE ─────────────────┐
│ Plan            $0     │ │ Plan                 $20   │ │ By agreement           │
│ One project, size xs,  │ │ Usage included      −$20   │ │ Dedicated nodes, or    │
│ sleeps when idle       │ │ Teams, domains, any size,  │ │ your own cluster with  │
│ Shared database 500 MB │ │ always on, autoscaling,    │ │ this cloud's workers.  │
│ 100 build minutes      │ │ continuous backups, stores │ │                        │
│ ────────────────────── │ │ ────────────────────────── │ │ ────────────────────── │
│ A month         $0     │ │ A month       from $20     │ │ Get in touch           │
│ Can't charge you.      │ │ Spend cap starts at $20.   │ │                        │
│ [ Start free ]         │ │ [ Start on Pro ]           │ │ [ Get in touch ]       │
└────────────────────────┘ └────────────────────────────┘ └────────────────────────┘

WHAT THINGS COST ON PRO, BY THE SECOND
Size xs  $2 a month always on · s $4 · m $8 · l $16 · xl $32
Database s (1 GiB) $5 · m (2 GiB) $10 · l (4 GiB) $20 · storage $0.20 a GB-month
Builds: Linux $0.005 a minute · macOS $0.04 a minute

FOR EXAMPLE
An always-on m app             $8.00
with an s database             $5.00
                              ──────
                              $13.00, inside Pro's included $20
```

- The prices are the catalogue's (contract §11); this page reads them from the same data the console does, so the two never disagree.
- Under the receipts, three questions in the voice of §6, answered in one or two sentences each:
  - "What happens at my cap?" New releases wait and running environments stop; nothing is deleted.
  - "What does sleeping cost me?" Nothing while asleep, and the first request waits about a second while it starts.
  - "Can I leave?" Your app is a leptoskit app: `lk deploy` runs it on your own infrastructure with `[infra]`.
- **Start free** and **Start on Pro** go to `/sign-in` (Pro with `?next=/<org>/settings/billing`).

## 18. Accessibility

What every screen above follows, gathered in one place:

- **Contrast**: every text token is ≥ 4.5:1 on the surfaces it's used on, and every control boundary ≥ 3:1 (§4's colour table, and "Where Cloud differs from the shared table" under it).
- **Never colour alone**: every state is an icon and a word; stamps are words; selection is a ✓ and a thicker border; changes are a mint wash and, for screen readers, the new value in a live region.
- **Targets**: every button is at least 44 × 44 (`min-h-11 min-w-11`), including mint tabs, Copy buttons and stepper buttons. A link is 44px tall and as wide as its words (`components::link` is `self-start`), so a short one such as a crumb or "Edit" can be narrower than 44px; it is always wider than WCAG 2.2's 24px. Copy keeps one width, as wide as "Copied" under wider text spacing (`min-w-[5rem]`), its word at the well's right edge as the `$` is at its left, so "Copied" never moves it or the command beside it.
- **Focus**: the dashed coral `:focus-visible` ring on every focusable element (§4); focus order follows reading order, which each screen states where it isn't obvious; expanding a `ConfirmPanel` or a row moves focus into it and closing returns it to the control that opened it. The console draws no overlays of its own; the one dialog is the drop-ins' confirm-it's-you, which leptoskit's `Modal` presents with its own focus scope, focus starting in its code field and going back to the control that opened it (§19 gap 9).
- **Keyboard**: "Skip to the page" is the first Tab stop: a link to `#page` (the `main`), so it works before the script loads, and once it has, it lands on the page's heading. Everything works with Tab, Enter and Space; `ChoiceRow` and `Stepper` take the arrow keys; `W`, `Shift+W` and `Esc` are shortcuts, never the only way, and work only while a card's own control has focus (2.1.4). There's no `/` shortcut: the shared language rules out bare-key shortcuts.
- **Screen readers**: stamps, the stage rail, the seal and the topology have sentence labels (§9.10, §10.2, §13.6). A control's name starts with the words it shows (an environment pill is named `production`, in a list named "Environments"; the plan chip is "Hobby plan", with "Billing shows this month's spend." as its description), so speech input reaches it. Live regions are there before they speak: each Copy has a polite "Copied" status, or, when the browser refuses the clipboard, a note under the command, seen and heard, says to select it by hand (the button keeps "Copy", as it can be pressed again), until the next Copy (a command's tokens are runs of one line of text, so a selection copies the command as one line, and a screen reader reads it as one); each form a polite notice for what it finished; the operator's Refresh is busy while the lists load and then says so; and a problem found on a press that leaves focus where it is is an alert. A press refused for its field's sake moves focus to the field, which is described by its problem; a refusal that's the form's own (`components::problem_kept`: a deployment under way, a cloud that can't be reached) is no alert, but describes the button pressed, and focus goes back to that button. New project's, New organisation's, the username's and Operator's Issue invite and Grant plan keep this one contract. Either way `focus::again` moves focus, and where focus was there already (Enter in the field, a press of the button by keyboard), or was on the page and lands on a button (Safari never focuses a clicked button, leaving focus on the body or on the page's `main#page`, which can take focus for the skip link and counts as the page; and a screen reader's cursor already on the button may not read it again), it says the problem once through `#cloud-announcer`, an alert the page puts on `<body>` as it starts and empties five seconds after it speaks; so no move of focus talks over an alert. Where focus lands on the button from the page, a screen reader that does read the button as focus arrives hears its description and then the alert, the problem twice: a trade-off taken on purpose, since the page can't tell which reader it has, and heard twice is better than not heard. A sentence split for mono code (`components::prose`) is heard whole. The rail's groups are labelled groups. In the generated iOS and Android apps live regions don't announce yet (§19 gap 3).
- **Reduced motion**: every motion in §4 has its at-rest form. `Motion` honours the setting on the web today; transitions and presences need gap 2.
- **Time**: nothing moves on by itself on a timer (§7.4), countdowns are text that's read, and the seal's one-minute blockhash limit is handled by preparing again, never by rushing the person.
- **Text size**: text is set in pixels; following the system text size in the native apps is part of gap 1.

## 19. Gaps in leptoskit

Each gap is something this design needs that leptoskit doesn't do yet, what the design does until it does, and the feature it asks for. None is designed around silently.

| #  | Gap                                                                                               | Where it shows                                                                                                                                                                                            | Today                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              | Proposed feature                                                                                                                                                                                                                                                   |
| -- | ------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 1  | Text on native: font families, `tabular-nums`, `truncate`, `tracking-*`, and the system text size | signatures and first-run headings (hand face), stamps (mono), price columns, the system text size                                                                                                         | web only; the iOS and Android apps draw the system face at fixed sizes, so signatures lose the hand and columns of prices don't align                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              | bundle fonts as app assets and map `font-[…]` to `UIFont`/`Typeface`; map `tabular-nums` to the platforms' monospaced digits; `truncate` and `tracking-*` to label properties; scale text with Dynamic Type and Android's font scale                               |
| 2  | Reduced motion for transitions and presences, and a way to read it                                | turn over, stamps, the seal, the column, the write-in on native                                                                                                                                           | `Motion` honours `prefers-reduced-motion` on the web; transitions and `entering` presences don't, anywhere; only Rive reads the setting natively                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | a `reduced_motion()` signal on every backend, and transitions and presences that skip to their end state when it's on                                                                                                                                              |
| 3  | Live regions in the generated iOS and Android apps                                                | stage changes, "copied", the seal's progress, the receipt's total                                                                                                                                         | `aria_live` and `Role::Status` reach the web; the generated apps' renderers don't map them, so nothing is announced                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                | map polite and assertive live regions to `UIAccessibility.post(.announcement)` and `accessibilityLiveRegion` in `leptoskit_bridge_ffi/mobile`                                                                                                                      |
| 4  | Multi-line text input on native                                                                   | importing a pasted `.env`, pasting a PEM key, a note when marking a step done                                                                                                                             | `aria_multiline` is a label; native text fields stay one line                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | `TextInput().multiline(rows)` drawn as `UITextView`/multi-line `EditText` and a `<textarea>` on the web                                                                                                                                                            |
| 5  | Breaking long words                                                                               | logs, digests, URLs, DNS values                                                                                                                                                                           | the Tailwind compiler has no `break-all` or `break-words` on any backend. On the web the console works around it in `document_css`: the page sets `overflow-wrap: break-word`, an inline code chip `anywhere`, and a command's tokens break only when one is longer than its line                                                                                                                                                                                                                                                                                                                                                                                                                                  | `break-all` and `break-words` mapped to character wrapping on UIKit, AppKit and Android                                                                                                                                                                            |
| 6  | Solana transaction signing                                                                        | the seal (§13.6)                                                                                                                                                                                          | `leptoskit_auth` signs sign-in messages through Wallet Standard in the browser; native wallets answer `unsupported`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                | `sign_transactions(&[bytes])` and `sign_message(bytes)` through Wallet Standard on the web and Mobile Wallet Adapter (Seed Vault) on Android; iOS through wallet deep links or not at all, stated                                                                  |
| 7  | Device-flow request origin                                                                        | `/device`: "Started 40 seconds ago, near Berlin" (§7.4)                                                                                                                                                   | `DeviceRequest` carries the app, scopes and code, not when or where the request started                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | add `requested_at`, a coarse location from the requester's IP, and the client's host name to the device request of `leptoskit_idp`                                                                                                                                 |
| 8  | Dashed and dotted borders                                                                         | the unsigned signature line, asleep topology nodes                                                                                                                                                        | the compiler has no `border-dashed`; the design draws them as `Vector` paths with `Stroke::dashes`, and in the browser a tab row's rule is made dashed by CSS (`border-bottom-style: dashed` in `document_css`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | `border-dashed` and `border-dotted` on every backend                                                                                                                                                                                                               |
| 9  | Focus scopes and overlays (**closed for dialogs**: `Modal`)                                       | the drop-ins' dialog that asks to confirm it's you, and their account and organisation menus; the console's own pages, which have no command palette, dropdowns, modal confirms or bottom sheets (§2, §3) | `Modal` holds focus while open, returns it on closing, closes on `Esc` or a press around it, and is announced as a modal dialog. The drop-ins build their dialog and menus on it, and the console draws them in its own look (`own_look`: a card on the palette's `scrim`, the menus as cards). The console's own pages still use none, by choice (§2): a step is a page or a card's back, and nothing that matters hides behind a press                                                                                                                                                                                                                                                                           | menus and bottom sheets as leptoskit builders, so the console could offer them in its own pages with one behaviour on every backend                                                                                                                                |
| 10 | Route paths for axum 0.8                                                                          | the console's server                                                                                                                                                                                      | `axum_path` in `leptoskit_router` writes `:org`, which `leptos_axum` 0.9 refuses at startup, and the not-found catch-all can't sit beside `/[org]` in axum's table; the console rewrites `:name` to `{name}` and renders any address no page claims from a fallback, which answers with the not-found page and a 404                                                                                                                                                                                                                                                                                                                                                                                               | `axum_path` writes `{name}`, and the generated route list leaves the catch-all to a fallback                                                                                                                                                                       |
| 11 | A focus variant                                                                                   | the focus ring on every control (§4, §18)                                                                                                                                                                 | the compiler has no `focus:` or `focus-visible:` variant; in the browser the ring is a `:focus-visible` rule in `style::document_css` (3px dashed `focus`), and `focus_ring` only follows which control has focus; native apps draw the platform's own ring                                                                                                                                                                                                                                                                                                                                                                                                                                                        | `focus-visible:` on every backend                                                                                                                                                                                                                                  |
| 12 | Keys with nothing focused                                                                         | `W`, `Shift+W`, `Esc` (§3)                                                                                                                                                                                | `on_key` on the root view hears keys only while focus is inside it, so straight after a page loads the keys do nothing until something is focused; nothing more is done, since the keys are shortcuts, never the only way                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | a window-level key handler, or focus placed on the page's main region when it loads                                                                                                                                                                                |
| 13 | A page's document title (**closed**: `leptoskit::web::Meta::set_title`)                           | every page                                                                                                                                                                                                | each page sets its title through the web meta (`app::page_title`, `app::shown_title`): the page, then the organisation's or project's name, then the product; a missing page is "Page not found"; before that each page named itself only in its `h1`                                                                                                                                                                                                                                                                                                                                                                                                                                                              | a title on file-route pages, set on the web and as the window title on desktop                                                                                                                                                                                     |
| 14 | A remembered appearance                                                                           | the top bar's appearance switch                                                                                                                                                                           | in the browser the choice is kept in local storage and put back once the page is live, but the server can't know it, so a page whose choice differs from the device shows the device's appearance until the Wasm loads; off the browser nothing keeps the choice, and a guest can't read whether the device is dark, so on a dark device the switch's first press changes nothing you can see                                                                                                                                                                                                                                                                                                                      | an appearance that persists per device on every backend and that a server render can read (a cookie leptoskit sets with `appearance::set`), and the device's setting readable from `leptoskit::appearance` on every backend                                        |
| 15 | **Closed.** Semantic elements kept across renders on the web                                      | every page in a browser: typing, pressing, focus                                                                                                                                                          | `leptoskit_native` draws `main`, `nav`, `ul`, `li`, `section`, `h1`–`h6` and the other landmark tags with tachys' `custom("main")`. tachys 0.3.0-rc1 rebuilds a custom element in place only when its tag equals the DOM's `tagName`, which the browser upper-cases (`MAIN`), so every render replaces each of those elements and everything inside it. In the console, whose pages sit in `<main>`, a keystroke in a field drops focus after the first character and a press loses its click when its focus change re-renders the page. The console keeps its landmarks, lists and headings and works around nothing; with `tagName` lower-cased in the browser as a diagnostic, typing, focus and presses behave | in the web renderer of `leptoskit_native`, typed tachys elements (`html::main()`, `html::ul()`, …) for semantic tags, or a case-insensitive tag comparison in tachys; and a browser test that a semantic container keeps its DOM node and focus across a re-render |
| 16 | Text that wraps in a row on the web                                                               | any `Text` beside another child in a `flex-row`: the device page's scopes, the sign-in sheet's list                                                                                                       | the layout engine, and so the headless tests and native, measures such a text against the row's remaining width and wraps it; the web renders it with `flex-shrink: 0` at its full width, so a long line runs past the sheet. The console gives those texts `flex-1`                                                                                                                                                                                                                                                                                                                                                                                                                                               | the web renderer giving text the width the layout engine gives it (`min-width: 0` and shrinking text by default, or the measured width), and a browser test comparing a wrapped row against the headless frame                                                     |

**Checked, and not gaps**: picking files (`leptoskit_plugin_document_picker`, web and native), clipboard, haptics, QR codes as `Vector` paths, charts as `Vector` paths, connection state and offline queues (`use_live_status()`), virtualised lists (`leptoskit_virtual`), scroll position (`scroll_offset`), transforms and transitions on iOS, macOS, Android and the web, ARIA roles including `Switch`, `RadioGroup`, `SpinButton` and `Status`, real form controls in the generated apps, push notifications, and deep links. One documentation fix falls out of this: the component reference's "Backend availability" still says the generated apps don't draw the form controls.

## 20. What the design needs from the API

The contract's operations (§6) cover most screens. These additions are what the design assumes; each names the build PR that needs it.

| #  | Addition                                                                                                                                 | Why                                                               | PR    |
| -- | ---------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------- | ----- |
| 1  | Reserved slugs: the console's route words (§3)                                                                                           | `/acme/settings` must not be a project                            | UI 1  |
| 2  | The signer on each deployment: person or token, and via (web, CLI with host name, token's client)                                        | the signature (§9.2)                                              | UI 2  |
| 3  | `deployments::in_flight` for an organisation, live                                                                                       | the shipping chip, the Releases tab, projects' states             | UI 1  |
| 4  | `projects::environment_status`, live: per process ready/desired, asleep, waking, restarts, wake times, out-of-memory kills, last heard   | topology, health, sleeping and unknown states                     | UI 2  |
| 5  | `deployments::preview_release`: a release's lines, costs and fine print without shipping                                                 | draft sheets for rollbacks, ship again, store releases and GitHub | UI 2  |
| 6  | Per-line progress and stamps in `deployment_events`; build steps with cache hits; the native fingerprint decision; a `reconciling` event | the sheet's lines, the Build station, the `UNKNOWN` state         | UI 2  |
| 7  | `build_logs` as a live query                                                                                                             | the build log streaming in (§8.2)                                 | UI 2  |
| 8  | `create_project` returning what `launch` found (targets, `.env` names, never values); a starter's source for `lk cloud project clone`    | the page coming alive; "Get the code"                             | UI 2  |
| 9  | `billing::plans` with unit prices per size and meter; `usage` with a forecast and `updated_at`                                           | the price as you move (§11.3), the cost chip and meter            | UI 1  |
| 10 | Scale changes as events, and a flag when an environment differs from its last `leptoskit.toml`                                           | "Applied by", "differs from `leptoskit.toml`"                     | UI 3  |
| 11 | Domains: the records required, what DNS answered for each at the last check, and certificate state                                       | the record table (§12.2)                                          | UI 3  |
| 12 | Databases: migrations applied with their release, backup kinds, restore's expected impact, restore to a time                             | §12.3                                                             | UI 3  |
| 13 | Invitations: list pending and revoke                                                                                                     | §14.2                                                             | UI 3  |
| 14 | `billing::invoices`, and what a reached cap stopped                                                                                      | §14.4, the cap-reached panels                                     | UI 3  |
| 15 | `stores::check_store` (the store client's dry-run checks on a worker)                                                                    | the doctor (§13.2)                                                | UI 3  |
| 16 | A done state per report step, and marking person steps done                                                                              | §13.4                                                             | UI 3  |
| 17 | Signing requests prepared when the person presses Sign, with the publisher's balance, an expiry, and the decoded transactions            | blockhashes expire in about a minute (§13.6)                      | UI 3  |
| 18 | A `todo` query across organisations, and a push topic per person                                                                         | To do and its notifications (§13.5)                               | UI 3  |
| 19 | GitHub: app installation, repositories, `leptoskit.toml` at a ref, and `git` sources                                                     | "From GitHub" (§8.3); after UI 3                                  | later |
| 20 | Request metrics (rate, latency, errors)                                                                                                  | not designed; the health card says where they live today          | later |

## 21. Build order

Three pull requests, matching the contract's UI slices. Each ships screens that work end to end against the fake control plane, in light and dark, on the web and in the iOS and Android apps, with insta snapshots of the trees and screenshots of each screen at 400px and 1280px attached to the pull request.

**UI 1: the shell and signing in.**

- `leptoskit_design` with the admin's look-only builders moved out of `leptoskit_admin` (§5), then `leptoskit_cloud_app::style` with the `--cloud-*` tokens.
- The shell: top bar, rail, tab bar, the layout grid, `OfflineChip`, keys.
- `/sign-in`, `/sign-in/email`, `/welcome`, `/device`, `/organizations`, `/account`, `/<org>` (projects, with its empty state).
- Components: the sheet primitives, `Stamp`, `TurnCard` with the mint tab, `CommandBlock`, `QrCode`, `EnvRow`, `CostMeter` (the chip), `ShippingChip`.
- Operations: `leptoskit_auth` client functions, `leptoskit_idp` device flow, `account::whoami`, `organizations`, `create_organization`, `projects::projects`, `billing::subscription`, `usage`. Needs §20 #1, #3, #9.

UI 1 to UI 3 as built (December 2026), and where they differ from the plans here:

- **Built**: the shell (top bar, rail, tab bar, keys), signing in, `/welcome`, `/device`, `/organizations`, `/account`, an organisation's projects and its empty state, `/<org>/new`, a project, an environment with its app users and app organisations, Billing, Organisation settings (the auth drop-ins, restyled), Operator, and not-found. Gap 15 is closed: typing, presses and focus work in the browser.
- **No `leptoskit_design` yet.** The tokens are `leptoskit_cloud_app::style` and the components `leptoskit_cloud_app::components`. Pieces the admin also has keep the admin's names and behaviour (`Tone`, `status_word`, `Kind`, `link_button`, `link`, `raised`, `margin_note`, `mint_tab`, `mark`, `icon`), so moving them out later is mechanical.
- **Operations that don't exist yet sit behind a boundary.** `data::InFlight` (§20 #3) has one state, `NotAvailable`, so the shipping chip stays hidden, and the cost chip names the plan without a spend. The plan's terms come from `billing::plans` and, on Welcome and an organisation's page, the grant from `billing::subscription` (`data::plan_terms`). Whether a paid plan is a choice comes from `plans.sells` (the cloud takes payment, by card or on chain): "Nothing charges you until you choose a paid plan" only where it does, "this cloud's operators grant its other plans" where it doesn't. Sign-in's list says "Start free, with no card asked for", true on every cloud.
- **Redirects.** The server answers a signed-out visit to a console page with a redirect to `/sign-in?next=…`. In the browser, a session that ends in place keeps the page and offers to sign in and come back: nothing moves on by itself. Signing out reloads the page at `/sign-in`, so nothing one account loaded stays in memory for the next.
- **Left out, with the reason.**
  - The release sheet, release history, logs, Releases and To do wait for their operations (UI 2).
  - On `/device`: "Started 40 seconds ago, near Berlin" needs gap 7; the Approved stamp has no time, because the decision doesn't return one; an expired code and a used code read the same, because the server doesn't tell them apart.
  - "Signed in on" lists browser sessions only; terminals signed in with the device flow aren't listed.
  - `/` opens the personal organisation, or the first one, rather than the one opened last.
  - Sign-in (§7.1) is the email sheet without a signature line; Welcome (§7.3) is the greeting, the plan and the two steps, without answer buttons; New project (§8) has two cards, not three; the empty projects page (§10.1) is a sheet with the steps; Billing (§14.4) is the Plan and Usage cards, without the receipt. Each section's "As built" paragraph says what is there.
- **The first-run pages learn about projects in the browser.** Away from an organisation's own pages, its projects (for the rail, `/welcome` and the "Your account is ready" of `/device`) wait on `whoami`, and the server can finish a page before such a query answers, which made hydration fail now and then. So only the live page asks.

**UI 2: a new project, the release sheet, and logs.**

- `/<org>/new` (terminal and starter), the release sheet and its stations, drafts (`/ship`), release history, logs, the overview.
- Components: `ReleaseSheet`, `SheetLine`, `StageRail`, `Signature`, `BlockerPanel`, `ListeningChecklist`, `LogView`, `Topology`, `ConfirmPanel`, `StepList` (What to do next).
- Operations: `projects::create_project`, `project`, `environments`, `create_environment`; `deployments::deploy`, `deployment`, `deployments`, `deployment_events`, `cancel_deployment`, `rollback`, `build_logs`, `runtime_logs`; `billing::estimate`. Needs §20 #2, #4–#8.

**UI 3: settings, domains, billing and stores.**

- Scale and cost, variables and secrets, domains, database, project settings, members and invitations, tokens, billing, stores, publishing, the seal, To do.
- Components: `SizePicker`, `Stepper`, `Toggle`, `ChoiceRow`, `Receipt`, `ChangeSlip`, `DnsRecords`, `OnceValue`, `StoreTile`, `DoctorList`, `Seal`.
- Operations: `projects::update_environment`, `delete_environment`, `delete_project`; `config::*`; `domains::*`; `databases::*`; `account::members`, `invite_member`, `accept_invitation`, `set_member_role`, `remove_member`; `tokens::*`; `billing::*`; `stores::*`. Needs §20 #10–#18, and gap 6 for the seal (until it lands, the seal page explains that signing needs the browser wallet support and says `lk publish` will sign with your own keypair once its dApp Store client lands, contract §10).
- The operator views (§15) are plain tables and can follow as a small fourth pull request if UI 3 runs long.

## 22. Open questions

1. **Should the console change scale at all?** `leptoskit.toml` is the source of truth, so a console change drifts from it. **Recommendation**: allow it, show the drift on the process and on the next sheet (§11.4), and later, with GitHub connected, offer "Open a pull request that changes `leptoskit.toml`" instead of applying directly.
2. **What should Pro's spend cap start at?** **Recommendation**: $20, the usage Pro includes, so moving to Pro can't cost more than the plan until someone with billing rights raises it. It's the honest default, and it makes the cap something people meet on purpose rather than discover on an invoice.
3. **Should a change to variables or secrets make its own release?** Today it applies at the next release, which surprises people. **Recommendation**: yes, as a "config release" that skips building like a rollback does, with its own sheet ("Secrets: SMTP_PASSWORD v3 → v4"). Until the contract has one, the slip offers **Ship v42 again with this** (§12.1).
4. **Ship the native apps before fonts reach native (gap 1)?** Signatures would be in the system face. **Recommendation**: yes. Placement, pen-blue ink and "Signed off by" still read as a signature; the hand face arrives with gap 1, and nothing else in the native apps depends on it.
5. **Publish prices on the landing page before anyone has been billed?** **Recommendation**: yes, labelled "early access" with the prices marked as proposed (§17.1), because the receipt is the product's argument and hiding it would make the cloud look like every other "contact us" beta.
