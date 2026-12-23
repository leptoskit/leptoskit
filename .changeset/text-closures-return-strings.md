---
"leptoskit_native": minor
---

# Return a plain string from a text closure

`Text(move || if on.get() { "On" } else { "Off" })` and `Text(move || l10n.app_title())` compile. A closure given to `Text`, `Heading`, `Status`, and the other text components can now return a `&'static str`, or anything else that becomes a `String`, without `.to_owned()`. A closure that ends in `.into()`, `.parse()`, or `.collect()` has to name its type, since `String` is no longer the only choice.
