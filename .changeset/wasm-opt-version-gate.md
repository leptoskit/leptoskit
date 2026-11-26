---
"leptoskit_cli": patch
---

# A release build refuses a binaryen that breaks hydration

Binaryen 108 and 109 write every WebAssembly table export with index 0, so `wasm-opt` left a release client's `__wbindgen_externrefs` export pointing at its function table and the browser threw `RangeError: WebAssembly.Table.grow()` before any page hydrated — every route still answered `200`, so the site looked deployed and did nothing.

`leptoskit build --release` now reads `wasm-opt --version` before compiling and stops when the release is older than 110. The error names the version it found, why those releases corrupt table exports, the binaryen 132 leptoskit tests with, and the two ways out: install a supported binaryen, or set `bundle.wasm_opt = false`. Every path that runs `wasm-opt` — the web client's modules and a native guest — goes through the same check. A `--version` line with no release number is warned about once and accepted, so an unrecognized line cannot stop a build that would have worked. `leptoskit doctor` reports the binaryen it finds, and reports the same fix when it is too old.

The [installation guide](https://leptoskit.dev/docs/guide/01-installation.html#binaryen) now states the minimum and tested versions, says that Debian bookworm and Ubuntu 24.04 ship binaryen 108, and has copy-paste Docker snippets that install binaryen 132 with SHA-256 checks for amd64 and arm64 on both Debian/Ubuntu and Alpine.
