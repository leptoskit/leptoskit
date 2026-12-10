---
"leptoskit_cli": patch
---

# Replace repository and CLI Python scripts with Bash

Replaces all repository automation, CI helpers, test fixtures, and host-side infrastructure/release workers in `leptoskit_cli` with Bash scripts using standard Unix tools (`jq`, `curl`, `openssl`, `sqlite3`, `gzip`, `base64`). Managed and graph Linux host cloud-init templates now install `jq` and `curl` (and `openssl` for graph hosts) instead of `python3`. Generated Python RPC SDK templates and fixtures remain unchanged.
