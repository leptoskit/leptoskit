---
"leptoskit_router": minor
---

# `set_title` titles a server-rendered page too

`leptoskit_router::set_title` did nothing on the server, so an app had to title its page a second way there or serve every page under one name. With the `ssr` feature it now writes the `<title>` of the page that is being rendered. Call it where the app renders the current route, and the server and the browser agree on the name of every screen.
