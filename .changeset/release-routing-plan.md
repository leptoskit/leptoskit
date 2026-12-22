---
"leptoskit_cli": minor
---

# Plan native releases offline

Run `lk release plan --input release.json` to compare a release commit with a shipped native build. The JSON decision identifies releases that need store review, rejects incompatible version choices and limits over-the-air updates to verified guest changes on permitted distributions.
