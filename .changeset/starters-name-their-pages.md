---
"leptoskit_cli": minor
---

# New projects name every page and mark its main part

Every page of a project from `leptoskit new` had the app's name as its title, and none had a main landmark, so tabs, history entries and screen readers couldn't tell the pages apart or skip to their content. Each screen has a title now, on the server and in the browser, set by a `title` function in the app crate's `src/lib.rs`. The scroll view in `_layout.rs` is the page's `<main>`, and so is the sign-in screen from `leptoskit generate auth`. The starters pass every check of axe, a common accessibility checker.
