# mcp_budget

End-to-end reference example for building an MCP server in a leptoskit app (`package = "mcp_budget_example"`).

## What it demonstrates

- **Hierarchical access levels (`leptoskit_mcp::levels!`)**: `BudgetLevel::{Read, Propose, Write}` with `#[default_cap = Propose]`, so OAuth consent and Personal Access Token forms start at safe, downgradeable permissions.
- **Single-source-of-truth `Guide`**: `budget_guide()` writes domain rules and per-level instructions once and exposes them as MCP server instructions, a prompt (`budget_onboarding`), a resource (`budget://guide/rules`), an MCP Skill, and generated provider docs.
- **Standalone MCP primitives**:
  - `#[leptoskit_mcp::tool]`: `list_envelopes` (read-only + linked MCP App UI), `propose_allocation`, `clear_envelope` (destructive with stateless MRTR confirmation `confirm = "..."`), and `import_statement` (async MCP Task `task = true`).
  - `#[leptoskit_mcp::resource]`: `read_envelope` (`budget://envelopes/{name}`).
  - `#[leptoskit_mcp::prompt]`: `monthly_review`.
  - `#[leptoskit_mcp::app]`: `budget_overview_app` (`ui://mcp-budget/overview`, sandboxed widget with CSP).
  - `#[leptoskit_mcp::event]`: `EnvelopeUpdated` (`budget.envelope.updated`).
- **Cross-platform builder UI (`src/lib.rs`, `pub mod ui`)**: `AiSettingsScreen` combining `ConnectAi` (with a custom provider card), `ConnectedAiApps`, and `PersonalAccessTokens`, plus `BudgetConsentScreen` wiring `Consent` to `consent_access_levels::<BudgetLevel>()`.
- **Zero-drift provider plugin codegen**: tested directly against `leptoskit_mcp_codegen` for Claude, ChatGPT, Cursor, VS Code, Codex, Gemini, and custom providers declared in `leptoskit.toml`.

## Run the tests

```bash
cargo test -p mcp_budget_example
```

See the [Connect AI agents with MCP guide](https://leptoskit.dev/docs/guide/43-mcp.html) for the full design and security checklist.
