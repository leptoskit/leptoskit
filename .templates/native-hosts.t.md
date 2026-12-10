# Shared native host and over-the-air update blocks

Edit these blocks, then run `mdt update` (`devenv shell docs:update`).

<!-- {@generatedHostLimits} -->
Generated macOS, iOS, and Android apps use the Swift or Kotlin renderers in
`leptoskit_bridge_ffi`. They support all built-in widget kinds, including
layout, text, rich text, forms, inputs, pickers, controls, modals, popovers,
scroll views, images, vectors, Rive, and media surfaces. Accessible names are
forwarded; a labelled `Vector` is an accessible image and `Rive` can be
decorative. Some platform-specific roles and states remain narrower than on
macOS. Generated Linux, Windows, and terminal apps use the full Rust backends
and automatically register Rust runtime plugins (`Sync`, `Worker`, and `Async`
flavours); app-owned `Service` plugins still require explicit registration in a
custom host. Automatic code push update checks currently run only in generated
iOS and Android hosts.
<!-- {/generatedHostLimits} -->

<!-- {@codePushOverview} -->
An installed native app is a thin platform host that runs your interface as a WebAssembly bundle inside an interpreter (`wasmi`) rather than shipping a web view or JavaScript runtime. When you ship a UI fix, `lk codepush publish` compiles a fresh `.wasm` guest, signs it with Ed25519, and uploads a versioned release manifest. Installed iOS and Android hosts verify the signature and host capability contract on startup, swap to the new guest without waiting for store review, and automatically roll back to the previous known-good bundle if the new guest fails to start.
<!-- {/codePushOverview} -->
