<h1 align="center">leptoskit_aria</h1>

<p align="center">
  <strong>leptoskit_aria</strong> provides headless accessible components for the shared element tree: disclosure, toggle buttons, tabs, labeled fields, dialogs, menus, and comboboxes with roles and state wired for web and native.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_aria"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_aria"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_aria"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_aria.svg"></a>
  <a href="https://docs.rs/leptoskit_aria"><img alt="docs.rs" src="https://docs.rs/leptoskit_aria/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

Headless accessible components for the leptoskit element tree, in the spirit of [react-aria](https://react-spectrum.adobe.com/react-aria/) and [leptos_aria](https://github.com/ifiokjr/leptos_aria): the component owns the semantics — roles, states, relationships, and live regions — and the app owns the styling, through the same Tailwind classes every leptoskit component takes.

Every component emits roles, states, and relationships in the shared `Element` tree. The web renderer and native backend crates consume this model with platform-specific limits. Generated macOS, iOS, and Android apps currently forward accessible names but do not forward most roles and states; emitting ARIA metadata alone does not provide complete accessibility on those hosts. Compound parts share a stable id prefix, and the renderer's own validation enforces the wiring: a tree that references a missing label or panel id fails to commit.

`ComboBox` is built for the web. Its keys also work in the terminal, but the native backends deliver no key presses, no native screen reader is told which option is active, and on Android and Windows the list's own window takes focus from the field. The [accessible components guide](https://leptoskit.dev/docs/guide/16-accessible-components.html#combobox) says what each platform does.

Use the crate directly or enable `leptoskit`'s `aria` feature and import `leptoskit::aria::*`.

## Components

| Component                              | Contract                                                                    |
| -------------------------------------- | --------------------------------------------------------------------------- |
| `DisclosureButton` / `DisclosurePanel` | Expand and collapse a region, wired by `aria-expanded` and `aria-controls`. |
| `ToggleButton`                         | A pressed-state button, including the mixed state.                          |
| `Tabs`                                 | Tabs with selection, arrow keys, set position, and panel relationships.     |
| `RadioGroup`                           | A choice of one among cards or rows, as one Tab stop with arrow keys.       |
| `Field`                                | Label, help text, and error wiring for any input element.                   |
| `Dialog`                               | A dialog named by its title and described by its description.               |
| `Menu`                                 | A button that opens a list of actions, with arrow keys and focus return.    |
| `ComboBox`                             | A text field with a list of options to pick from, filtered as you type.     |

Components are plain functions, or small values like `Field`, `Tabs`, `Dialog`, `Menu`, and `ComboBox`, built from current state plus callbacks, matching the leptoskit rebuild model: screens own state — signals, atomics, or otherwise — and re-render the tree when it changes. The parts are separate elements so layout stays the app's choice.

## How it fits

<!-- {=ariaSummary} -->

It owns behavior, not pixels: app code styles the pieces with Tailwind and gets shared focus, keyboard, and ARIA metadata. Platform renderers determine which semantics reach assistive technology. `leptoskit_form` builds its fields on top of it.

<!-- {/ariaSummary} -->

## Use it

```rust
use leptoskit::view;
use leptoskit_aria::DisclosureButton;
use leptoskit_aria::DisclosurePanel;
use leptoskit_native::components::View;

let screen = view! {
	<View>
		{DisclosureButton("faq", "Frequently asked questions", false, |_| ())}
		{DisclosurePanel("faq", false)}
	</View>
};
```

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_aria)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
- [Accessible components](https://leptoskit.dev/docs/guide/16-accessible-components.html)
- [Accessibility](https://leptoskit.dev/docs/guide/15-accessibility.html)
