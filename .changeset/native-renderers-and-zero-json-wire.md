---
"leptoskit_bridge_ffi": patch
"leptoskit_cli": patch
"leptoskit_native": patch
---

# Expand binary render wire and optimize native renderers

- Switch the macOS host controller from `lk_app_render` JSON decoding to `lk_app_render_pending` and `lk_app_render_binary`, matching iOS and Android.
- Expand the `LKB1` binary render transaction (bits 27–30) with typed encodings for `id`, `scroll_offset`, `focused`, `focus_request`, `overlay`, `slider`, `progress`, text-input props (`read_only`, `max_length`, `autocorrect`, `autocomplete`, `keyboard`, `capitalize`, `submit_label`), and all 21 platform-rendered `aria` fields across Rust, Swift, and Kotlin, eliminating `NativeProps::clone()` and JSON serialization on virtualized lists, scroll views, overlays, inputs, and ARIA widgets.
- Avoid O(N) per-child `NSView.subviews` copies on macOS append (`MacWidgetRenderer`) and track active overlays, scroll views, editors, and Rive nodes in sets on macOS, iOS, and Android so post-commit sweeps are O(1) when absent.
- Skip redundant release-mode Wasm guest `Element::validate()` (the host validates every assembled tree natively), reuse leaf elements by value without constructing dummy `Element::view()` placeholders, and add `font_family` to `LogBudget`'s O(1) prop-size fast path.
