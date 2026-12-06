# MCP Budget — MCP Tools Reference

Endpoint: `https://budget.example.com/mcp`  
Protocol: `2026-07-28`  
Authentication: `none`

## Access Levels

| Level | Scope | Default Consent Cap | Description |
| --- | --- | --- | --- |
| **Read only** | `budget:read` | no | Inspect envelopes, balances, and monthly summaries without changing data. |
| **Suggest changes** | `budget:propose` | yes | Inspect data and stage budget allocations for human review. |
| **Full control** | `budget:write` | no | Directly clear envelopes, apply allocations, and import statements. |

## Tool Catalog & Review Classes

| Tool | Access Level / Scopes | Review Class | Hints | Description |
| --- | --- | --- | --- | --- |
| `clear_envelope` | Full control (`budget:write`) | `sensitive write` | destructive, confirm | Clears all budgeted funds from an envelope after explicit confirmation. |
| `import_statement` | Full control (`budget:write`) | `write` | async-task | Asynchronously imports a bank CSV statement as an MCP Task. |
| `list_envelopes` | Read only (`budget:read`) | `read` | read-only, mcp-app | Lists all monthly envelopes with remaining balances. |
| `propose_allocation` | Suggest changes (`budget:propose`) | `write` | — | Proposes moving funds into a target envelope for user approval. |

## Resources

- `budget://guide/rules` (`budget-guide`): Domain rules and safe operating guidance for MCP Budget assistants.
- `ui://mcp-budget/overview` (`budget-overview`): Interactive envelope balance overview card.
- `budget://envelopes/{name}` (`read_envelope`): Reads the live summary markdown for one envelope by name.

## Prompts

- `budget_onboarding`: Explain how to inspect and update envelopes safely.
- `monthly_review`: Guided monthly review workflow prompt for assistants.

## Review Policy

- `read`: Safe read-only inspection; may run automatically.
- `write`: Mutates or proposes changes; review parameters before approving.
- `sensitive write`: Destructive or irreversible mutation; require explicit user confirmation.
