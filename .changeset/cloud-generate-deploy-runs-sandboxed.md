---
"leptoskit_cli": patch
"leptoskit_cloud_worker": patch
---

# Keep tenant Cargo configuration off the build worker's host

A cloud build's first step for a project without a Dockerfile, `lk generate deploy --target docker`, now runs under the same sandbox runner as the build steps it precedes, instead of directly on the worker host.

The installed-service fetch inside generation no longer reads the project's `.cargo/config.toml`: resolving a `[services]` entry runs cargo from a directory outside the project, because cargo discovers configuration from the working directory, and a tenant's checked-in configuration names programs cargo executes while resolving (a registry credential provider above all). On your own machine this means fetch resolves from the default registry source: a project-level mirror or credential provider in `.cargo/config.toml` no longer applies to installed-service fetching, while the `--no-deps` metadata reads keep honouring it.
