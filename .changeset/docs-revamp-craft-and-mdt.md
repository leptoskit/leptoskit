---
leptoskit_cli: minor
leptoskit_docs: minor
leptoskit_lint: patch
leptoskit_mcp_ui: patch
---

# Overhaul documentation, MDT single-source reuse, offline CLI skill, and docs site

- Embed the complete `leptoskit` agent skill (root `SKILL.md` plus all 13 domain references) directly inside `leptoskit_cli`, adding offline `lk skill list`, `lk skill show <topic>`, and `lk skill install`, alongside agent-discoverable `lk --help` output.
- Upgrade `leptoskit_docs` with breadcrumb navigation, Copy Markdown / View Markdown / `llms.txt` page actions, language-labelled code block headers with non-overlapping Copy controls, collapsible nested sidebar branches, a mobile collapsible table of contents, a single-pass search highlighter fix, quick-jump search links, and Latin font subset loading (39 KB vs. 616 KB initial font transfer).
- Unify all 191 crate READMEs, crate `//!` module docs, root `readme.md`, public book chapters, and agent skill references under single-source MDT templates (`.templates/*.t.md`), removing migration guides and outdated version notes across the documentation.
- Fix `leptoskit_lint` to walk closures, iterators, conditionals, and non-tree arguments inside builder trees so nested lint violations (such as missing `Image` accessibility labels) are caught reliably.
- Preserve custom AI client deeplink schemes (such as `cursor://` and `vscode:`) in `leptoskit_mcp_ui::ConnectAi` when an explicit `.on_open_url(...)` handler is attached.
