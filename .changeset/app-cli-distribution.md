---
"leptoskit_cli": minor
"leptoskit_config": minor
"leptoskit_rpc_codegen": patch
"leptoskit_plugin": patch
---

# Build and ship an app command-line client

Use `lk cli enable`, `generate`, and `publish` to turn scoped, annotated RPCs into grouped commands with login and offline discovery. Use `[cli].operations` to narrow the selection. The optional native release workflow uses `lk cli spec` to share only the selected operations and schemas across Linux, macOS and Windows builds.

Publish checksummed archives and a signed manifest locally, to S3 or to GitHub Releases. The CLI keeps the signing seed out of the environment of build tools, plugins, the server and upload commands.
