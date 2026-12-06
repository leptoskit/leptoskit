---
"leptoskit_mcp": minor
"leptoskit_auth_ui": minor
"leptoskit_mcp_ui": minor
"leptoskit": minor
---

# Add leptoskit_mcp_ui screens and Consent access levels

Add drop-in MCP UI components (`leptoskit_mcp_ui`, exposed via `leptoskit/mcp-ui`) and downgradeable access-level consent pickers (`Consent::access_levels` in `leptoskit_auth_ui`):

- `ConnectAi` with extensible `ProviderCardRegistry` (Claude, Claude Desktop, ChatGPT/Codex, Gemini, Grok/xAI, Meta Muse, Cursor & VS Code deeplinks, plus custom provider registration/hiding/reordering).
- `ConnectedAiApps` unified screen for OAuth 2.1 connected AI assistants and Personal Access Tokens with access-level badges and instant Disconnect / Revoke.
- `PersonalAccessTokens` creation sheet with `default_cap` preselection, expiry presets, one-time secret reveal, and revocation.
- Typed `leptoskit_mcp::ConnectMetadata` shared between `/.well-known/mcp-connect.json` and client UIs.
