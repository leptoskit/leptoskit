---
"leptoskit_native": minor
"leptoskit_cloud_app": patch
---

# State an app creates while its first screen builds can outlive that screen

An app that takes over a page from the server often creates its state inside its first build, where the server's answers are at hand. Anything there that uses `remember`, such as a `FocusRequest`, belonged to that build and was released by the next one, so the app stopped with "use-after-dispose" as soon as it used it. LeptosKit Cloud's console did this on its sign-in page.

`leptoskit::remember::outside(|| …)` creates such state apart from the screen, so it lives as long as the owner it is made under.
