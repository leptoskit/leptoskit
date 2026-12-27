---
"leptoskit_native": minor
"leptoskit_yoga": minor
"leptoskit_virtual": minor
"leptoskit_web": minor
"leptoskit_tui": minor
"leptoskit_windows": minor
"leptoskit_appkit": minor
"leptoskit_android": minor
"leptoskit_platform_harmonyos": minor
"leptoskit_testing": minor
"leptoskit_cli": minor
---

# Mirror controls, grids, and sideways scrolling

In a right-to-left language, sliders and progress bars fill from the right on every platform, the web's `Switch` turns on towards the left, and the left arrow key raises a slider. Grids place their columns from the right on native platforms, as they do in a browser.

A sideways `ScrollView` starts at its right end and reaches everything in it. Its `scroll_offset` and its scroll events count from there too, so a sideways `VirtualList`, `DynamicVirtualList`, or `VirtualGrid` works in either direction without changes.

Generated Android apps declare `android:supportsRtl="true"`, without which Android ignores an app's direction. Set it to `false` in your own manifest to opt out. HarmonyOS apps align and shape right-to-left text.

The terminal now scrolls to a `ScrollView`'s `scroll_offset` and to a revealed element, and so do apps built on the `leptoskit_android` backend.
