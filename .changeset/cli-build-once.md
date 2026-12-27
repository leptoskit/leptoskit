---
"leptoskit_cli": patch
---

# Build the CLI once in a source checkout

Building `leptoskit_cli` from a checkout compiled it again every time, even when nothing had changed, because its build script watched a file that only a release has. Cargo now reuses the finished build.
