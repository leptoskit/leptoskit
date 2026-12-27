---
"leptoskit_cli": minor
---

# Capture iOS and Android release evidence

Run `lk release evidence` from a clean checkout to prepare an unsigned native build and print the receipt path and digest for `lk release plan`. Automatic updates require a verified native track. The plan pins the shipped channel and host configuration together with the candidate Wasm and runtime files.
