---
"leptoskit_wasm": patch
---

# A native app starts its guest a third faster

Loading a native guest checked every function in the module before the app could start, and most of them never run in the first frames. At launch the host now checks each function when it is first called. In the native screen benchmark, loading the guest takes 79% fewer host CPU instructions and loading it and drawing the first frame 35% fewer. A function body that is not valid Wasm now traps when it is called instead of failing the load. Replacing a running guest, as `leptoskit dev` does on every reload, still checks every function first, so a broken replacement is refused and the running guest keeps working.
