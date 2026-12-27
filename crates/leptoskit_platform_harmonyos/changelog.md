# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_platform_harmonyos` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Tell TalkBack about roles and states

_Owner:_ Ifiok Jr. · _Introduced in:_ [126942c](https://github.com/leptoskit/leptoskit/commit/126942c16ccd3d023cc3fed99b47cd075fd87be6)

In a generated Android app, TalkBack now hears each element's role, its place in a list, and whether it is checked, pressed, selected, expanded, required, invalid, or read-only. A person can expand and collapse a control with TalkBack's own actions. Dialogs announce themselves by name, and a named link or picture reads as one item.

Apps built on the `leptoskit_android` backend get the same. Before, that backend ignored every role, state, and live region, and swapped the expand and collapse actions.

`Status` and `Alert` announce their changes in generated apps without `aria_live`. HarmonyOS reads an element's description and value text, and a named link or picture as one item.

#### Run app-owned Rust services on HarmonyOS

_Owner:_ Ifiok Jr. · _Introduced in:_ [6e9731f](https://github.com/leptoskit/leptoskit/commit/6e9731f3049d1f2370d84d6ee2e9716dd593c616)

HarmonyOS apps run app-owned Rust services (`rust-service-factory`), which the build used to leave out with a warning. The generated page starts the service before the guest, pumps when the service has an answer, and lets its work finish after the page closes. A project with its own `Index.ets` adds one line before `runtime.start`:

```ts
runtime.activate(() => this.wake());
```

`wake` is the current template's method that pumps and publishes. Starting the guest without it now fails with "the app's Rust service must be activated before the guest starts" on every platform, where the message used to blame the viewport.

#### Mirror controls, grids, and sideways scrolling

_Owner:_ Ifiok Jr. · _Introduced in:_ [f788362](https://github.com/leptoskit/leptoskit/commit/f788362c5fc3e41cfba380dfadc617628db8c82c)

In a right-to-left language, sliders and progress bars fill from the right on every platform, the web's `Switch` turns on towards the left, and the left arrow key raises a slider. Grids place their columns from the right on native platforms, as they do in a browser.

A sideways `ScrollView` starts at its right end and reaches everything in it. Its `scroll_offset` and its scroll events count from there too, so a sideways `VirtualList`, `DynamicVirtualList`, or `VirtualGrid` works in either direction without changes.

Generated Android apps declare `android:supportsRtl="true"`, without which Android ignores an app's direction. Set it to `false` in your own manifest to opt out. HarmonyOS apps align and shape right-to-left text.

The terminal now scrolls to a `ScrollView`'s `scroll_offset` and to a revealed element, and so do apps built on the `leptoskit_android` backend.

### Fixes

#### Keep typed text in fields without a value

_Owner:_ Ifiok Jr. · _Introduced in:_ [5004cec](https://github.com/leptoskit/leptoskit/commit/5004cec9aaf6ca6a67c57167e1bd0648abc49f79)

A text field that you give no `value` now keeps what the person types on every platform. Before, it lost each letter on the web, in the terminal, and on Linux and Windows as soon as the app redrew the screen, for example to show how many letters were typed. Generated iOS, Android, and macOS apps lost the text when anything else about the field changed.

A field with a `value` works as before: it goes back to the value you render. When you take the value away, the field empties once and then belongs to the person typing in it.

`NumberInput` now takes typed numbers in the terminal, where only the Up and Down keys worked, and it shows its value and reports changes on Windows, where it did neither. `NativeKind::is_text_field` tells a backend which kinds a person types into.

On HarmonyOS, submitting a field without a `value` now sends the text in it instead of nothing.

Backends can ask `NativeProps::field_text` and `NativeProps::field_text_after` what to write into a field.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_platform_harmonyos` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_platform_harmonyos` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Fixes

- **Give the HarmonyOS host's line-height values named, explicit types so generated applications compile with the public API 12 ArkTS compiler.** _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **HarmonyOS text uses a named line-height value instead of an inline object.** ArkTS treated `{ relative?: number }` as `any` and refused to compile the page. A relative height is still a multiple of the font size, and a fixed height is still in virtual pixels. _Owner:_ Ifiok Jr. · _Introduced in:_ [f5104c6](https://github.com/leptoskit/leptoskit/commit/f5104c6f382ac2e42b512fb160280ee8d375cb9e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Android native hosts link AAudio even when rustc omits it from its reported libraries.** HarmonyOS uses named border and accessibility interfaces so ArkTS can compile the host contract. _Owner:_ Ifiok Jr. · _Introduced in:_ [6919585](https://github.com/leptoskit/leptoskit/commit/691958516d206c0fc9d4f3c879e8fd3b8982d4fa) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
