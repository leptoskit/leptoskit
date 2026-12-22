---
"leptoskit_cli": patch
---

# Release builds keep a `leptoskit_*` app's dynamic classes

A release web or extension build turns Tailwind classes into a stylesheet ahead of time, and keeps the runtime parser when the app makes classes as it runs, such as `.class(format!("pl-[{}px]", depth * 16))`. That check skipped every package whose name starts with `leptoskit_`, including the app being built, so those classes had no styles. The app being built is now always checked. DevTools was affected: its release build lost the logo mark and the tree's indentation.
