---
"leptoskit_native": patch
---

# State kept in an app's own root survives rebuilds

An app that hydrates makes its state in its first build, under a root owner of its own, as `lk new` writes it. A `FocusRequest`, a `Reveal` or a remembered value made there was disposed by the next build, and the page stopped with "use-after-dispose: get on Signal". Such a value now lives as long as the screen does.
