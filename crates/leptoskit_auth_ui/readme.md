<h1 align="center">leptoskit_auth_ui</h1>

<p align="center">
  <strong>leptoskit_auth_ui</strong> holds drop-in sign-in and account screens for leptoskit apps, restyled with Tailwind classes, on the web and natively.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_auth_ui"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_auth_ui"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_auth_ui"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_auth_ui.svg"></a>
  <a href="https://docs.rs/leptoskit_auth_ui"><img alt="docs.rs" src="https://docs.rs/leptoskit_auth_ui/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

Every screen draws with an `Appearance`:

- **Variables:** a light and a dark colour for each role (`primary`, `card`, `muted-foreground`, and the rest), the corner radii, and a typeface. Each colour is a CSS custom property with the appearance's colour as its fallback, so a stylesheet, or `Theme::set_color` in a native app, can recolour the screens too.
- **Elements:** more Tailwind classes for any part, such as `Element::PrimaryButton`. The keys are an enum, so a typo doesn't compile. A default class gives way to an app class that sets the same properties, so `bg-violet-600` replaces the default background in light and dark and on hover, with no `!important`.
- **Unstyled:** `Appearance::unstyled()` keeps only the classes each part needs to work, so the app's classes are the whole look.
- **Layout:** the app's logo and name, where the provider buttons go, and the footer's links.

leptoskit's Tailwind compiler reads classes when a screen renders, on every platform, so a class an app passes at run time works without a build step scanning for it. The default colours reach WCAG's 4.5:1 for text and 3:1 for field edges in light and dark, and a test keeps them there.

The screens themselves (`Account`, `SignIn`, `SecondStep`, and `UserButton`) arrive next, one at a time.

## Use it

```rust
use leptoskit_auth_ui::Appearance;
use leptoskit_auth_ui::Element;
use leptoskit_auth_ui::Layout;
use leptoskit_auth_ui::Role;
use leptoskit_auth_ui::Variables;
use leptoskit_auth_ui::provide_appearance;

let appearance = Appearance::default()
    .variables(
        Variables::default()
            .color(Role::Primary, "#6c47ff", "#8b6dff")
            .radius("0.75rem"),
    )
    .element(Element::PrimaryButton, "rounded-full")
    .layout(Layout::default().app_name("Acme").logo("/logo.svg", "Acme"));

// Near the app's root, before the screens render:
provide_appearance(appearance);
```

With the `leptoskit` crate, turn on its `auth-ui` feature and use `leptoskit::auth_ui`.

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_auth_ui)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
- [Sign-in](https://leptoskit.dev/docs/guide/23-sign-in.html)
