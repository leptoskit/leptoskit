# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Fixes

- **Keep what is typed in auth fields on the web.** Text fields in the drop-in auth screens, the auth pages and notes app written by `leptoskit new` and `leptoskit generate auth`, and the MCP personal access token form snapped back to their last drawn value on the web, one keystroke at a time. They keep what is typed now. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1789](https://github.com/leptoskit/leptoskit/pull/1789)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_mcp_ui` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_mcp_ui` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Add leptoskit_mcp_ui screens and Consent access levels

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1376](https://github.com/leptoskit/leptoskit/pull/1376)

Add drop-in MCP UI components (`leptoskit_mcp_ui`, exposed via `leptoskit/mcp-ui`) and downgradeable access-level consent pickers (`Consent::access_levels` in `leptoskit_auth_ui`):

- `ConnectAi` with extensible `ProviderCardRegistry` (Claude, Claude Desktop, ChatGPT/Codex, Gemini, Grok/xAI, Meta Muse, Cursor & VS Code deeplinks, plus custom provider registration/hiding/reordering).
- `ConnectedAiApps` unified screen for OAuth 2.1 connected AI assistants and Personal Access Tokens with access-level badges and instant Disconnect / Revoke.
- `PersonalAccessTokens` creation sheet with `default_cap` preselection, expiry presets, one-time secret reveal, and revocation.
- Typed `leptoskit_mcp::ConnectMetadata` shared between `/.well-known/mcp-connect.json` and client UIs.

- **Add MCP app-author guide and mcp_budget reference example.** Add the public MCP guide (`docs/src/guide/43-mcp.md`) and end-to-end reference example (`examples/mcp_budget`) demonstrating hierarchical access levels, single-source guides, stateless MRTR confirmations, MCP Tasks, MCP Apps, opt-in Events, builder-style connection and downgradeable consent UI, and zero-drift generated multi-provider plugin bundles. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1382](https://github.com/leptoskit/leptoskit/pull/1382)

### Fixes

#### Overhaul docs, MDT reuse, offline CLI skill, and site

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1438](https://github.com/leptoskit/leptoskit/pull/1438)

- Embed the complete `leptoskit` agent skill (root `SKILL.md` plus all 13 domain references) directly inside `leptoskit_cli`, adding offline `lk skill list`, `lk skill show <topic>`, and `lk skill install`, alongside agent-discoverable `lk --help` output.
- Upgrade `leptoskit_docs` with breadcrumb navigation, Copy Markdown / View Markdown / `llms.txt` page actions, language-labelled code block headers with non-overlapping Copy controls, collapsible nested sidebar branches, a mobile collapsible table of contents, a single-pass search highlighter fix, quick-jump search links, and Latin font subset loading (39 KB vs. 616 KB initial font transfer).
- Unify all 191 crate READMEs, crate `//!` module docs, root `readme.md`, public book chapters, and agent skill references under single-source MDT templates (`.templates/*.t.md`), removing migration guides and outdated version notes across the documentation.
- Fix `leptoskit_lint` to walk closures, iterators, conditionals, and non-tree arguments inside builder trees so nested lint violations (such as missing `Image` accessibility labels) are caught reliably.
- Preserve custom AI client deeplink schemes (such as `cursor://` and `vscode:`) in `leptoskit_mcp_ui::ConnectAi` when an explicit `.on_open_url(...)` handler is attached.
