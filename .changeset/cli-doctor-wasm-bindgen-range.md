---
leptoskit_cli: patch
---

# Make doctor wasm-bindgen check advisory on native apps

- Treat `project wasm-bindgen` in `leptoskit doctor` as advisory (`required: false`) when a project targets only native platforms (`android`, `ios`, desktop, `tui`, `harmonyos`), since native guest builds do not run `wasm-bindgen`.
- Include the exact `Cargo.lock` path, `--manifest-path <workspace>/Cargo.toml` update command, and `[workspace.dependencies]` pin hint in `wasm-bindgen` mismatch messages so nested monorepo workspaces update the right lockfile.
