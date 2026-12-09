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
- The breadcrumb starts with the docs' first page ("Docs" where `Site::home` leads out of the docs, else the site's title, `a.lk-crumb-home`), and a part's name links to the part's first page (`a.lk-crumb-part`) unless that is the page itself, so a phone has a way back to the docs' first page.
- The lettering toggle has a space between "Aa" and "Plain", so its visible text matches its name.
- A wide code block or table is a labelled `group` rather than a `region`, so a page of them no longer fills the landmarks list. A table at most 8px too wide no longer counts as overflowing.
- Search results show up to two lines of snippet, cut on a whole word to about 110 characters; a list item or table cell ends with `·` in the search text, so a snippet doesn't run them together. `lk` also finds `leptoskit`, and "lk dev" puts "Building and serving" first.
- Only a page's title and lead paragraph rise into place as it loads.
- On wide screens (90rem and up) the sidebar is 18.5rem wide.
