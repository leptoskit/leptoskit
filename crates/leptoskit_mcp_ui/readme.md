# `leptoskit_mcp_ui`

Drop-in cross-platform builder UI screens for connecting external AI assistants to your LeptosKit app on the web, macOS, iOS, Android, Linux, Windows, and the terminal.

## Components

- **`ConnectAi`**: displays your app's MCP endpoint URL with one-click copy, protocol badge, and an extensible [`ProviderCardRegistry`] covering Claude Code, Claude Desktop, ChatGPT & Codex, Google Gemini, Grok & xAI API, Meta Muse, Cursor (`cursor://` deeplink), VS Code (`vscode:mcp/install` deeplink), plus any custom provider cards your app adds, hides, or reorders.
- **`ConnectedAiApps`**: unified management screen showing both OAuth 2.1 connected AI apps (`leptoskit_idp`) and scoped Personal Access Tokens (`pat_...`) with human-readable access-level badges and one-click Disconnect / Revoke.
- **`PersonalAccessTokens`**: creation sheet with access-level picker (preselected at `default_cap`), expiry selector, one-time copyable secret reveal (`pat_...`), and instant revocation.
- **`consent_access_levels`**: bridges `mcp::levels!` directly into `leptoskit_auth_ui::Consent::access_levels(...)` for downgradeable OAuth consent screens.
