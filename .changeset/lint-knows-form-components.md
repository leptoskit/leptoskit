---
leptoskit_lint: patch
---

# The lint knows the Form and HiddenInput components

`Form` and `HiddenInput` are on the lint's list of built-in components, so the rules treat them like `View` and `Button` instead of as unknown names.
