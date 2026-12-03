---
"leptoskit_cli": minor
"leptoskit_config": patch
---

# Native guests always compile for speed

Release builds of a native app now compile its wasm guest with a `leptoskit-guest` profile: `release` with fat LTO and one codegen unit at `opt-level = 3`, whatever `bundle.optimize` says. The guest runs under an interpreter, which executes size-optimized code far slower. On leptoskit's screen benchmark, after `wasm-opt`, this profile made scrolling a list 5% to 7% cheaper and the module 5% smaller than plain `release`, while `optimize = "smallest"`'s `opt-level = "z"` had made the same scrolling 56% to 59% more expensive.

`optimize = "smallest"` still shrinks web clients and native host libraries, a debug build still compiles its guest with plain `release` so rebuilds stay quick, and `bundle.cargo_profile` still picks your own profile for both.
