---
"leptoskit": minor
"leptoskit_yoga": minor
"leptoskit_native": minor
"leptoskit_web": minor
"leptoskit_l10n": minor
"leptoskit_appkit": patch
"leptoskit_uikit": patch
"leptoskit_bridge_ffi": patch
"leptoskit_cli": patch
---

# Lay out right-to-left languages from the root

Set the direction once, on the outermost element, and everything inside follows: `View().direction(l10n.locale().direction())`. Before, an Arabic or Hebrew screen had to set `Direction::Rtl` on every element. `Locale::direction` says which way a language runs.

Tailwind's logical utilities work on every platform: `ms-*`, `me-*`, `ps-*`, `pe-*`, `start-*`, `end-*`, `border-s`, `border-e`, and `rounded-s`, `-e`, `-ss`, `-se`, `-es`, `-ee`. The `ltr:` and `rtl:` variants apply a class in one direction only.

On the web, an element that sets its direction gets the HTML `dir` attribute instead of the CSS `direction` property.

`Direction` is in the prelude, and has a third value, `Inherit`, and it is the default. A `match` over it needs one more arm; `Direction::is_rtl` is usually shorter.
