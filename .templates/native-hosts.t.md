<!-- {@generatedHostLimits} -->
Generated macOS, iOS, and Android apps use the Swift or Kotlin renderers in
`leptoskit_bridge_ffi`. They support all built-in widget kinds, including
layout, text, rich text, forms, inputs, pickers, controls, modals, popovers,
scroll views, images, vectors, Rive, and media surfaces. Accessible names are
forwarded; a labelled `Vector` is an accessible image and `Rive` can be
decorative. Some platform-specific roles and states remain narrower than on
macOS. Generated Windows and Linux apps use the full Rust backends, but
currently omit runtime plugin registration. Automatic code push update checks
currently run only in generated iOS and Android hosts.
<!-- {/generatedHostLimits} -->
