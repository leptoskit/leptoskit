---
"leptoskit_native": minor
---

# Screen readers call a link a link on every platform

A `Link`, a `Pressable` with an `href` and a router link were read as buttons by screen readers on phones and desktops. They now read as links, as they already did in the browser. The items of a navigator's tab bar and drawer are router links, so they read as links too. An element with a role of its own keeps it.
