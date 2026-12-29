# Shared native host and over-the-air update blocks

Edit these blocks, then run `mdt update` (`devenv shell docs:update`).

<!-- {@generatedHostLimits} -->
Generated macOS, iOS, and Android apps use the Swift or Kotlin renderers in
`leptoskit_bridge_ffi`. They support all built-in widget kinds, including
layout, text, rich text, forms, inputs, pickers, controls, modals, popovers,
scroll views, images, vectors, Rive, and media surfaces. Names,
descriptions, roles, states, and live regions reach each platform's screen
reader; a labelled `Vector` is an accessible image and `Rive` can be
decorative. Generated Linux, Windows, and terminal apps use the full Rust backends
and automatically register Rust runtime plugins (`Sync`, `Worker`, and `Async`
flavours); app-owned `Service` plugins still require explicit registration in a
custom host. Automatic code push update checks currently run in generated iOS
and Android hosts; generated Linux, Windows, and terminal runners allow
`codepush.enabled = true` only when `[codepush.provenance]` and
`codepush.public_keys` are configured, pinning the host provenance constants and
enforcing `WasmHost::set_plugin_policy` from `[native].plugins` (with a
host-owned verification bar provided by `leptoskit_gtk::verification` on Linux
GTK 4).
<!-- {/generatedHostLimits} -->

<!-- {@codePushOverview} -->
For an internal iOS or Android build, or an Android build you distribute directly, you can use strict code push tracks to deliver a UI fix to a specific native build. Run `lk native bundle` to compile the WebAssembly guest, `lk codepush release` to sign it, and `lk codepush publish` to upload it. The host verifies the signature and runtime requirements and rolls back a failed launch. Interpreting WebAssembly does not authorize downloaded code. Confirm that your distribution permits the update before publishing.
<!-- {/codePushOverview} -->
