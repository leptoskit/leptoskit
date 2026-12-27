---
"leptoskit_cli": minor
---

# Upload a signed Play bundle for draft or managed review

Use `lk publish play-artifact` to verify a signed Android release with Code Push disabled. Upload a draft or submit an existing production app's update for review after the owner confirms managed publishing is on. The private receipt records the last verified status in `observed`. Use `--resume` to refresh it without repeating uploads or commits. The command flags immediate publication of a new submission so the owner can check Play Console.
