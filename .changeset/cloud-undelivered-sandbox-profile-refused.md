---
"leptoskit_cloud_platform": patch
"leptoskit_cloud_worker": patch
---

# Undelivered build sandbox profile is refused

Setting `scaling.build_sandbox_profile = "external-microvm"` in the platform configuration used to generate build workers that ran tenant builds with no sandbox at all: the generator only emitted a `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE` label that no code read, and the runner mechanism the worker understands was never configured. Nothing ships a microVM runner in the build-worker image, so the platform generator now refuses the profile at generation time with an error that says so, and `examples/scale-1m.toml` uses `hardened-container`, whose pod hardening (RuntimeDefault seccomp, no privilege escalation, all capabilities dropped) is delivered as documented. A build worker that starts with `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE` naming a profile it cannot honour — anything other than the default or `hardened-container` — now refuses to start unless `--build-sandbox` or, for the built-in builder, `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER` configures a real sandbox, so a hand-edited or stale manifest can no longer silently run tenant builds unsandboxed.
