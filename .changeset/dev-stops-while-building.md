---
"leptoskit_cli": patch
---

# `leptoskit dev` stops while it builds

Ctrl-C or `SIGTERM` while `leptoskit dev` started used to wait for every build it had left: the first build, then a guest for each phone in `app.platforms`, which can take minutes. Now `dev` stops the cargo and rustc it's running, builds nothing more, stops the app server and services, and exits. A rebuild it stops this way no longer reports itself as failed.
