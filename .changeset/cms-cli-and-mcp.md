---
"leptoskit_cli": minor
"leptoskit_lint": minor
---

# Add lk cms CLI, MCP tools, and slot inventory

Adds the `lk cms` command group (`init`, `audit`, `list`, `get`, `set`,
`publish`, `rollback`, `export`, `import`), six developer MCP tools (`cms_audit`,
`cms_list`, `cms_get`, `cms_set_draft`, `cms_publish`, `cms_rollback`) in
`lk mcp`, and `leptoskit_lint::discover_cms_slots` for pre-deploy typed-slot
audits and orphaned store-key detection.
