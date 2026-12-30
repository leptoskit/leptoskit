---
"leptoskit_cli": patch
---

# Name a project's logo file the same way on Windows

`lk cloud deploy` and `lk cloud launch` say which file they used as a project's logo, and why an icon you configured can't be one. On Windows they wrote that file as `assets\icon.svg`. They now write `assets/icon.svg`, as `leptoskit.toml` does and as they do on macOS and Linux.
