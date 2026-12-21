---
"leptoskit_cli": minor
---

# Submit signed iOS and Mac App Store releases

Use `lk publish apple` to check a verified IPA or Mac App Store PKG, upload it once and submit the exact build for manual release. Use `--resume` after an interrupted upload. Developer ID downloads still use `lk publish macos`.

The command checks the distribution signature, signing team, embedded App Store profile and disabled CodePush before reading upload credentials. It leaves live privacy policies untouched.
