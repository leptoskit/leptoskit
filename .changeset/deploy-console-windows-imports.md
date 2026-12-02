---
"leptoskit_deploy_console": patch
---

# Gate Unix-only host imports for Windows builds

Mark `anyhow::ensure` and the Unix-only `directory_lock` test import in `leptoskit_deploy_console::host` with `#[cfg(unix)]` so Windows builds and Clippy runs compile without unused-import warnings.
