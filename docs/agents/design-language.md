# leptoskit design language

One visual language for every surface leptoskit ships: the public website (`crates/leptoskit_app`, the landing page), the documentation (`crates/leptoskit_docs` with `docs/src/theme/skribble.css`), LeptosKit Cloud's console (`crates/leptoskit_cloud_app`), the admin (`crates/leptoskit_admin_pages`), and DevTools (`crates/leptoskit_devtools` and the hub's page). Each surface has its own design notes ([website](website-design.md), [Cloud](cloud-design.md), [admin](admin-design.md), [DevTools](devtools-plan.md)); this page is what they share. When a surface's notes and this page disagree, this page wins, and the surface's notes should be updated to match.

The website and docs are the reference implementation. Their tokens live in `docs/src/theme/skribble.css`; the landing page aliases them in `crates/leptoskit_app/web/landing.css`.

## Paper and ink

Everything is drawn on warm paper with a pen. Things a person makes (headings, prose, buttons, signatures) are in the sketch hand. Things a machine makes (code, commands, logs, identifiers, prices, counts, stamps) are in the drawn mono, so figures line up. Ornament is earned: the more someone is working rather than browsing, the quieter the page gets.

Three registers use the same tokens at different volumes:

| Register   | Surfaces                        | Lettering                                 | Frames and artwork                                                                                                | Motion                                                    |
| ---------- | ------------------------------- | ----------------------------------------- | ----------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------- |
| Expressive | landing page, first-run screens | display sizes, the sketch hand everywhere | rough frames, hatching, illustrations, the offset block under the primary CTA                                     | pen-stroke reveals, scroll-driven stage                   |
| Reading    | docs                            | sketch body at 18px, mono for code        | rough frames on code blocks, callouts and tables; rules under headings                                            | none beyond hover and focus                               |
| Working    | Cloud console, admin, DevTools  | sketch body at 15px, mono for data        | hairlines for dense UI; rough frames only on the one object a screen is about (the release sheet, an empty state) | state changes only (press, turn over, changed-value wash) |

A screen never mixes registers inside one component. A working screen may open with an expressive heading on first run, and that's all.

## Colour

Canonical values. Each surface may alias them under its own prefix (`--lk-`, `--cloud-`, `--admin-`), but not change the value. Contrast is WCAG 2.2, against `paper` unless the row says otherwise.

| Role             | Token (site)                          | Light                           | Dark                            | Use                                                                            | Contrast (light / dark)         |
| ---------------- | ------------------------------------- | ------------------------------- | ------------------------------- | ------------------------------------------------------------------------------ | ------------------------------- |
| paper            | `--sk-paper`                          | `#fffaf0`                       | `#1b1720`                       | page background                                                                |                                 |
| surface          | `--sk-paper-2`                        | `#fdf3e4`                       | `#241e2b`                       | code blocks, cards, rails, the header's tint                                   |                                 |
| sunken           | `--sk-paper-3`                        | `#f6e6d8`                       | `#32283a`                       | inline code, inputs, wells, skeletons                                          |                                 |
| line             | `--sk-rule`                           | `#d9cdc1`                       | `#463c4d`                       | decorative hairlines                                                           | decorative only                 |
| control line     | `--lk-control-line`                   | `#8a7f96`                       | `#827591`                       | borders a person must see: inputs, toggles, table frames                       | 3.6:1 / 4.1:1 (non-text)        |
| ink              | `--sk-ink`                            | `#34283f`                       | `#f3ebdf`                       | text, headings, frames, icons                                                  | 13.3:1 / 14.9:1                 |
| quiet            | `--sk-quiet`                          | `#6f6273`                       | `#b9adbd`                       | secondary text, captions, code comments                                        | 5.5:1 / 8.2:1 (4.7:1 on sunken) |
| coral            | `--sk-coral`                          | `#e2674d`                       | `#f08e76`                       | accents in artwork, the second hero line, underlines; large text only in light | 3.2:1 / 7.4:1                   |
| coral text       | `--sk-coral-text`                     | `#b8432b`                       | `#f08e76`                       | coral words at body size, focus rings in light                                 | 5.2:1 / 7.4:1                   |
| sun              | `--sk-sun`                            | `#ffcc4d`                       | `#f2c14e`                       | the primary button's fill, highlighter, hatching                               | fill only; ink on sun 10.4:1    |
| mint             | `--sk-mint`                           | `#3fb3a4`                       | `#5cc8b8`                       | machinery: the workings rail, "it ran" accents                                 | fill only in light              |
| mint text        | `--lk-mint-text`                      | `#1d7468`                       | `#5cc8b8`                       | mint words on paper                                                            | 5.4:1 / 8.8:1                   |
| lilac, sky, pink | `--sk-lilac`, `--sk-sky`, `--sk-pink` | `#9c7bd4`, `#4e8fda`, `#e57aa0` | `#b89ce6`, `#79aef0`, `#f09bbb` | illustration and platform tints only, never text                               |                                 |
| on accent        | `--sk-on-accent`                      | `#2a2033`                       | `#1d1722`                       | text on sun, mint and coral fills                                              | ≥ 6:1                           |
| pen              | `--lk-pen`                            | `#27348b`                       | `#a9b4ff`                       | a person's signature (Cloud's release sheet)                                   | 10.4:1 / 9.0:1                  |

State colours are for state only, always with an icon and a word, never alone:

| State | Light     | Dark      | Icon | Contrast (light / dark) |
| ----- | --------- | --------- | ---- | ----------------------- |
| good  | `#1f7a45` | `#5fd08a` | ✓    | 5.1:1 / 9.1:1           |
| warn  | `#9a5b00` | `#e3b341` | !    | 5.2:1 / 9.1:1           |
| bad   | `#b8233f` | `#ff8a9e` | ✕    | 6.0:1 / 7.9:1           |
| info  | quiet     | quiet     | •    | as quiet                |

Rules:

- Dark is not an inversion. The dark paper is a warm aubergine, never neutral grey or black, and tints are mixed toward paper in OKLCH so their hue survives (`color-mix(in oklch, var(--sk-mint) 18%, var(--sk-paper))`).
- Coral at `#e2674d` is never body-size text on light paper; use `coral text`.
- Don't introduce a new hue. A surface that needs one more role takes it from this table or asks for it to be added here.

**Drift to fix.** Cloud, the admin and DevTools currently use an older product palette: ink `#16111f`, ember `#e5304f`, paper `#faf6f0`, mint `#14bf9b`/`#5ef2c2`. Map them as `cloud-ink` → ink, `cloud-ink-2` → ink at 80% mixed into paper, `cloud-ink-3` → quiet, `cloud-ember` → coral, `cloud-ember-text` and `cloud-ember-fill` → coral text, `cloud-mint` → mint, `cloud-mint-text` → mint text, `cloud-paper` → paper, `cloud-surface` → surface, `cloud-sunken` → sunken, `cloud-line` → line, `cloud-control-line` → control line, `cloud-pen` → pen. The underside (the back of a card) stays ink in both themes.

## Type

Two drawn faces, each served as a preloaded Latin subset with `font-display: swap`, with the full file behind a `unicode-range` for everything else. Both ranges are the files' exact character maps (the full face lists only what its subset lacks), so a page fetches a full font only for a character that font really draws:

- **Skribble Noto Sketch** (`--sk-font`) for display, headings, body, buttons, fields and navigation.
- **Skribble Mono Playful** (`--sk-mono`) for code, commands, logs, identifiers, numbers that must line up, keycaps, eyebrows and stamps.

Each face ships one weight. Set `font-synthesis: none`; hierarchy comes from size, ink (ink, quiet) and face (mono for labels), never from fake bold. The mono face has a bold; use it only in code highlighting. Emphasis in prose: `strong` is a highlighter band behind the lower half of the words, in ink (sun in light, sun at 30% in dark, `Mark`/`MarkText` in forced colours), so it never reads as a link; never on a `strong` that holds code; `em` allows a synthesised slant (`font-synthesis: style`), the one exception to the rule. Under `prefers-contrast: more` both drawn faces give way to plain system faces. Any reader can ask for the same with **plain lettering**: the docs header's "Aa" toggle (`aria-pressed`, saved as `lk-lettering` and applied before first paint by `theme.js`, so the landing page honours it too) sets text and code in the system faces, while headings, the brand and the drawn frames stay. The Latin subsets also carry `×` (sizes such as 390×844), and the mono's `▶`/`◀` for diagrams, so ordinary docs pages never pull in a full font. Code turns on the mono's `zero` feature, so `0` never reads as `O`.

Fallbacks are sans, never handwriting: body text falls back to a metric-matched sans (`size-adjust: 116%`, `ascent-override: 66.5%`, `descent-override: 22.5%` on a `local()` Arial-class face, and a second face for DejaVu Sans, which is 14% wider, at `101.6%`) and then `system-ui`, so the page doesn't reflow when the drawn face arrives. Handwriting fallbacks (`Segoe Print`, `Comic Sans MS`) are banned. The sketch face has no arrows, so its stack borrows `U+2190–2199` from the mono subset through a family of its own (`SkribbleArrows` in the docs, `SkribbleArrowsLatin` on the landing page); never list the whole mono family in the sketch stack, which would pull in its bold.

| Role                           | Register   | Face                                | Size                                                  | Leading                     |
| ------------------------------ | ---------- | ----------------------------------- | ----------------------------------------------------- | --------------------------- |
| Hero                           | expressive | sketch                              | `clamp(3rem, 2rem + 5vw, 6rem)`                       | `--sk-leading-display` 1.15 |
| Section title                  | expressive | sketch                              | `clamp(2.2rem, 1.6rem + 2.6vw, 4rem)`                 | 1.15                        |
| Section intro                  | expressive | sketch                              | 1.125rem (1.05rem under 700px)                        | 1.6                         |
| Page title (h1)                | reading    | sketch                              | 3rem (2.2rem on phones)                               | 1.2                         |
| h2 / h3 / h4                   | reading    | sketch                              | 2rem / 1.5rem / 1.3rem (1.6 / 1.3 / 1.2rem on phones) | 1.2–1.3                     |
| Body                           | reading    | sketch                              | 1.125rem (18px)                                       | 1.65                        |
| Body                           | working    | sketch                              | 15px                                                  | 1.5                         |
| Card title                     | working    | sketch                              | 18px                                                  | 1.3                         |
| Labels, captions               | all        | sketch                              | 13px minimum                                          | 1.4                         |
| Code                           | all        | mono                                | 0.8em of the surrounding text, 13px minimum           | 1.65                        |
| Eyebrows, group labels, stamps | all        | mono, capitals with 0.08em tracking | 12px minimum (0.75rem)                                | 1.3                         |

Floors: the sketch face breaks up below 13px and the mono face below 12px. Nothing a reader must read goes smaller; 11px mono is for keycaps only. Prose is held to about 68 characters a line (`max-width: 40rem` at 18px).

## Space

A 4px base. The expressive register uses fluid steps (`--space-section: clamp(3.5rem, 2.25rem + 4vw, 6rem)`, `--space-stack: clamp(2rem, 1.5rem + 1.6vw, 3rem)`, `--space-card: clamp(1.5rem, 1.1rem + 1.2vw, 2.25rem)`); the reading and working registers use the 4px scale (Tailwind's scale on product surfaces). Space above a heading is three to five times the space below it. One page gutter: `max(5vw, calc((100vw - 1320px) / 2))` on the landing page, and the docs and console headers line their logo up with their content's gutter.

## Shape, frames and elevation

- **Rough frames** are generated, never hand-drawn per page: `docs/site/src/ink.rs` draws `box`, `card`, `frame`, `rule`, `edge`, `underline` and `hatch` SVGs with `skribble_rough` from fixed seeds, and CSS applies them as masks in `currentColor`. A frame must not be stretched out of shape: a box taller than about three times its width uses fixed-thickness edges (`rule` top and bottom, `edge` left and right), not one stretched mask.
- **Hairlines** are 1px rules in `line` (decorative) or `control line` (needed). Working surfaces draw dense UI with hairlines; native platforms draw rules as 1px views, not per-edge borders (see [Cloud §4](cloud-design.md)).
- **Corners.** Rough frames have no radius, and neither does anything filled inside one (a button's sun fill, a preview panel): a rounded fill under a rough frame shows its corners. Hairline cards use `rounded-xl` (12px), controls `rounded-lg` (8px), pills full, paper objects (sheets, stamps) 4–6px.
- **Elevation** is a hard offset block, never a blurred shadow: a sibling behind the element, offset 4px right and 4px down, filled ink (sun under the primary CTA, coral-warm under Cloud's primary button). Pressing a raised button moves it onto its block.

## Components

- **Primary button:** sun fill, ink frame (`box-4`), ink text, offset block; one per view. **Secondary:** the sketch underline link with an arrow. The docs, the landing page and Cloud's first-run screens share this pair; a gradient or glow button is off-language.
- **Links** are underlined (`text-underline-offset: 0.22em`), ink, coral on hover. `→` marks a link that stays on the site, `↗` one that leaves it; both arrows are `aria-hidden`, and repeated link text ("Read the guide") gets a distinguishing accessible name.
- **Focus** is never removed: a dashed 2.5px ring, `coral text` in light and coral in dark (3:1 against every tint it can sit on), offset 3px.
- **Code blocks:** surface fill, a rough frame, a title strip with the language and Copy (Copy never sits over code; the strip comes with the page and keeps its height when Copy appears), mono at 0.8em, a right-edge fade when the block scrolls.
- **Inline code** is a sunken chip that never breaks inside a short name. A long identifier or path breaks only at a seam the generator marks with `<wbr>`: before a method's `.` (never before a file extension such as `.rs`), after `::`, `,`, `/` or `|`, after the `-` of a hyphenated word (never inside `--flag`), and after `_` only between long words of a long name. A call keeps its `(` with its name. Code with spaces wraps at them only past 20 characters, and then only at them: each word is an `lk-tok` span that never breaks, so `--platform` never splits after its dashes; `lk run` stays whole. Tables with five columns set a size smaller and keep prose columns at least 8rem, so they fit the column at 1440px. Commands and file names inside marketing copy are the same chip, never plain text (`lk` set in the sketch face reads as "Ik"); a long command there wraps between its words, never inside `--locked`.
- **Callouts:** an opaque, square surface fill (the dot grid never shows through text) inside a four-edge rough frame, an icon and a word.
- **Tables:** a four-edge rough frame on an outer box, and the table scrolls inside it (`.lk-table > .lk-table-scroll`), so the frame never scrolls away. Code in cells wraps at its seams; a table still wider than its column scrolls inside a labelled, focusable region ("Table 2 of 5") with a thin visible scrollbar and a fade on the scroller, not the frame. On a phone, a table of three or more columns drops the frame and becomes one card per row: the first cell is its title, and each other value sits under its column's heading, which is set above it in mono, in sentence case like the heading itself.
- **Contents ("On this page"):** a column beside the article on wide screens; below 75rem, a closed bar under the breadcrumb that sticks under the header as the page scrolls and names the section being read ("On this page · Testing a screen"). It is rendered with the page (never inserted by script), has 44px rows, and closes when a link in it is chosen. The current section is the last heading above 20% of the viewport (at most 160px down), marked with `aria-current` in both lists.
- **Docs home** is titled "leptoskit documentation" and is a docs landing, not a second marketing page: the hero (with the landing's headline), a three-command quickstart, six cards, one screen of code, one live example, and where things stand. The long overview, the deploy tracks and over-the-air updates live in the Overview chapter. A first-time path puts prerequisites, install and `doctor` before anything for CI or monorepos.
- **Sidebar:** chapters with children have a separate disclosure button beside the link, rendered with the page, so the list doesn't shift while the script loads; children are open only on the current chapter's branch. Group names are sentence case ("Start here", "Full stack and data"), and a group holds more than one chapter. Without script, every branch is open and the search and theme buttons are hidden.
- **Search:** a dialog whose drawn line is its edge (the frame's insets cancel the drawing's own margin, so no paper shows outside it; on paper-2 in dark, so it holds its shape on the dimmed page); the active result reads like the current chapter, a sun wash and an ink tick at its left. Its padding keeps the field, the key hint and the results inside the drawn edge, and focus shows on the field's drawn rule (coral), never as a crisp line across the dialog. On a phone a result's snippet wraps to two lines. A term found in a section is labelled with its page ("Button · Forms and inputs"). Common synonyms ("auth", "deploy") and a one-typo correction ("tabel" shows results for "table", and says so) mean a search rarely comes back empty. The `esc` hint is a button that closes the dialog; on a touch screen it reads "Close" in ink with a wavy coral underline.
- **Players** (the docs' live examples) are framed like code blocks, four ruled edges around the device, with a quiet drawn rule under the toolbar. The Web/native switch reads like tabs: words in the quiet ink, the chosen one in ink with a coral underline. The app's own screen inside stays smooth.
- **Icons** are drawn: generated `skribble_rough` glyphs in a fixed box, or a single icon font subset that ships with the page. Never a mix of Unicode symbols that fall back to system fonts.
- **Status** is icon + word + state colour, and a stamp on Cloud's release sheet.
- **Header:** 4.5rem tall on every surface, with the same lockup (the drawn mark at 2.25rem and "leptoskit" set in the sketch face at 1.65rem, never a logo image of the word) and gutter, and search, GitHub, plain lettering ("Aa") and the theme toggle (sun in light, moon in dark, saved as `lk-theme` and read by every surface) at the right. The landing page and the docs share it. The brand never shrinks: when the row runs short, the GitHub link moves into the chapter drawer ("Source on GitHub", below 26.5rem) and the landing's Aa goes (below 30rem), before anything overlaps. Navigation labels say where they go ("Platforms", "Live demo", "Deploy"), not slogans. On a phone, the landing header's navigation row stays pinned while the brand row scrolls away; the buttons never shrink, the name steps down at 360px and the mark stands alone below 336px. On a short screen (under 34rem tall: a phone on its side, a laptop at 200% zoom) headers and sticky bars scroll away with the page.

## Motion

Motion is a pen: things draw in (clip reveals along the stroke) or settle into place. A pinned, scroll-driven stage pins only where it fits (wide screens from 600px tall, stacked tablet layouts from 820px tall and 701px wide, so the map and its caption both fit); anywhere else it is the static grid with its animations off. Phones never pin: a phone's height would leave the scene a strip too small to read, so there the scenes sit in a row that swipes sideways (each 86% of the screen, the next peeking at the edge), with the platform names under the row to jump along it and the one in view underlined, and the widget map's labels switch to the platform in view. A selector that hides part of the stage must outrank the page's `#site [data-…]` rules (write `#site #id`), or it silently loses. Content never fades in, so contrast checks and the largest paint never wait on opacity. Scroll-driven motion lives behind `@supports (animation-timeline: view())`, `prefers-reduced-motion: no-preference` and a minimum height; everything has a static form that shows the same information. Under reduced motion, everything is at rest. Smooth scrolling is only for in-page clicks (`html:focus-within { scroll-behavior: smooth }`), never for loading a URL with a hash.

## Accessibility baseline

Every surface meets WCAG 2.2 AA in both themes: text 4.5:1 (3:1 at 24px and up), control boundaries and focus rings 3:1, targets at least 24×24px (44px on touch for primary actions), reflow at 320px and 200% zoom without losing content, and forced-colours fallbacks for anything drawn with masks or backgrounds (the current page in a navigation list, primary buttons, frames). Drawers and dialogs trap focus, make the page behind them `inert`, and return focus when they close. Decorative artwork is `aria-hidden`, and so is generated content: a breadcrumb's `/` or a card's `→` uses `content: "→" / ""`. Every link in running copy has the same wavy coral underline; a link never relies on colour or a faint line. Reading order matches what is on screen: when a layout puts the live example before its code, so does the markup.

## Voice

Plain words, the problem first, sentence case, no exclamation marks. Name the feature in the heading ("Sign-in", not "A little more alive"); the playful line goes underneath. Write "leptoskit" in prose and `lk` only as the command, introduced once as short for `leptoskit`.
