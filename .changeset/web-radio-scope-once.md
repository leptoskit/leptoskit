---
"leptoskit_native": patch
---

# Scan a web root for radios only when it has some

On the web, a screen that is built again no longer searches its whole DOM for radios, rewrites its radio scope attribute, and adds its touch listener on every render. The root does that work when it is first built, and again on later renders only when its tree holds radios to name. A scrolled list rebuilt on every frame skipped none of it before.
