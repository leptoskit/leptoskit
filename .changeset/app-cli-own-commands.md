---
"leptoskit_cli": minor
"leptoskit_config": minor
"leptoskit_rpc_codegen": minor
---

# Add your own commands to an app CLI

Set `commands` under `[cli]` in `leptoskit.toml` to the directory of a crate that exports a clap `Commands` enum. `lk cli generate` builds those commands into the same program as the ones generated from your RPCs. They run without a server or a sign-in, and appear in help, shell completions and snapshots. A name or flag that clashes with a generated one stops the build.
