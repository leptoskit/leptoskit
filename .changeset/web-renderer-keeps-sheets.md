---
"leptoskit_web": patch
---

# Browser renders add only new styles and keep listeners

A browser root mounted with `mount_element_to`, `mount_element_to_body`, or `hydrate_element_body` no longer rewrites the whole `<style data-lk-styles>` element on every render. Each style scope is parsed once: the scopes a render adds go into one new constructed stylesheet adopted after the others, and a render skips building CSS for scopes the page already has. The root keeps the scope it first rendered with, so its base defaults no longer change, and restyle the whole page, when a scope comes or goes. A browser without constructed stylesheets still gets one `<style data-lk-styles>` element.

Elements keep their DOM listeners across renders: a render that brings new handlers swaps what the listeners call instead of removing and adding them. Children are only reordered when a render moved or inserted one.

In the web arena against the previous renderer, autoscroll spends 60% less time on style and 20% less in total, and the ticker 11% less in script.
