---
"leptoskit_auth_ui": minor
"leptoskit": minor
---

# Style the drop-in sign-in screens with an Appearance

A new crate, `leptoskit_auth_ui` (the `auth-ui` feature, `leptoskit::auth_ui`), will hold drop-in sign-in and account screens. This first part is the `Appearance` they draw with, on the web and natively:

- `Variables` sets a light and a dark colour for each `Role` (`primary`, `card`, `muted-foreground`, and the rest), the corner radii, and a typeface. Each colour is a CSS custom property (`--lk-auth-primary`, `--lk-auth-primary-dark`) with the appearance's colour as its fallback, so a stylesheet or `Theme::set_color` can recolour the screens too.
- `Appearance::element(Element::PrimaryButton, "rounded-full")` gives any part more Tailwind classes. A default class gives way to an app class that sets the same properties, so `bg-violet-600` replaces the default background in light and dark and on hover without `!important`, while `px-6` refines the default padding.
- `Appearance::unstyled()` keeps only the classes each part needs to work.
- `Layout` holds the app's logo and name, where the provider buttons go, and the footer's links.

`provide_appearance` and `use_appearance` pass it to the screens. The default colours reach WCAG's 4.5:1 for text and 3:1 for field edges in both appearances.
