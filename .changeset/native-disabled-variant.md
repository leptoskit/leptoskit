---
"leptoskit_native": minor
---

# Style disabled controls with `disabled:` classes

`disabled:opacity-50` and any other utility now apply to a control that is disabled, and to what is inside it, in the browser and in native apps. Until now an app had to choose the look in Rust, or write CSS that native apps never read, so a disabled button of the app's own drawing looked ready to press on a phone.
