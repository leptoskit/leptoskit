---
"leptoskit_rpc_codegen": minor
---

# Generate an app CLI from shared RPC operations

Generate grouped commands with offline schemas, examples, completion scripts and a `SKILL.md` file. Both app commands and flat RPC clients accept plain strings, typed JSON files or stdin, machine-readable results and mutation idempotency keys. Existing generated manifests need `clap_complete = "4"` when regenerating.
