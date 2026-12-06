---
"leptoskit_native": minor
"leptoskit_wasm": minor
"leptoskit_web": minor
"leptoskit_bridge_ffi": minor
"leptoskit": minor
---

# Cross-platform pointer, layout, gesture, and boundary APIs

`Element` gains unified `on_pointer`, `on_hover`, `on_wheel`, `on_context_menu`, and `on_layout` listeners across web and native platforms, with bubbling for pointer/wheel/context-menu events and target-only delivery for hover and layout notifications.

`Gesture` trees now serialize across the Wasm guest boundary via `GestureSpec` with bounded nesting depth and node counts so the host gesture arena drives guest gesture callbacks deterministically without requiring closures in Wasm host code. `WasmHost::pointer` and `WasmHost::advance_gestures` feed the arena and forward recognized callbacks to the guest, and `on_layout` notifications flow back to guests with bounded recursion depth.

`leptoskit_native` and `leptoskit::prelude` add fallible `Result`-based `ErrorBoundary` and `Suspense` builders that recover reactively on both web (`wasm32` with `panic = "abort"`) and native surfaces. The generated macOS, iOS, and Android native renderers now forward keyboard events through the bridge FFI (`kind = 11`) with normalized W3C key names and modifiers, and the bridge FFI event decoder supports append-only kinds `11..=16` (`Key`, `Pointer`, `Hover`, `Wheel`, `ContextMenu`, `Layout`).
