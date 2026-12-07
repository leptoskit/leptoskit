# `leptoskit_mcp_ui`

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_mcp_ui"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_mcp_ui"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_mcp_ui.svg"></a>
  <a href="https://docs.rs/leptoskit_mcp_ui"><img alt="docs.rs" src="https://docs.rs/leptoskit_mcp_ui/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=mcpUiSummary} -->

Drop-in cross-platform builder UI components for app MCP integrations: `ConnectAi` (endpoint URL, copy action, extensible `ProviderCardRegistry`), `ConnectedAiApps` (unified OAuth 2.1 + PAT grant management), `PersonalAccessTokens` (scoped PAT creation and revocation), and `consent_access_levels` for downgradeable OAuth consent screens.

<!-- {/mcpUiSummary} -->

## Components

- **`ConnectAi`**: displays your app's MCP endpoint URL with one-click copy, protocol badge, and an extensible [`ProviderCardRegistry`] covering Claude Code, Claude Desktop, ChatGPT & Codex, Google Gemini, Grok & xAI API, Meta Muse, Cursor (`cursor://` deeplink), VS Code (`vscode:mcp/install` deeplink), plus any custom provider cards your app adds, hides, or reorders.
- **`ConnectedAiApps`**: unified management screen showing both OAuth 2.1 connected AI apps (`leptoskit_idp`) and scoped Personal Access Tokens (`pat_...`) with human-readable access-level badges and one-click Disconnect / Revoke.
- **`PersonalAccessTokens`**: creation sheet with access-level picker (preselected at `default_cap`), expiry selector, one-time copyable secret reveal (`pat_...`), and instant revocation.
- **`consent_access_levels`**: bridges `mcp::levels!` directly into `leptoskit_auth_ui::Consent::access_levels(...)` for downgradeable OAuth consent screens.
