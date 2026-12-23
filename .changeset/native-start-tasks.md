---
"leptoskit_native": patch
---

# Run effects and tasks a native app starts while it opens

In a native app, an `Effect` or a `leptoskit::reactive::spawn_local` task that a screen started while it was built didn't run until a plugin answered, so an app without a data layer could wait forever. They now run before the turn that queued them ends, whether the app is opening, handling an event, or building a list's rows. `leptoskit::guest::spawn` can be called while a view is built, and its task then starts once the view is on the screen.
