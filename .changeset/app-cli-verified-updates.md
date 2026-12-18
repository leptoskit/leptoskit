---
"leptoskit_cli": minor
"leptoskit_rpc_codegen": minor
---

# Check and download signed app CLI releases

Pin `[cli.publish].public_key` to give the generated CLI an `update --check` command. Use `update --download PATH` to save a verified newer archive for the current platform without installing or running it. Cloud builds use the embedded origin by default. Other hosts can supply `--manifest-url`.
