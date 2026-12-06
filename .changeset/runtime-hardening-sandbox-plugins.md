---
leptoskit_cloud_worker: minor
leptoskit_cloud_platform: patch
leptoskit_cli: minor
leptoskit_bridge_ffi: patch
---

# Harden worker sandboxes, desktop plugins, and releases

Completed Track D runtime and release hardening across cloud workers, desktop/terminal hosts, Android builds, and infrastructure graph releases:

- **Fail-closed build worker sandboxing (`leptoskit_cloud_worker`, `leptoskit_cloud_platform`)**: `leptoskit-cloud-worker run` for `build` workers now requires an explicit sandbox (`--build-sandbox`, `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`, or a hardened built-in profile) unless `--allow-unsandboxed-builds` is explicitly passed. `external-microvm` fails closed without a sandbox runner in both the worker and `build-app`, hyphen-prefixed sandbox arguments (`--build-sandbox --unshare-pid`) are accepted by clap, and `leptoskit_cloud_platform` emits `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE=rootless-buildkit` on rootless build-worker pods.
- **Windows & terminal `PluginHost` wiring (`leptoskit_cli`, `leptoskit_bridge_ffi`)**: Enabled Sync, Worker, and Async Rust plugins on Windows and terminal runners (`HostCapabilities`, `rust_desktop.rs`, `WindowsMain.rs`, `TuiMain.rs`, and `new_project.rs`), removed the obsolete `without_plugins` workaround, and added `PluginHost::has_running` and `PluginHost::pump_changed` for poll-driven runners.
- **Android Studio JBR auto-detection (`leptoskit_cli`)**: `gradle_build` and `gradle_release` automatically detect Android Studio's bundled JetBrains Runtime (macOS, Linux, Windows) when `JAVA_HOME` is unset or invalid without overriding a valid user `JAVA_HOME`.
- **Strict graph approvals & ordered dependency activation (`leptoskit_cli`)**: Implemented `--policy strict` Ed25519 quorum verification (`--approval`, `--approval-trust`, independent pins, TOCTOU recheck before activation) and deterministic topological host/unit dependency activation (`ordering.rs` + `unit_order` enforcement in `instances.py`).
