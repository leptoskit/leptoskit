---
leptoskit_lint: minor
leptoskit_cli: minor
---

# Audit a project with `lk verify audit`

Add anti-obfuscation lint rules, project safety auditor (`lk verify audit`), verification MCP tools, and agent auditing skill reference:

- `leptoskit_lint`: implements six opt-in anti-obfuscation rules (`no_dynamic_eval`, `no_opaque_inline_js`, `no_unpinned_external_assets`, `no_raw_env_secret`, `no_response_cloaking`, `no_opaque_build_script`) wired to `[lint].auditability`, plus the explicit `AuditMachine` project auditor (`audit_project`) that cross-checks `Cargo.lock` telemetry crates against `[verify.capabilities].tracking`.
- `leptoskit_cli`: adds `lk verify audit`, adds four verification MCP tools (`verify_live_site`, `verify_deployment_policy`, `audit_project_safety`, `verify_receipt`), and embeds the new `verification-and-auditing` reference in `lk skill`.
