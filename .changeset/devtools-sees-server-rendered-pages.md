---
"leptoskit_web": patch
"leptoskit_devtools": patch
"leptoskit_cli": patch
---

# DevTools shows pages the server rendered

DevTools showed an empty element tree for an app whose first page came from its server, which includes every app `lk new` makes. The page now carries each element's source line, component, and key after it hydrates, so the tree, the inspector, and picking work there.

New apps also tell DevTools about their router, so the route panel can open a screen. In an app that doesn't, DevTools loads the address instead of refusing. Reloading a page no longer leaves its old session in the list for a minute.
