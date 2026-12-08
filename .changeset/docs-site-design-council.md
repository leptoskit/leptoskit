---
leptoskit_docs: minor
---

# Sharper docs chrome: steadier loading, phone tables and component search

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
