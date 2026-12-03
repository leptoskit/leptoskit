---
"leptoskit": minor
"leptoskit_cli": minor
"leptoskit_wasm": minor
---

# Run release desktop apps as machine code

`leptoskit build --release` for Windows, Linux, and the terminal compiles the app's guest to machine code for the build machine, `assets/app.cwasm` beside `app.wasm`, with the new `leptoskit_wasm::package`, which heads the code with a fingerprint of the wasm it came from, and builds the runner with the facade's new `compiled` feature. New runners load it through `runtime::host`, which calls the new `WasmHost::packaged`: it runs the machine code when this build can and the fingerprint matches the wasm, and otherwise logs why and interprets the wasm, as on a machine whose CPU lacks what the code was compiled for or after code push replaced the guest. Debug builds, and builds of runners that don't call `WasmHost::packaged`, package no machine code and leave the compiled engine out, so an older runner keeps building as it did. A guest the compiler refuses is packaged without machine code, with a warning.
