---
leptoskit_config: minor
leptoskit_native: minor
---

# Support rgb/rgba, focus-visible, and custom theme tokens

- Parse `rgb()` and `rgba()` colors (both comma-separated and CSS Color 4 space/slash forms) in `[theme.colors]` and Tailwind arbitrary color utilities.
- Add the web-only `focus-visible:` Tailwind variant alongside `hover:`.
- Resolve named `[theme.colors]` tokens directly in color utilities (`bg-brand`, `text-mute`) and add `Theme::allow_classes` / `Theme::set_allow_unknown_classes` (plus `[theme]` config fields) so custom `@theme` stylesheet classes pass through cleanly.
