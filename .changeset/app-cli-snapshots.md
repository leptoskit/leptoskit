---
"leptoskit_cli": minor
"leptoskit_rpc_codegen": minor
---

# Inspect command trees offline

Run `lk snapshot` or append `--snapshot` to a command to get its options and subcommands as MonoChange JSON. Generated RPC CLIs support the same discovery commands without signing in or contacting a server. If you keep an existing generated CLI manifest, add `monochange_snapshot = "0.1.4"` to its dependencies when regenerating.
