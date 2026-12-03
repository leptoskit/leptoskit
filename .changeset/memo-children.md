---
"leptoskit_native": minor
---

# Keep a list whole while every row it shows is kept

`element.memo_children(deps)` keeps the element, with its children, when `deps` and every child are unchanged since the screen last showed it, and every child comes from `Element::memo` or `Element::memo_around`. A list whose rows were all kept was otherwise still built and handed a stand-in per row to match on every render. With a child that is not memoized, the element is used as it is, every time.
