# `leptoskit_cloud_cms`

Multi-tenant cluster CMS Hub (`leptoskit-cloud-cms`) for managed and self-hosted LeptosKit Cloud clusters, mirroring `leptoskit_cloud_notifications`.

## Responsibilities

- Hosts isolated per-environment CMS tenants under `/t/<tenant_hex>/_leptoskit/cms/...` and hosted Streamable HTTP MCP `2026-07-28` under `/api/{org}/{project}/{env}/cms-mcp`.
- Enforces `EditorialRole` + `TokenScope` (`cms_read`, `cms_draft`, `cms_publish`) least-privilege authorization.
- Supports `mirror-production` (read-only production overlay + isolated preview scratch), `fork-production` (independent writable copy), `isolated`, and cross-environment `promote` (dry-run diff or apply).
- Emits deterministic edge `Cache-Tag` purge events on every publish and rollback.
- Pauses writes and media uploads when a spend cap or plan storage limit is hit while keeping public reads and portable `/export` endpoints 100% operational.
